//! The deterministic 16-client net soak (VER-05): a server and its clients on one simulated
//! clock, each client behind its own link, judged against the module specs' budgets.
//!
//! - **The scene** (`harness:soak`) is `euc_gameplay_net`'s harness with the production
//!   transport, replication, netcode and gameplay-net plugins, anti-cheat's server plugin with
//!   every engine validator, and the integrity plugin on every client (`DevNull` on a dev
//!   server). The clients are network clients that predict their pawns; none is a server seat.
//!   They stand in pairs inside a walled yard. Each one aims at the nearest player it draws,
//!   walks into its partner and pushes, backs off, jumps, strafes, sprints, fires a hitscan
//!   rifle and reloads, on a 600-tick loop the pair shares.
//! - **The run.** [`run`] connects everyone, then measures `seconds` of simulated time from
//!   T0, then lets the players stand still and compares every client's players with the
//!   server's. Nothing it judges reads wall time: one seed gives one report
//!   ([`SoakReport::deterministic`] leaves the wall-time fields out).
//! - **The verdict.** [`judge`] turns what was measured into failures by criterion:
//!   `stability`, `link`, `desync`, `anticheat`, `bandwidth`, `corrections`, `hit_verdicts`
//!   and `detectors`. The spec's "verdict within RTT + 1 tick" row is judged on NETC-32's hit
//!   confirms (fire to confirm at the client). The server's tick time is reported and never
//!   judged (`judged: false`): it is wall time on whatever host ran the soak.
//! - **The limits** come from the specs' budget rows by name ([`SoakBudgets::from_specs`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::PoisonError;

use euc_anticheat::{Severity, SubjectId};
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay_net::harness::{self, Scene, HZ};
use euc_gameplay_net::NetPawn;
use euc_netcode::{
    FireOutcome, HitConfirmed, HitResolved, InterpolationClock, NetcodeConfig, Predicted,
};
use euc_physics::WorldTransform;
use euc_replication::ReplicatedState;
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};
use euc_verify::budgets::{parse_budget_table, BudgetRow};
use euc_verify_scenes::soak::shot_log::{ClientSendRecorder, ServerShotRecorder};
use euc_verify_scenes::soak::{self, YARD_X, YARD_Z};
pub use euc_verify_scenes::soak::{LOOP, SCENE};
use serde::Serialize;

use crate::shot_path::{self, ClientShot, ShotOutcome, ShotPaths};
use crate::{
    BotObservation, BotSettings, Detector, DetectorObservation, FallThroughDetector, ObjectiveView,
    OutOfBoundsDetector, SoftLockDetector, StuckDetector,
};

/// Ticks the players stand still before the end state is compared.
pub const SETTLE_TICKS: u64 = 240;
/// Per-second rows a report keeps: the newest, in a ring.
pub const SECOND_ROWS: usize = 900;
/// Ticks after which a shot with no verdict counts as one the server never fired.
const VERDICT_GIVE_UP: u64 = 120;

/// NETC-51: how many frames of downstream drops a client's track keeps, for the confirms still
/// on their way (at most [`VERDICT_GIVE_UP`] frames from their shot).
const DOWN_DROP_FRAMES: u64 = 2 * VERDICT_GIVE_UP;

/// NETC-51: the confirms of each client the report lists as attributed: the first of the run,
/// then only those a loss delayed, up to the second number.
const CONFIRM_LOG: (usize, usize) = (32, 64);

/// NETC-51: how a confirm over the hard bound stands. The confirm rides every timing report
/// until acked, so each snapshot to the shooter lost in an unbroken run from the judging frame
/// costs it a tick, and a shot whose input frame was lost upstream is fired, and judged, that
/// many ticks after its predicted tick. The hard bound is the limit plus a tick, plus one tick
/// for each of those (NETC-25's Resolution amendment, 2026-11-25); the free tick is not added
/// on top of loss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmLateness {
    /// Within the limit plus a tick.
    InBound,
    /// Over it, with a lost carrying snapshot or a late-fire tick for every tick over the
    /// limit: reported.
    Explained,
    /// Over it without the loss to account for it: judged at 0.
    Unexplained,
}

/// Where a confirm that took `took` ticks against `limit` stands, given the run of snapshots
/// lost from its judging frame and the ticks the server fired it after its predicted tick.
pub fn confirm_lateness(took: u64, limit: u64, run: u64, late_fire: u64) -> ConfirmLateness {
    if took <= limit + 1 {
        ConfirmLateness::InBound
    } else if took - limit <= run + late_fire {
        ConfirmLateness::Explained
    } else {
        ConfirmLateness::Unexplained
    }
}

/// NETC-51 (M3): the most frames a confirm may take from its judging to its arrival, less the
/// run of snapshots lost from the judging frame: the link's one-way latency and jitter in
/// ticks, rounded up, plus one.
pub fn confirm_leg_bound(latency_ms: f32, jitter_ms: f32) -> u64 {
    (f64::from(latency_ms + jitter_ms) * f64::from(HZ) / 1000.0).ceil() as u64 + 1
}

/// The run of frames from `from` (before `until`) on which a datagram to the client was
/// dropped: `drops` holds each such frame once, oldest first.
fn lost_run(drops: &VecDeque<u64>, from: u64, until: u64) -> u64 {
    let mut run = 0;
    while from + run < until && drops.binary_search(&(from + run)).is_ok() {
        run += 1;
    }
    run
}

/// An unfired shot is explained when the server ran a synthesised input frame for its client
/// within this many ticks of the shot's tick: the press was in a frame that arrived late
/// (NETC-25).
pub const UNFIRED_EXPLAINED_TICKS: u64 = 5;

/// The validators `AntiCheatServerPlugin::register_engine_validators` registers, by name. The
/// soak judges that the server ran every one of them (C11): a validator that stopped
/// registering would otherwise leave the soak passing without its check.
pub const ENGINE_VALIDATORS: [&str; 6] = [
    "anticheat.input",
    "anticheat.rpc",
    "anticheat.movement",
    "anticheat.fire_rate",
    "anticheat.unmatched_claims",
    "anticheat.line_of_sight",
];
/// How far a client's copy of a player may stand from the server's at the end, in metres.
pub const END_STATE_M: f64 = 0.05;
/// The spec files the limits come from, relative to the project root.
pub const REPLICATION_SPEC: &str = "docs/game-engine/modules/networking/replication.md";
pub const PREDICTION_SPEC: &str =
    "docs/game-engine/modules/networking/prediction-lag-compensation.md";

/// A fault a test injects to show the run fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Fault {
    /// One client's copy of another player is moved a metre while everyone stands still: the
    /// server has nothing new to send, so the copy stays wrong.
    MovedCopy { client: usize },
    /// One client gets a clean link instead of the configured one.
    CleanLinkFor { client: usize },
    /// The first `NetWeapon` in one client's world (whichever its query returns first, not
    /// necessarily its own weapon) gets seven more rounds after everyone has stood still,
    /// outside prediction; its pawn's position stays right (VER-13, N2).
    CorruptedWeapon { client: usize },
    /// The server clears one client's fire button from the first press after T0 to its
    /// release, after taking the input and before gameplay reads it: the frames arrive, so no
    /// synthesised frame excuses the shots the client predicted (VER-13, N4).
    DroppedFire { client: usize },
}

/// What to run.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SoakConfig {
    pub clients: usize,
    /// Simulated seconds measured from T0.
    pub seconds: u64,
    pub seed: u64,
    /// Each way, so the round trip is twice this.
    pub latency_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub fault: Option<Fault>,
    /// Whether a shot with no verdict fails the run unless it meets the late-claim bar
    /// (NETC-25 PR 2, L14: a phantom, or a claim that never reached the server within `h`).
    /// Otherwise only an unfired shot with no synthesised frame beside it does. Both forms are
    /// strict since NETC-25 PR 2.
    pub strict_unfired: bool,
    /// A latency spike on one client's link (NETC-28's scenario; none in the gate).
    pub spike: Option<Spike>,
    /// Upstream input messages dropped on purpose (NETC-25's engine-level scenarios; none in the
    /// gate).
    pub drops: Vec<ScriptedDrop>,
    /// Snapshots to one client dropped on purpose (NETC-51's scenarios; none in the gate).
    pub down_drops: Vec<DownDrop>,
    /// A whole-host stall (NETC-45's fixture; none in the gate).
    pub stall: Option<HostStall>,
}

/// NETC-45: a whole-host stall, as the gate host's in MCP-23's run 4. The server runs no frame
/// for `server_frames` frames from measured frame `at`, so every client hears nothing, and then
/// catches the ticks up, at most the kernel's catch-up a frame (`MAX_TICKS_PER_ADVANCE`), with
/// none dropped: run 4's states came back 16 to 20 ticks behind and then caught up (with
/// `server_catch_up` off it runs one long frame instead, dropping the ticks past the catch-up,
/// NETC-54's case). Inside that,
/// `client`'s frames stop for `client_frames` frames from `client_at`, and one frame then takes
/// their time, running at most the catch-up and dropping the rest, as its kernel does. Nothing
/// is excused: the stall's states older than the ring are skipped, not snapped to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HostStall {
    pub at: u64,
    pub server_frames: u64,
    pub server_catch_up: bool,
    pub client: usize,
    pub client_at: u64,
    pub client_frames: u64,
}

impl HostStall {
    /// Run 4's: the server silent for 13 frames 10 s in, and client 0's frames paused for 10
    /// (165 ms) from its third.
    pub fn netc45() -> Self {
        Self {
            at: 600,
            server_frames: 13,
            server_catch_up: true,
            client: 0,
            client_at: 603,
            client_frames: 10,
        }
    }

    /// The length of the client's frame `frame`: `None` while paused, then one frame with their
    /// time, else one frame.
    fn client_dt(&self, frame: u64) -> Option<f64> {
        let (at, frames) = (self.client_at, self.client_frames);
        if frame >= at && frame < at + frames {
            None
        } else if frame == at + frames {
            Some((frames + 1) as f64 * harness::DT)
        } else {
            Some(harness::DT)
        }
    }

    /// The length of the server's frame `frame`: `None` while paused, then frames of at most
    /// the kernel's catch-up until the paused ticks are run, else one frame.
    fn server_dt(&self, frame: u64) -> Option<f64> {
        let (at, frames) = (self.at, self.server_frames);
        if frame < at {
            return Some(harness::DT);
        }
        if frame < at + frames {
            return None;
        }
        if !self.server_catch_up {
            let long = frame == at + frames;
            return Some(if long { frames + 1 } else { 1 } as f64 * harness::DT);
        }
        // Ticks run by the end of the k-th frame after the pause.
        let cap = u64::from(euc_kernel::MAX_TICKS_PER_ADVANCE);
        let ran = |k: u64| (frames + k + 1).min(cap * (k + 1));
        let k = frame - (at + frames);
        let ticks = ran(k) - k.checked_sub(1).map_or(0, ran);
        Some(ticks as f64 * harness::DT)
    }
}

/// Drops the upstream datagrams of `client`'s frame that sends script tick `script_tick` as its
/// input message's newest frame: the conditioner loses everything that client sends in that
/// frame, and nothing else changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ScriptedDrop {
    pub client: usize,
    pub script_tick: u64,
}

/// Drops every datagram the server sends `client` on measured frame `frame`: the client's
/// conditioner loses them as they reach it, and nothing else changes (NETC-51).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DownDrop {
    pub client: usize,
    pub frame: u64,
}

/// One client's link stalls: every packet either way is `latency_ms` late for `ticks` ticks
/// from tick `at` of the measured time, then the configured link returns. Its effects on that
/// client inside the excused window ([`Spike::excused_ticks`]) are reported, and allowed only
/// within bounds: snaps and skips, at most one resync, and unfired shots predicted between the
/// spike and the client's first compare inside its history after it. Everything else is
/// judged as usual.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Spike {
    pub client: usize,
    pub at: u64,
    pub latency_ms: f32,
    pub ticks: u64,
}

/// Clock sync's resync debounce, and the reports of its cool-down after one (euc_netcode
/// `clock.rs`; a report comes with every server tick).
const CLOCK_RESYNC_DEBOUNCE: u64 = 3;
const CLOCK_RESYNC_COOLDOWN: u64 = 3;

impl Spike {
    /// NETC-28's loopback scenario: client 0's link at 400 ms for 2 ticks, 10 s in.
    pub fn netc28() -> Self {
        Self {
            client: 0,
            at: 600,
            latency_ms: 400.0,
            ticks: 2,
        }
    }

    /// The excused window in ticks at `tick_hz`, for a history ring of `ring_ticks`: the
    /// spike, the round trip at its latency (the last stalled state and the input acks behind
    /// it), a ring of states that snap or are skipped, and clock sync's resync (its debounce,
    /// then a cool-down of its reports and a round trip at the spike's latency).
    pub fn excused_ticks(&self, tick_hz: u32, ring_ticks: u64) -> u64 {
        let rtt = (f64::from(self.latency_ms) * 2.0 * f64::from(tick_hz) / 1000.0).ceil() as u64;
        self.ticks + rtt + ring_ticks + CLOCK_RESYNC_DEBOUNCE + CLOCK_RESYNC_COOLDOWN + rtt
    }

    /// Whether measured tick `frame` is in the excused window.
    pub fn excuses(&self, frame: u64, tick_hz: u32, ring_ticks: u64) -> bool {
        frame >= self.at && frame < self.at + self.excused_ticks(tick_hz, ring_ticks)
    }
}

impl SoakConfig {
    /// The gate's shape: 100 ms round trip, 1% loss.
    pub fn gate(clients: usize, seconds: u64, seed: u64) -> Self {
        Self {
            clients,
            seconds,
            seed,
            latency_ms: 50.0,
            jitter_ms: 2.0,
            loss_pct: 1.0,
            fault: None,
            strict_unfired: true,
            spike: None,
            drops: Vec::new(),
            down_drops: Vec::new(),
            stall: None,
        }
    }

    fn rtt_ms(&self) -> f32 {
        self.latency_ms * 2.0
    }
}

/// The limits a run is judged against.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SoakBudgets {
    /// Per client, down, averaged over the run: replication's P3 row, target.
    pub down_avg_bytes_per_s: f64,
    /// Per client, down, any one second: the same row's hard limit.
    pub down_peak_bytes_per_s: f64,
    /// A drawn jump over this is a visible snap: prediction's misprediction row.
    pub snap_m: f64,
    /// The share of corrections that may be visible snaps: that row's target.
    pub snap_share: f64,
    /// The share of shots whose confirm must arrive within the limit: prediction's hit verdict
    /// latency row (NETC-25's Resolution, judged by NETC-32's direct rows).
    pub verdict_share: f64,
    /// Ticks over the round trip and the input buffer's target a confirm may take: the same
    /// row. Every confirm may take one tick more (the hard limit).
    pub verdict_extra_ticks: u64,
    /// No correction may move a pawn further: `netcode.snap_distance_m` as the clients run it.
    pub snap_distance_m: f64,
}

fn spec_row(root: &Path, doc: &str, krate: &str, metric: &str) -> Result<BudgetRow, String> {
    let path = root.join(doc);
    let text =
        std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    parse_budget_table(doc, krate, &text)
        .into_iter()
        .find(|row| row.metric.starts_with(metric))
        .ok_or_else(|| format!("{doc} has no budget row starting `{metric}`"))
}

/// The number written just before `unit` in a budget cell: `24` in `≤ 24 KB/s avg`, `5` in
/// `(> 5 cm)`, `99` in `for 99%`. The unit may follow a space or be attached.
fn number_before(cell: &str, unit: &str) -> Result<f64, String> {
    let clean = |word: &str| -> Option<f64> {
        word.trim_matches(|c: char| !(c.is_ascii_digit() || c == '.'))
            .replace(',', "")
            .parse::<f64>()
            .ok()
    };
    let words: Vec<&str> = cell.split_whitespace().collect();
    for (at, word) in words.iter().enumerate() {
        if let Some(number) = word.strip_suffix(unit).filter(|n| !n.is_empty())
            && let Some(value) = clean(number)
        {
            return Ok(value);
        }
        if word
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '%')
            .starts_with(unit)
            && at > 0
            && let Some(value) = clean(words[at - 1])
        {
            return Ok(value);
        }
    }
    Err(format!("no number in {unit} in the budget cell `{cell}`"))
}

impl SoakBudgets {
    /// The limits from the module specs' "Performance budgets" rows under `root` (the project
    /// root): replication's "P3: downstream per client" and prediction's "Misprediction visible
    /// snaps" and "Hit verdict latency".
    pub fn from_specs(root: &Path) -> Result<Self, String> {
        let down = spec_row(
            root,
            REPLICATION_SPEC,
            "euc_replication",
            "P3: downstream per client",
        )?;
        let snaps = spec_row(
            root,
            PREDICTION_SPEC,
            "euc_netcode",
            "Misprediction visible snaps",
        )?;
        let verdicts = spec_row(root, PREDICTION_SPEC, "euc_netcode", "Hit verdict latency")?;
        Ok(Self {
            down_avg_bytes_per_s: number_before(&down.target, "KB/s")? * 1000.0,
            down_peak_bytes_per_s: number_before(&down.hard_limit, "KB/s")? * 1000.0,
            snap_m: number_before(&snaps.metric, "cm")? / 100.0,
            snap_share: number_before(&snaps.target, "%")? / 100.0,
            verdict_share: number_before(&verdicts.target, "%")? / 100.0,
            verdict_extra_ticks: number_before(&verdicts.target, "tick")? as u64,
            snap_distance_m: f64::from(
                NetcodeConfig::default()
                    .prediction
                    .smoothing
                    .snap_distance_m,
            ),
        })
    }
}

/// One client over the run.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ClientRow {
    pub client: usize,
    /// Ticks after T0 on which it was not connected, not synced or did not predict its pawn.
    pub unstable_ticks: u64,
    /// Hard resyncs after T0.
    pub resyncs: u64,
    pub rtt_ms: f32,
    /// Packets the server sent it after T0, and the share of them it counted lost.
    pub down_packets: u64,
    pub down_loss_pct: f64,
    /// UDP payload the server sent it a second, as the budget is stated (transport's spec):
    /// judged.
    pub down_avg_bytes_per_s: f64,
    pub down_peak_bytes_per_s: u64,
    /// The same with 28 bytes of IP and UDP header a datagram. Reported.
    pub down_wire_avg_bytes_per_s: f64,
    /// Entities relevant to it at the end of the measured time, and replication's snapshot
    /// bytes a second for it.
    pub relevant_entities: u32,
    pub snapshot_bytes_per_s: u32,
    /// Bytes it sent a second, with headers. Reported.
    pub up_avg_bytes_per_s: f64,
    pub rollbacks: u64,
    pub resimulated_ticks: u64,
    /// Reconciles that corrected something (a rollback, or a state outside the history).
    pub corrections: u64,
    /// Of those, the ones whose drawn jump passed the snap limit.
    pub visible_snaps: u64,
    pub max_correction_m: f32,
    pub max_drawn_snap_m: f32,
    /// Shots its prediction fired.
    pub shots: u64,
    /// Of those, shots the server judged, by its own `HitResolved` events for this client's
    /// shots (seen before the give-up); not the verdicts' arrival at the client.
    pub verdicts: u64,
    /// Shots its prediction fired that the server never fired: no verdict within two seconds.
    pub shots_unfired: u64,
    /// Of those, the ones with no synthesised server input frame within
    /// [`UNFIRED_EXPLAINED_TICKS`] of the shot's tick.
    pub shots_unfired_unexplained: u64,
    /// Unfired shots with no late input beside them that a spike excuses, as (measured tick
    /// fired, predicted tick), and the count (reported; not in `shots_unfired_unexplained`).
    pub shots_unfired_excused: u64,
    pub shots_unfired_excused_at: Vec<[u64; 2]>,
    /// NETC-32's direct rows: shots whose hit confirm reached the client, those within the
    /// limit (round trip + the server's buffer target + the row's extra, at the shot), those
    /// over the hard limit (one tick more), the most ticks one took, and shots the server
    /// judged whose confirm never came within the give-up.
    pub confirms: u64,
    pub confirms_in_limit: u64,
    /// Over the hard limit with no loss to account for it (NETC-51): judged at 0.
    pub confirms_over_hard: u64,
    /// Over the hard limit with a lost carrying snapshot or a late-fire tick for every tick
    /// over the limit (NETC-51): reported.
    pub confirms_over_hard_explained: u64,
    /// NETC-51 (reported): confirms delayed by a run of lost snapshots from the judging frame,
    /// and shots the server fired after their predicted tick.
    pub confirms_after_drops: u64,
    pub confirms_fired_late: u64,
    /// NETC-51: the most frames from judging to arrival of a confirm with no lost run
    /// (reported), the most frames from judging to arrival less the lost run of any confirm,
    /// and the confirms over the leg bound (judged at 0 on loopback).
    pub confirm_leg_lossless_max: u64,
    pub confirm_residual_max: u64,
    pub confirms_residual_over: u64,
    /// Confirms whose fire event's judging the soak never saw (reported; expected 0).
    pub confirms_unjudged: u64,
    /// The first confirms judged late: over the hard limit unexplained, or over the leg bound.
    pub late_confirms: Vec<LateConfirm>,
    /// Confirms as attributed: the first of the run, then those a loss delayed (NETC-51's tests
    /// read them).
    pub confirm_log: Vec<LateConfirm>,
    pub confirm_max_ticks: u64,
    pub confirms_missing: u64,
    /// Confirms whose wait overlapped a spike's excused window on this client: reported, not
    /// judged (NETC-32).
    pub confirms_excused: u64,
    /// Confirms the server dropped unacked (pushed out of its ring of 8, or too old): bar 0.
    pub confirms_overflowed: u64,
    pub interp_frames: u64,
    pub interp_starved_frames: u64,
    /// Server ticks that ran this client's pawn on a synthesised input frame, because its own
    /// had not arrived (reported). A press in such a frame is a shot the server never fires.
    pub server_inputs_synthesized: u64,
    /// Of those, ticks whose real frame arrived afterwards (reported).
    pub server_inputs_late: u64,
    /// NETC-25 (reported): frames redundancy delivered after their own message was lost or
    /// late; the input buffer's target, jitter and late bump at the end; the 5th percentile of
    /// its frames' arrival margin in ticks.
    pub server_inputs_recovered: u64,
    pub buffer_target_ticks: f32,
    pub buffer_jitter_ticks: f32,
    pub buffer_late_bump_ticks: f32,
    pub buffer_margin_p5_ticks: f32,
    /// NETC-25 (reported): unfired shots the server's own count shows it fired (it matched no
    /// claim, so it sent no verdict), and each unfired shot.
    pub shots_unfired_fired: u64,
    pub unfired_at: Vec<UnfiredShot>,
    /// Each shot's path, graded from the server's own records (NETC-25, reported).
    pub shot_paths: ShotPaths,
    /// Its prediction from its first predicted tick, through the connect and to T0 too
    /// (NETC-28; judged as `prediction`).
    #[serde(serialize_with = "crate::net_soak_udp::wire_json")]
    pub prediction: soak::records::PredictionRow,
}

/// One second of the run, over every client.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SecondRow {
    pub second: u64,
    pub down_max_bytes: u64,
    pub down_mean_bytes: u64,
    pub up_mean_bytes: u64,
    pub rollbacks: u64,
    pub resimulated_ticks: u64,
    pub corrections: u64,
    pub visible_snaps: u64,
    pub shots: u64,
    pub starved_frames: u64,
}

/// What anti-cheat filed.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AntiCheatRow {
    /// Validators the server plugin runs.
    pub validators: usize,
    /// Their names, in the order they run.
    pub validator_names: Vec<&'static str>,
    pub info: u64,
    pub review: u64,
    pub restrict: u64,
    /// Review cases opened.
    pub cases: u64,
    /// Server seats in the scene: none, and never counted as clients.
    pub seats: u64,
    /// The first few events at `Review` or above, for the failure message.
    pub first: Vec<String>,
}

/// A client holding a replicated component that differs from the server's view of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ComponentMismatch {
    pub client: usize,
    /// The entity's net id bits.
    pub net_entity: u32,
    /// The first differing component's name, or `None` when only one side holds the entity.
    pub component: Option<String>,
}

/// The players as each side has them once everyone stands still.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct EndState {
    /// Clients whose players do not match the server's, with the worst distance in metres.
    pub mismatched: Vec<(usize, f64)>,
    pub max_distance_m: f64,
    /// Clients whose replicated state differs from the server's view of them, the first
    /// difference each (VER-13): every replicated component of every entity the client holds,
    /// as the codec encodes it, so a value within one quantum of the server's compares equal.
    pub components_mismatched: Vec<ComponentMismatch>,
    /// Players another pushed at least once (their running push total moved). Reported, not
    /// judged: the mover holds pawns at the skin, so a meeting need not push (R150, R151).
    pub pushed_players: u64,
    /// Players that met another pawn (pushed, or held at contact): pushed at least once, or a
    /// contact tick, the nearest pawn within two radii, a skin and 1 cm (R149, R151(1)).
    pub met_players: u64,
    /// Ticks on which a player's push total moved, the least, median and most over the players.
    /// Reported.
    pub pushed_ticks: [u64; 3],
    pub confirmed_hits: u64,
    /// The furthest any player walked from its start, metres: bots that never move pass nothing.
    pub min_travel_m: f64,
    pub min_turn_rad: f32,
}

impl SoakReport {
    /// The soak's two claims on pawn contact (R151 of
    /// `reviews/phys25-prb-measurement-plan-review.md`), judged by the test that asserts the
    /// exercise: every player met another pawn, and the push path ran, with at least as many push
    /// episodes in all as there are clients and a raw character push on some tick. The floor
    /// comes from the client count, not from any run's figures. `Err` says which failed.
    pub fn contact_claims(&self) -> Result<(), String> {
        let clients = self.clients.len() as u64;
        let (e, n) = (&self.end_state, &self.encounters);
        if e.met_players != clients {
            return Err(format!(
                "{} of {clients} players met another pawn",
                e.met_players
            ));
        }
        if n.episodes_total < clients || n.raw_push_ticks == 0 {
            return Err(format!(
                "the push path: {} push episodes for {clients} clients, {} ticks with a raw character push",
                n.episodes_total, n.raw_push_ticks
            ));
        }
        Ok(())
    }
}

/// How often the players met, per client, reported (PHYS-25 PR B's R149): the soak's exposure to
/// pawn pushes and to walls, and the move report's fields (R140).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Encounters {
    /// Least, median and most over the clients: push episodes (runs of credited push ticks, a
    /// new one after 60 ticks without), contact ticks (the nearest pawn within two radii, a skin
    /// and 1 cm), start overlaps (a tick starting with the nearest pawn's gap under 0).
    pub episodes: [u64; 3],
    pub contact_ticks: [u64; 3],
    pub start_overlaps: [u64; 3],
    /// Totals over the clients.
    pub episodes_total: u64,
    pub contact_ticks_total: u64,
    pub start_overlaps_total: u64,
    /// Ticks on which the step reported a raw character push, a walkable static push, a steep
    /// static push, and both a steep static and a character push (where ACHT-12's per-wall rule
    /// acts), totalled over the clients.
    pub raw_push_ticks: u64,
    pub static_push_ticks: u64,
    pub steep_push_ticks: u64,
    pub static_and_character_ticks: u64,
    /// Steep pushes with a character push in the same step, and without.
    pub steep_pressed: u64,
    pub steep_unpressed: u64,
    /// Every steep push without a character push over 1 mm: (frame, client, metres); the first
    /// 64.
    pub unpressed_over_mm: Vec<(u64, usize, f32)>,
    pub unpressed_over_mm_count: u64,
}

/// One shot a client predicted that drew no verdict (NETC-25, reported).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct UnfiredShot {
    pub sequence: u32,
    /// The measured tick it was fired on, and its predicted tick.
    pub frame: u64,
    pub tick: u64,
    /// Ticks to the nearest server tick that ran this client on a synthesised frame, if any of
    /// the last 64 did.
    pub nearest_synthesized: Option<u64>,
    /// The server's own shot count for this client's weapon had passed it: fired, no verdict.
    pub server_fired: bool,
}

/// Where a shot's verdict time goes (NETC-25, reported): percentiles over every shot judged.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct VerdictBreakdown {
    pub samples: usize,
    /// The client's predicted lead when it fired, in ticks.
    pub lead_p50_ticks: f32,
    pub lead_p99_ticks: f32,
    /// How early the shot's input frame reached the server, in ticks: p5 and p50.
    pub margin_p5_ticks: f32,
    pub margin_p50_ticks: f32,
    /// Shots whose tick the server ran on a synthesised frame.
    pub synthesized: usize,
    /// Server ticks from the shot's tick to the verdict.
    pub judge_p50_ticks: u32,
    pub judge_p99_ticks: u32,
}

/// Ticks from a client's shot to the server's verdict reaching that client, over every shot.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UnfiredShots {
    pub shots: u64,
    /// Shots a client's prediction fired and the server never did.
    pub unfired: u64,
    /// Of those, the ones beside a synthesised server input frame for that client: the press
    /// was in a frame that arrived late.
    pub explained: u64,
    pub unexplained: u64,
    /// Of the rest, the spiked client's shots predicted between the spike and its first
    /// compare inside its history after it (reported; see [`Spike`]).
    pub excused: u64,
    /// Whether every shot with no verdict was judged against the late-claim bar
    /// ([`crate::shot_path::ShotPaths::late_claim_failure`]): in both forms since NETC-25 PR 2.
    pub strict_judged: bool,
    /// Whether "every unfired shot is explained" was judged: always.
    pub explained_judged: bool,
    pub note: &'static str,
}

/// NETC-32's direct rows: each shot from its fire on the client to its fire event's hit confirm
/// arriving there, against the limit at the shot (the client's measured round trip and the
/// server's input buffer target, both in ticks, plus the row's extra tick). Judged: 99% within
/// the limit, all within one tick more, none missing, none overflowed.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ConfirmTicks {
    pub p50: u32,
    pub p99: u32,
    pub max: u32,
    pub samples: usize,
    pub in_limit: u64,
    /// Over the hard limit, unexplained (judged at 0) and explained by loss (reported;
    /// NETC-51).
    pub over_hard: u64,
    pub over_hard_explained: u64,
    /// NETC-51: frames from the server's judging to the confirm's arrival, every confirm
    /// (reported); confirms delayed by a lost run and shots fired late (reported); the most
    /// frames a confirm with no lost run took (reported); the most frames less the lost run, the
    /// bound on it (the link's one-way latency and jitter + 1 tick) and the confirms over it
    /// (judged at 0); confirms with no judging seen (reported, expected 0).
    pub leg_p50: u32,
    pub leg_p99: u32,
    pub leg_max: u32,
    pub after_drops: u64,
    pub fired_late: u64,
    pub leg_lossless_max: u64,
    pub residual_max: u64,
    pub residual_bound: u64,
    pub residual_over: u64,
    pub unjudged: u64,
    /// The limits the shots were judged against, least and most.
    pub limit_min: u64,
    pub limit_max: u64,
    pub missing: u64,
    pub overflowed: u64,
    /// Confirms whose wait overlapped a spike's excused window: reported, not judged.
    pub excused: u64,
}

/// One confirm as NETC-51 attributes it: its shot, the frames it was fired, judged and
/// confirmed on, its limit, the run of snapshots lost from the judging frame, and the ticks the
/// server fired it after its predicted tick.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LateConfirm {
    pub sequence: u32,
    pub fired: u64,
    pub judged: Option<u64>,
    pub arrived: u64,
    pub limit: u64,
    pub lost_run: u64,
    pub late_fire: u64,
}

/// How far corrections moved a pawn, in metres, over every correction of every client.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CorrectionDistances {
    pub p50_m: f32,
    pub p99_m: f32,
    pub max_m: f32,
    pub samples: usize,
}

/// Replication's snapshot bytes for the client it sent the most to, a second, averaged over
/// that client's sends since it connected: by class, by component, and per relevant entity.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BytesBreakdown {
    pub client: usize,
    pub relevant_entities: u32,
    pub snapshot_bytes_per_s: u32,
    pub bytes_per_relevant_entity_per_s: f64,
    pub by_class: Vec<(String, u32)>,
    pub by_component: Vec<(String, u32)>,
}

/// The server `App`'s frame alone, in wall time. Never judged.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TickTime {
    pub judged: bool,
    pub p50_us: u32,
    pub p95_us: u32,
    pub p99_us: u32,
    pub samples: usize,
    pub note: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub criterion: &'static str,
    pub detail: String,
}

/// A run's report.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SoakReport {
    pub scene: &'static str,
    pub config: SoakConfig,
    pub budgets: SoakBudgets,
    /// Why the run never reached T0, when it did not.
    pub not_started: Option<String>,
    pub ticks: u64,
    pub clients: Vec<ClientRow>,
    pub seconds: Vec<SecondRow>,
    pub anticheat: AntiCheatRow,
    pub detectors: Vec<String>,
    pub end_state: EndState,
    pub encounters: Encounters,
    /// NETC-32: fire to hit confirm at the client, judged.
    pub confirm_ticks: ConfirmTicks,
    pub unfired_shots: UnfiredShots,
    pub verdict_breakdown: VerdictBreakdown,
    /// Every client's shot paths together (NETC-25, reported).
    pub shot_paths: ShotPaths,
    pub correction_distances: CorrectionDistances,
    /// NETC-42's trace class, reported.
    pub netc42: crate::netc42::Netc42Row,
    pub bytes: BytesBreakdown,
    pub failures: Vec<Failure>,
    pub passed: bool,
    pub server_tick_time: TickTime,
    /// Wall seconds the run took.
    pub wall_s: f64,
}

impl SoakReport {
    /// The report without its wall-time fields: equal for two runs of one configuration.
    pub fn deterministic(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        if let Some(map) = value.as_object_mut() {
            map.remove("server_tick_time");
            map.remove("wall_s");
        }
        value
    }

    /// A screen of text: the verdict, each criterion's numbers and every failure.
    pub fn summary(&self) -> String {
        let c = &self.clients;
        let max = |f: &dyn Fn(&ClientRow) -> f64| c.iter().map(f).fold(0.0f64, f64::max);
        let sum = |f: &dyn Fn(&ClientRow) -> u64| c.iter().map(f).sum::<u64>();
        let mut out = format!(
            "net soak {}: {} clients, {} s, seed {}, {} ms round trip, {}% loss ({})\n",
            if self.passed { "PASSED" } else { "FAILED" },
            self.config.clients,
            self.config.seconds,
            self.config.seed,
            self.config.rtt_ms(),
            self.config.loss_pct,
            self.scene,
        );
        out += &format!(
            "  down per client (UDP payload): worst average {:.0} B/s (limit {:.0}), worst second {:.0} B (limit {:.0}); with IP and UDP headers {:.0} B/s\n",
            max(&|r| r.down_avg_bytes_per_s),
            self.budgets.down_avg_bytes_per_s,
            max(&|r| r.down_peak_bytes_per_s as f64),
            self.budgets.down_peak_bytes_per_s,
            max(&|r| r.down_wire_avg_bytes_per_s),
        );
        out += &format!(
            "  prediction (from connect): compared {}, inside the history {}, skipped from before the history {} ({} at start), snaps after the warm-up {} judged, {} in a spike (reported); older than the ring skipped {} in {} windows ({} recovered, longest {} ticks, {} in a spike), past a window's deadline {} (judged){}\n",
            sum(&|r| r.prediction.compared),
            sum(&|r| r.prediction.in_history),
            sum(&|r| r.prediction.before_history),
            sum(&|r| r.prediction.start_before_history),
            sum(&|r| r.prediction.late_too_old + r.prediction.late_ahead),
            sum(&|r| r.prediction.excused_snaps),
            sum(&|r| r.prediction.too_old_skipped),
            sum(&|r| r.prediction.skip_windows),
            sum(&|r| r.prediction.skip_windows_recovered),
            self.clients
                .iter()
                .map(|r| r.prediction.longest_skip_window_ticks)
                .max()
                .unwrap_or(0),
            sum(&|r| r.prediction.excused_too_old_skipped),
            sum(&|r| r.prediction.late_skips_past_deadline),
            self.config.spike.map_or(String::new(), |s| {
                let r = self.clients.get(s.client);
                let p = r.map(|r| &r.prediction);
                format!(
                    "; spike on client {} at tick {}: {} ms for {} ticks, excused for {} ticks from predicted tick {:?}, recovered at predicted tick {:?}, with {} resyncs and unfired shots excused at (tick fired, predicted tick) {:?}",
                    s.client,
                    s.at,
                    s.latency_ms,
                    s.ticks,
                    p.map_or(0, |p| s.excused_ticks(
                        (p.warmup_ticks / soak::records::PREDICTION_WARMUP_SECONDS) as u32,
                        p.ring_ticks
                    )),
                    p.and_then(|p| p.excused_from_tick),
                    p.and_then(|p| p.recovered_tick),
                    p.map_or(0, |p| p.excused_resyncs),
                    r.map(|r| &r.shots_unfired_excused_at[..]).unwrap_or_default(),
                )
            }),
        );
        out += &format!(
            "  up per client: worst average {:.0} B/s (reported)\n",
            max(&|r| r.up_avg_bytes_per_s)
        );
        out += &format!(
            "  corrections {}, visible snaps {} (limit {:.1}%), largest correction {:.3} m, rollbacks {}, re-simulated ticks {}\n",
            sum(&|r| r.corrections),
            sum(&|r| r.visible_snaps),
            self.budgets.snap_share * 100.0,
            max(&|r| f64::from(r.max_correction_m)),
            sum(&|r| r.rollbacks),
            sum(&|r| r.resimulated_ticks),
        );
        out += &format!(
            "  shots {}, judged by the server {}, no verdict {} ({} with no late input beside them)\n",
            sum(&|r| r.shots),
            sum(&|r| r.verdicts),
            sum(&|r| r.shots_unfired),
            sum(&|r| r.shots_unfired_unexplained),
        );
        let k = &self.confirm_ticks;
        out += &format!(
            "  hit confirms (NETC-32, judged): {} shots, fire to confirm p50 {} p99 {} max {} ticks; within the limit (round trip + buffer target + {}, {} to {} ticks) {} ({:.2}%, need {:.0}%); over the hard limit (plus a tick per loss that delayed it) {}, explained by loss {} (reported); judged and never confirmed {}; overflowed {}; in a spike's excused window {} (reported); judging to confirm (NETC-51) p50 {} p99 {} max {} frames, {} delayed by lost snapshots and {} fired late (reported), at most {} with no loss (reported), less the lost run at most {} (bound {}, over it {}); no judging seen {}\n",
            k.samples,
            k.p50,
            k.p99,
            k.max,
            self.budgets.verdict_extra_ticks,
            k.limit_min,
            k.limit_max,
            k.in_limit,
            if k.samples == 0 { 0.0 } else { k.in_limit as f64 * 100.0 / k.samples as f64 },
            self.budgets.verdict_share * 100.0,
            k.over_hard,
            k.over_hard_explained,
            k.missing,
            k.overflowed,
            k.excused,
            k.leg_p50,
            k.leg_p99,
            k.leg_max,
            k.after_drops,
            k.fired_late,
            k.leg_lossless_max,
            k.residual_max,
            k.residual_bound,
            k.residual_over,
            k.unjudged,
        );
        let b = &self.verdict_breakdown;
        out += &format!(
            "  verdict breakdown (NETC-25, reported, ticks): {} judged; lead at fire p50 {:.2} p99 {:.2}; arrival margin p5 {:.2} p50 {:.2}; on a synthesised frame {}; shot to judged p50 {} p99 {}; buffer target max {:.2}, late bump max {:.2}, margin p5 min {:.2}, recovered {}\n",
            b.samples,
            b.lead_p50_ticks,
            b.lead_p99_ticks,
            b.margin_p5_ticks,
            b.margin_p50_ticks,
            b.synthesized,
            b.judge_p50_ticks,
            b.judge_p99_ticks,
            max(&|r| f64::from(r.buffer_target_ticks)),
            max(&|r| f64::from(r.buffer_late_bump_ticks)),
            c.iter().map(|r| r.buffer_margin_p5_ticks).fold(f32::INFINITY, f32::min),
            sum(&|r| r.server_inputs_recovered),
        );
        out += &self.shot_paths.summary();
        let d = &self.correction_distances;
        out += &format!(
            "  correction distance: p50 {:.3} m, p99 {:.3} m, max {:.3} m (snap distance {:.1} m)\n",
            d.p50_m, d.p99_m, d.max_m, self.budgets.snap_distance_m
        );
        out += &crate::netc42::summary(&self.netc42);
        let y = &self.bytes;
        out += &format!(
            "  snapshot bytes, client {}: {} B/s over {} relevant entities ({:.0} B/s each); by component {:?}\n",
            y.client, y.snapshot_bytes_per_s, y.relevant_entities, y.bytes_per_relevant_entity_per_s, y.by_component
        );
        out += &format!(
            "  anti-cheat: {} validators, info {}, review {}, restrict {}, cases {}, seats {}\n",
            self.anticheat.validators,
            self.anticheat.info,
            self.anticheat.review,
            self.anticheat.restrict,
            self.anticheat.cases,
            self.anticheat.seats,
        );
        out += &format!(
            "  players: {} met another pawn, {} pushed by another (ticks pushed: least {}, median {}, most {}), {} confirmed hits, least travel {:.1} m; end state within {:.3} m\n",
            self.end_state.met_players,
            self.end_state.pushed_players,
            self.end_state.pushed_ticks[0],
            self.end_state.pushed_ticks[1],
            self.end_state.pushed_ticks[2],
            self.end_state.confirmed_hits,
            self.end_state.min_travel_m,
            self.end_state.max_distance_m,
        );
        let e = &self.encounters;
        out += &format!(
            "  encounters (reported, R149): push episodes least {} median {} most {} (total {}); contact ticks {} {} {} ({}); start overlaps {} {} {} ({}); ticks with a raw character push {}, a walkable static push {}, a steep static push {} (pressed {}, unpressed {}, of them over 1 mm {}), a steep static and a character push {}\n",
            e.episodes[0], e.episodes[1], e.episodes[2], e.episodes_total,
            e.contact_ticks[0], e.contact_ticks[1], e.contact_ticks[2], e.contact_ticks_total,
            e.start_overlaps[0], e.start_overlaps[1], e.start_overlaps[2], e.start_overlaps_total,
            e.raw_push_ticks, e.static_push_ticks, e.steep_push_ticks, e.steep_pressed,
            e.steep_unpressed, e.unpressed_over_mm_count, e.static_and_character_ticks,
        );
        if !e.unpressed_over_mm.is_empty() {
            out += &format!(
                "  steep pushes over 1 mm with no character push (frame, client, m; the first 64): {:?}\n",
                e.unpressed_over_mm
            );
        }
        out += &format!(
            "  interpolation: {} starved of {} frames (reported)\n",
            sum(&|r| r.interp_starved_frames),
            sum(&|r| r.interp_frames),
        );
        let t = &self.server_tick_time;
        out += &format!(
            "  server tick (wall time, not judged): p50 {} us, p95 {} us, p99 {} us over {} ticks; run took {:.1} s\n",
            t.p50_us, t.p95_us, t.p99_us, t.samples, self.wall_s
        );
        for f in &self.failures {
            out += &format!("  FAIL {}: {}\n", f.criterion, f.detail);
        }
        out
    }
}

/// Client `client`'s link seed: the run's seed and the client, mixed (SplitMix64's finaliser).
fn link_seed(seed: u64, client: usize) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(client as u64 + 1));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn conditioner(config: &SoakConfig, client: usize) -> NetConditioner {
    let clean = config.fault == Some(Fault::CleanLinkFor { client });
    let model = if clean {
        LinkModel::default()
    } else {
        LinkModel {
            latency_ms: config.latency_ms,
            jitter: if config.jitter_ms > 0.0 {
                JitterModel::Normal {
                    sigma_ms: config.jitter_ms,
                }
            } else {
                JitterModel::None
            },
            loss: if config.loss_pct > 0.0 {
                LossModel::Random {
                    p: config.loss_pct / 100.0,
                }
            } else {
                LossModel::None
            },
            ..LinkModel::default()
        }
    };
    NetConditioner::symmetric(model, link_seed(config.seed, client))
}

// ---------- the run ----------

/// How many settle ticks of the server's views [`record_views`] keeps.
const VIEW_RING: usize = 64;

/// Keeps the server's view of every client at this tick.
fn record_views(
    scene: &Scene,
    views: &mut BTreeMap<euc_transport::ConnectionId, VecDeque<(u64, ReplicatedState)>>,
) {
    let tick = harness::server_tick(scene);
    let core = lock(&scene.replication);
    let world = lock(&scene.server_world);
    for i in 0..scene.clients.len() {
        let Some(conn) = scene.conn(i) else {
            continue;
        };
        let Some(view) = core.view(&world, conn) else {
            continue;
        };
        let ring = views.entry(conn).or_default();
        if ring.len() == VIEW_RING {
            ring.pop_front();
        }
        ring.push_back((tick, view));
    }
}

/// The first entity, and component if any, where the client's world differs from the server's
/// view of it at the tick the client holds it for (`None` component: only one side holds it).
fn first_component_difference(
    client: &euc_replication::ReplicationClient,
    world: &World,
    ring: &VecDeque<(u64, ReplicatedState)>,
    server_tick: u64,
) -> Option<(
    euc_replication::NetEntity,
    Option<euc_replication::ComponentNetId>,
)> {
    let (_, latest) = ring.back()?;
    let held = client.world_state(world);
    let at = |tick: u64| {
        ring.iter()
            .rev()
            .find(|(t, _)| *t <= tick)
            .map_or(latest, |(_, v)| v)
    };
    let components = |state: &ReplicatedState, net| {
        state
            .iter()
            .find(|(n, _)| *n == net)
            .map(|(_, c)| c.to_vec())
    };
    // Presence: the newest view's entities are the ones held.
    let nets = |state: &ReplicatedState| state.iter().map(|(n, _)| n).collect::<Vec<_>>();
    let (want, have) = (nets(latest), nets(&held));
    if want != have {
        let i = want.iter().zip(&have).take_while(|(a, b)| a == b).count();
        let net = match (want.get(i), have.get(i)) {
            (Some(a), Some(b)) => *a.min(b),
            (Some(n), None) | (None, Some(n)) => *n,
            (None, None) => return None,
        };
        return Some((net, None));
    }
    for (net, mine) in held.iter() {
        let Some(entity) = client.map().entity(net) else {
            continue;
        };
        let tick = if world.get::<Predicted>(entity).is_some() {
            server_tick
        } else {
            client.map().state_tick(net).unwrap_or(server_tick)
        };
        let theirs = components(at(tick), net).unwrap_or_default();
        if mine != theirs.as_slice() {
            let id = mine
                .iter()
                .zip(&theirs)
                .find(|(a, b)| a != b)
                .map(|(a, b)| a.0.min(b.0))
                .or_else(|| {
                    mine.get(theirs.len())
                        .or(theirs.get(mine.len()))
                        .map(|c| c.0)
                });
            return Some((net, id));
        }
    }
    None
}

/// Puts each predicted entity's predicted components in the client's `world` as they stand
/// at server tick `tick`, against the server's values then (`server`, at `tick`, by net id):
/// the prediction history's value at `tick`, or the world's own when the world no longer holds
/// what prediction produced last (something outside prediction changed it). A value that
/// [`PredictedComponent::matches`] the server's within its tolerance is written as the server's,
/// so the codec comparison after it sees no difference; any other stays the client's.
///
/// [`PredictedComponent::matches`]: euc_netcode::PredictedComponent::matches
fn at_server_tick(
    p: &euc_netcode::PredictionClient,
    client: &euc_replication::ReplicationClient,
    world: &mut World,
    server: &World,
    server_entities: &BTreeMap<euc_replication::NetEntity, Entity>,
    tick: u64,
) {
    use euc_gameplay_net::{
        NetAimStance, NetLoadout, NetMovementParams, NetPawnMotion, NetProjectile, NetWeapon,
    };
    fn put<T: euc_netcode::PredictedComponent + euc_ecs::Component + Copy + PartialEq>(
        p: &euc_netcode::PredictionClient,
        world: &mut World,
        e: Entity,
        theirs: Option<&T>,
        tick: u64,
    ) {
        let now = world.get::<T>(e).copied();
        let newest = p.newest_tick().and_then(|t| p.predicted_at::<T>(e, t));
        let mine = if now.is_some() && now != newest {
            now
        } else {
            p.predicted_at::<T>(e, tick)
        };
        let Some(mine) = mine else {
            return;
        };
        let value = match theirs {
            Some(theirs) if T::matches(&mine, theirs) => *theirs,
            _ => mine,
        };
        let _ = world.insert(e, value);
    }
    let predicted: Vec<(Entity, Option<Entity>)> = world
        .query_filtered::<Entity, With<Predicted>>()
        .iter(world)
        .map(|e| {
            let theirs = client
                .map()
                .net(e)
                .and_then(|net| server_entities.get(&net).copied());
            (e, theirs)
        })
        .collect();
    for (e, se) in predicted {
        put::<NetPawn>(p, world, e, se.and_then(|s| server.get::<NetPawn>(s)), tick);
        put::<NetPawnMotion>(
            p,
            world,
            e,
            se.and_then(|s| server.get::<NetPawnMotion>(s)),
            tick,
        );
        put::<NetAimStance>(
            p,
            world,
            e,
            se.and_then(|s| server.get::<NetAimStance>(s)),
            tick,
        );
        put::<NetMovementParams>(
            p,
            world,
            e,
            se.and_then(|s| server.get::<NetMovementParams>(s)),
            tick,
        );
        put::<NetWeapon>(
            p,
            world,
            e,
            se.and_then(|s| server.get::<NetWeapon>(s)),
            tick,
        );
        put::<NetLoadout>(
            p,
            world,
            e,
            se.and_then(|s| server.get::<NetLoadout>(s)),
            tick,
        );
        put::<NetProjectile>(
            p,
            world,
            e,
            se.and_then(|s| server.get::<NetProjectile>(s)),
            tick,
        );
    }
}

/// [`Fault::DroppedFire`]: on the server, after netcode takes the tick's inputs and before
/// gameplay reads them, clears `conn`'s fire button and its edges from the first tick it is
/// held to the first it is not.
fn drop_fire_press(scene: &mut Scene, conn: euc_transport::ConnectionId) {
    let Some(fire) = harness::intent().layout.schema().button_index("fire") else {
        return;
    };
    let mask = 1u64 << fire;
    let world = std::sync::Arc::clone(&scene.server_world);
    // 0: waiting for the press; 1: dropping it; 2: done.
    let mut stage = 0u8;
    scene.server.frame_loop_mut().add_phase_callback(
        euc_kernel::FramePhase::Tick,
        euc_netcode::NETCODE_TICK_ORDER + 1,
        "soak.fault.dropped_fire",
        move |_| {
            let mut world = lock(&world);
            let Some(inputs) = world.resource_mut::<euc_netcode::ServerInputs>() else {
                return;
            };
            let Some(frame) = inputs.by_connection.get_mut(&conn) else {
                return;
            };
            let held = frame.buttons & mask != 0;
            stage = match (stage, held) {
                (0, true) => 1,
                (1, false) => 2,
                (s, _) => s,
            };
            if stage == 1 {
                frame.buttons &= !mask;
                frame.edges.retain(|e| e.button != fire);
            }
        },
    );
}

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the run keeps per client between ticks.
#[derive(Default)]
struct Track {
    /// Counters at T0, and at the last second's edge.
    t0: Counters,
    edge: Counters,
    last: Counters,
    /// The newest shot sequence its prediction has shown.
    shot_seq: Option<u32>,
    /// Shots waiting for a verdict: sequence to the frame that fired it and the tick it was
    /// predicted on.
    fired: BTreeMap<u32, (u64, u64, f32)>,
    /// The newest server ticks that ran this client on a synthesised input frame.
    synthesized_at: VecDeque<u64>,
    synthesized_seen: u64,
    /// Unfired shots with no synthesised frame beside them: (frame fired, predicted tick).
    unexplained: Vec<[u64; 2]>,
    /// NETC-25: the server's input timing for this client, newest last (256 ticks).
    timing: VecDeque<euc_netcode::TakenTiming>,
    margins: Vec<f32>,
    /// The client's weapon on the server, for its own shot count.
    server_weapon: Option<Entity>,
    /// Every shot of the window with what the soak judged of it, the shots given up on (an
    /// index into it), its send record and the conditioner's upstream drops at T0 (NETC-25).
    shot_log: Vec<ClientShot>,
    given_up: BTreeMap<u32, usize>,
    sends: ClientSendRecorder,
    up_lost0: Option<u64>,
    seen_verdicts: BTreeSet<u32>,
    /// NETC-32: shots waiting for their fire event's hit confirm: sequence to (frame fired,
    /// predicted tick, the limit in ticks at the shot).
    awaiting: BTreeMap<u32, (u64, u64, u64)>,
    /// The fire events the server judged (its `FireOutcome`s), by first shot number, with the
    /// frame the soak saw the judging on.
    judged_fire: BTreeMap<u32, (u64, u64)>,
    /// NETC-51: the frames on which the conditioner dropped a datagram to this client, each
    /// once, the newest [`DOWN_DROP_FRAMES`] frames' worth, and its count at the last frame.
    down_drops: VecDeque<u64>,
    down_lost: Option<u64>,
    /// The server's synthesised and late input counts for this client at T0.
    synth0: (u64, u64),
    start: Option<[f64; 3]>,
    start_yaw: Option<f32>,
    travel_m: f64,
    turn_rad: f32,
    pushed: Option<[f64; 3]>,
    pushed_ever: bool,
    pushed_ticks: u64,
    /// R149's figures for this client.
    last_pushed_frame: Option<u64>,
    episodes: u64,
    contact_ticks: u64,
    start_overlaps: u64,
    /// Its nearest pawn's gap at the end of the last tick.
    gap: Option<f64>,
}

/// The per-client push trace (PHYS-25 PR B's R97, R111 and R125 of
/// `reviews/phys25-prb-measurement-plan-review.md`), printed when `EUC_SOAK_PUSH_TRACE` is set;
/// it only reads the server's components and the clients' correction reports. Per
/// client: its least gap to any other pawn, and every tick its push total moved, classed by how
/// the overlap arose: at spawn (the first 5 frames), at a discontinuity of either pawn (the last
/// 2 ticks), carried (the pair already inside depenetration's reach, the skin, at the
/// previous frame), or by both moving in
/// the same tick.
/// The pawn's diameter and skin, from the movement parameters the soak's pawns run: the trace's
/// gaps are between capsule surfaces (axis distance less a diameter), and "carried" means within
/// depenetration's reach, the skin.
fn pawn_sizes() -> (f64, f64) {
    let shape = euc_gameplay::MovementParams::default().shape(false);
    (2.0 * f64::from(shape.radius), f64::from(shape.skin))
}

struct PushTrace {
    on: bool,
    prev: Vec<Option<[f64; 3]>>,
    pushed: Vec<Option<[f64; 3]>>,
    least: Vec<(f64, usize, u64)>,
    events: Vec<Vec<(u64, usize, &'static str, f64)>>,
    /// Each client's largest correction, metres, the frame it came, and the script's buttons
    /// over the 30 frames before it.
    largest: Vec<(f32, u64, Vec<&'static str>)>,
    /// Frames on which the server ran each client on a synthesised input frame (its own was
    /// late or lost).
    synth: Vec<Vec<u64>>,
    /// Each client's nearest other pawn on every frame: (frame, gap at the skins' centres, who).
    nearest: Vec<Vec<(u64, f64, usize)>>,
    /// The same as each client draws it: its predicted pawn against the others' poses in its
    /// world (frame, gap).
    drawn_nearest: Vec<Vec<(u64, f64)>>,
    /// Each pawn's server state on every frame, for the window printed around each movement
    /// `Review` (R125 of the measurement review).
    rows: Vec<Vec<ReviewRow>>,
    /// Each movement `Review` about a client: (client, the event's tick, its detail).
    reviews: Vec<(usize, u64, String)>,
}

/// One pawn's server state after one frame, as the movement validator and the character
/// controller left it.
#[derive(Clone, Debug)]
struct ReviewRow {
    frame: u64,
    /// The motion sample's tick, feet, `pushed` total, mode code and discontinuity stamp.
    tick: u64,
    feet: [f64; 3],
    pushed: [f64; 3],
    mode: u8,
    discontinuity: Option<u64>,
    /// The controller's mode, crouch, ground and horizontal speed after the step, and the
    /// push out of other pawns it credited this step.
    movement: String,
    crouched: bool,
    grounded: bool,
    speed: f32,
    pushed_out: [f32; 3],
    /// The intent the server stepped: move axis, crouch, sprint, jump.
    intent: ([f32; 2], bool, bool, bool),
    /// Whether the input frame the server took for this tick was the client's own, and the
    /// client's late and synthesised frame counts so far.
    real_input: Option<bool>,
    late: u64,
    synthesized: u64,
}

impl PushTrace {
    fn new(n: usize) -> Self {
        Self {
            on: std::env::var_os("EUC_SOAK_PUSH_TRACE").is_some(),
            prev: vec![None; n],
            pushed: vec![None; n],
            least: vec![(f64::INFINITY, 0, 0); n],
            events: vec![Vec::new(); n],
            largest: vec![(0.0, 0, Vec::new()); n],
            synth: vec![Vec::new(); n],
            nearest: vec![Vec::new(); n],
            drawn_nearest: vec![Vec::new(); n],
            rows: vec![Vec::new(); n],
            reviews: Vec::new(),
        }
    }

    /// Records each pawn's row for the movement `Review` windows (R125).
    fn observe_rows(
        &mut self,
        server: &World,
        pawns: &[Entity],
        conns: &[Option<euc_transport::ConnectionId>],
        frame: u64,
    ) {
        if !self.on {
            return;
        }
        let inputs = server.resource::<euc_netcode::ServerInputs>();
        for (i, &e) in pawns.iter().enumerate() {
            let Some(m) = server.get::<euc_netcode::ServerMotion>(e).copied() else {
                continue;
            };
            let c = server.get::<euc_gameplay::CharacterMovement>(e);
            let intent = server
                .get::<euc_gameplay::PawnInput>(e)
                .map(|p| p.0)
                .unwrap_or_default();
            let conn = conns.get(i).copied().flatten();
            let stats = conn.and_then(|c| inputs.and_then(|x| x.stats.get(&c)));
            self.rows[i].push(ReviewRow {
                frame,
                tick: m.tick,
                feet: [m.feet.0.x, m.feet.0.y, m.feet.0.z],
                pushed: [m.pushed.x, m.pushed.y, m.pushed.z],
                mode: m.mode,
                discontinuity: m.discontinuity_tick,
                movement: c.map(|c| format!("{:?}", c.mode)).unwrap_or_default(),
                crouched: c.is_some_and(|c| c.crouched),
                grounded: c.is_some_and(|c| c.grounded),
                speed: c.map_or(0.0, |c| c.velocity.x.hypot(c.velocity.z)),
                pushed_out: c.map_or([0.0; 3], |c| {
                    [c.pushed_out.x, c.pushed_out.y, c.pushed_out.z]
                }),
                intent: (
                    [intent.move_axis.x, intent.move_axis.y],
                    intent.crouch,
                    intent.sprint,
                    intent.jump,
                ),
                real_input: conn
                    .and_then(|c| inputs.and_then(|x| x.timing.get(&c)))
                    .map(|t| t.real),
                late: stats.map_or(0, |s| s.late),
                synthesized: stats.map_or(0, |s| s.synthesized),
            });
        }
    }

    /// A movement `Review` about `client` at `tick`, printed with its window at the end.
    fn review(&mut self, client: usize, tick: u64, detail: String) {
        if self.on {
            self.reviews.push((client, tick, detail));
        }
    }

    /// The window around each movement `Review`: the client's rows from 30 ticks before to 5
    /// after, with its own speed as the validator measures it before the push cap (the feet's
    /// horizontal motion less the `pushed` difference, over the ticks between samples), and
    /// its nearest pawn.
    fn print_reviews(&self) {
        for (i, tick, detail) in &self.reviews {
            let (i, tick) = (*i, *tick);
            println!("review trace: client {i} at tick {tick}: {detail}");
            let rows = &self.rows[i];
            let mut prev: Option<&ReviewRow> = None;
            for r in rows
                .iter()
                .filter(|r| r.tick + 31 >= tick && r.tick <= tick + 5)
            {
                let own = prev.filter(|p| r.tick > p.tick).map(|p| {
                    let dt = (r.tick - p.tick) as f64 / f64::from(HZ);
                    let dx = r.feet[0] - p.feet[0] - (r.pushed[0] - p.pushed[0]);
                    let dz = r.feet[2] - p.feet[2] - (r.pushed[2] - p.pushed[2]);
                    let feet = (r.feet[0] - p.feet[0]).hypot(r.feet[2] - p.feet[2]) / dt;
                    let push = [
                        r.pushed[0] - p.pushed[0],
                        r.pushed[1] - p.pushed[1],
                        r.pushed[2] - p.pushed[2],
                    ];
                    (feet, dx.hypot(dz) / dt, push)
                });
                let near = self.nearest[i]
                    .iter()
                    .find(|n| n.0 == r.frame)
                    .map(|n| (n.1, n.2));
                let synth = self.synth[i].contains(&r.frame);
                println!(
                    "  tick {} (frame {}): mode {} {} crouched {} grounded {} speed {:.4}; intent axis {:?} crouch {} sprint {} jump {}; feet {:?}; feet speed, own speed (m/s), pushed difference {:?}; pushed_out {:?}; discontinuity {:?}; input real {:?}, late {}, synthesised {}{}; nearest pawn (gap m, client) {:?}",
                    r.tick,
                    r.frame,
                    r.mode,
                    r.movement,
                    r.crouched,
                    r.grounded,
                    r.speed,
                    r.intent.0,
                    r.intent.1,
                    r.intent.2,
                    r.intent.3,
                    r.feet,
                    own,
                    r.pushed_out,
                    r.discontinuity,
                    r.real_input,
                    r.late,
                    r.synthesized,
                    if synth { " (a synthesised frame this tick)" } else { "" },
                    near,
                );
                prev = Some(r);
            }
        }
    }

    fn observe(&mut self, server: &World, pawns: &[Entity], frame: u64) {
        if !self.on {
            return;
        }
        let pos = |e: Entity| {
            server
                .get::<WorldTransform>(e)
                .map(|a| [a.position.0.x, a.position.0.y, a.position.0.z])
        };
        let (diameter, skin) = pawn_sizes();
        let flat = |a: [f64; 3], b: [f64; 3]| (a[0] - b[0]).hypot(a[2] - b[2]) - diameter;
        let cur: Vec<_> = pawns.iter().map(|&e| pos(e)).collect();
        let motion: Vec<_> = pawns
            .iter()
            .map(|&e| server.get::<euc_netcode::ServerMotion>(e).copied())
            .collect();
        for i in 0..pawns.len() {
            let Some(p) = cur[i] else { continue };
            let mut near = (f64::INFINITY, 0usize);
            for (j, q) in cur.iter().enumerate() {
                if let Some(q) = q
                    && j != i
                {
                    let g = flat(p, *q);
                    if g < near.0 {
                        near = (g, j);
                    }
                }
            }
            self.nearest[i].push((frame, near.0, near.1));
            if near.0 < self.least[i].0 {
                self.least[i] = (near.0, near.1, frame);
            }
            let Some(m) = motion[i] else { continue };
            let total = [m.pushed.x, m.pushed.y, m.pushed.z];
            if self.pushed[i].is_some_and(|last| last != total) {
                let j = near.1;
                let recent = |k: usize| {
                    motion[k]
                        .and_then(|m| m.discontinuity_tick)
                        .is_some_and(|d| m.tick.saturating_sub(d) <= 2)
                };
                let how = if frame < 5 {
                    "spawn"
                } else if recent(i) || recent(j) {
                    "discontinuity"
                } else if let (Some(a), Some(b)) = (self.prev[i], self.prev[j])
                    && flat(a, b) < skin
                {
                    "carried"
                } else {
                    "same tick"
                };
                self.events[i].push((frame, j, how, near.0));
            }
            self.pushed[i] = Some(total);
        }
        self.prev = cur;
    }

    fn observe_client(&mut self, i: usize, frame: u64, world: &mut World) {
        if !self.on {
            return;
        }
        let at = |w: &World, e: Entity| w.get::<WorldTransform>(e).map(|t| t.position.0);
        let own: Vec<Entity> = world
            .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
            .iter(world)
            .collect();
        let others: Vec<Entity> = world
            .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
            .iter(world)
            .collect();
        let Some(p) = own.first().and_then(|&e| at(world, e)) else {
            return;
        };
        let gap = others
            .iter()
            .filter_map(|&e| at(world, e))
            .map(|q| (p.x - q.x).hypot(p.z - q.z) - pawn_sizes().0)
            .fold(f64::INFINITY, f64::min);
        self.drawn_nearest[i].push((frame, gap));
    }

    fn synthesized(&mut self, i: usize, frame: u64) {
        if self.on {
            self.synth[i].push(frame);
        }
    }

    fn correction(&mut self, i: usize, frame: u64, moved: f32) {
        if self.on && moved > self.largest[i].0 {
            let mut buttons: Vec<&'static str> = (frame.saturating_sub(30)..=frame)
                .flat_map(|f| soak::script(i, f).iter().copied())
                .collect();
            buttons.sort_unstable();
            buttons.dedup();
            self.largest[i] = (moved, frame, buttons);
        }
    }

    fn print(&self) {
        if !self.on {
            return;
        }
        self.print_reviews();
        for (i, ev) in self.events.iter().enumerate() {
            let (g, j, f) = self.least[i];
            let mut by: BTreeMap<&str, usize> = BTreeMap::new();
            for e in ev {
                *by.entry(e.2).or_default() += 1;
            }
            println!(
                "push trace: client {i}: pushed on {} ticks {by:?}; least gap {g:.4} m to client {j} at frame {f}; first {:?}",
                ev.len(),
                ev.first()
            );
        }
        for (i, (m, f, buttons)) in self.largest.iter().enumerate() {
            let (m, f) = (*m, *f);
            let near: Vec<_> = self.events[i]
                .iter()
                .filter(|e| e.0 + 30 >= f && e.0 <= f + 30)
                .collect();
            let synth: Vec<_> = self.synth[i]
                .iter()
                .filter(|&&s| s + 30 >= f && s <= f)
                .collect();
            let closest = self.nearest[i]
                .iter()
                .filter(|e| e.0 + 30 >= f && e.0 <= f)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let drawn = self.drawn_nearest[i]
                .iter()
                .filter(|e| e.0 + 30 >= f && e.0 <= f)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            println!(
                "correction trace: client {i}: largest {m:.3} m at frame {f}; its pushes within 30 frames {near:?}; its buttons over the 30 frames before {buttons:?}; synthesised input frames in them {synth:?}; its closest pawn in them on the server (frame, gap m, client) {closest:?}, as the client draws it (frame, gap m) {drawn:?}"
            );
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Counters {
    down: u64,
    down_wire: u64,
    down_packets: u64,
    down_lost: u64,
    up_wire: u64,
    rollbacks: u64,
    resimulated: u64,
    corrected: u64,
    resyncs: u64,
    interp_frames: u64,
    interp_starved: u64,
}

fn counters(scene: &Scene, i: usize) -> Counters {
    let mut c = Counters::default();
    if let Some(conn) = scene.conn(i) {
        let endpoint = lock(&scene.server_endpoint);
        if let Some(stats) = endpoint
            .connections()
            .find(|c| c.id() == conn)
            .map(|c| c.stats().clone())
        {
            c.down = stats.bytes_sent;
            c.down_wire = stats.wire_bytes_sent;
            c.down_packets = stats.packets_sent;
            c.down_lost = stats.packets_lost;
        }
    }
    {
        let endpoint = lock(&scene.clients[i]._endpoint);
        if let Some(stats) = endpoint
            .connections()
            .find(|c| c.is_connected())
            .map(|c| c.stats().clone())
        {
            c.up_wire = stats.wire_bytes_sent;
        }
    }
    if let Some(p) = scene.clients[i]
        .netcode
        .inspect(|p, _, _| p.stats().clone())
    {
        c.rollbacks = p.rollbacks;
        c.resimulated = p.ticks_resimulated;
        c.corrected = p.rollbacks + p.too_old + p.ahead;
        c.resyncs = p.resyncs;
    }
    let world = lock(&scene.clients[i].world);
    if let Some(clock) = world.resource::<InterpolationClock>() {
        let s = clock.stats();
        c.interp_frames = s.frames;
        c.interp_starved = s.starved_frames;
    }
    c
}

/// NETC-32's limit for a shot, before the row's extra: the client's round trip and the server's
/// input buffer target, in ticks, rounded up.
fn confirm_limit(rtt_ms: f32, target_ticks: f32) -> u64 {
    (f64::from(rtt_ms) * f64::from(HZ) / 1000.0 + f64::from(target_ticks.max(0.0))).ceil() as u64
}

fn rtt_ms(scene: &Scene, i: usize) -> f32 {
    let endpoint = lock(&scene.clients[i]._endpoint);
    endpoint
        .connections()
        .find(|c| c.is_connected())
        .map_or(0.0, |c| c.stats().srtt_ms)
}

/// The harness keeps every tick's rows for its tests; the soak reads none of them but the
/// newest weapons, so it drops them as it goes.
fn drop_records(scene: &Scene) {
    lock(&scene.server_record).clear();
    lock(&scene.server_projectiles).clear();
    {
        // `server_tick` reads the newest key.
        let mut weapons = lock(&scene.server_weapons);
        if let Some(newest) = weapons.keys().next_back().copied() {
            weapons.retain(|tick, _| *tick == newest);
        }
    }
    for c in &scene.clients {
        lock(&c.record).clear();
        lock(&c.projectiles).clear();
        lock(&c.receipts).clear();
        lock(&c.weapons).clear();
    }
}

fn pawn_positions(world: &mut World) -> Vec<[f64; 3]> {
    world
        .query_filtered::<&WorldTransform, With<NetPawn>>()
        .iter(world)
        .map(|t| [t.position.0.x, t.position.0.y, t.position.0.z])
        .collect()
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The worst distance from a server player to the nearest player the client has, or infinity
/// when the client has a different number of players.
fn end_distance(server: &[[f64; 3]], client: &[[f64; 3]]) -> f64 {
    if server.len() != client.len() {
        return f64::INFINITY;
    }
    server
        .iter()
        .map(|s| {
            client
                .iter()
                .map(|c| distance(*s, *c))
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
}

/// The `p`th percentile of `values`, sorted in place; 0 for none.
fn percentile_f32(values: &mut [f32], p: usize) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_unstable_by(f32::total_cmp);
    values[((values.len() * p).div_ceil(100)).clamp(1, values.len()) - 1]
}

fn percentile(sorted: &[u32], p: usize) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() * p).div_ceil(100)).clamp(1, sorted.len()) - 1]
}

struct Detectors {
    per_player: Vec<Vec<Box<dyn Detector>>>,
    found: Vec<String>,
}

impl Detectors {
    fn new(players: usize) -> Self {
        let settings = BotSettings::default();
        Self {
            per_player: (0..players)
                .map(|_| {
                    vec![
                        Box::new(SoftLockDetector::new(&settings, HZ)) as Box<dyn Detector>,
                        Box::new(StuckDetector::new(&settings, HZ)),
                        Box::new(FallThroughDetector::new(&settings)),
                        Box::new(OutOfBoundsDetector::new(&settings, HZ)),
                    ]
                })
                .collect(),
            found: Vec::new(),
        }
    }

    fn observe(&mut self, player: usize, obs: &DetectorObservation, tick: u64) {
        for d in &mut self.per_player[player] {
            if let Some(finding) = d.observe(obs, tick)
                && self.found.len() < 16
            {
                self.found
                    .push(format!("{}: {}", d.name(), finding.message));
            }
        }
    }
}

/// Runs the soak and judges it. Builds its own server, clients and loopback network and drops
/// them after.
// Wall time is read for the report's two wall fields only; nothing in the scene or the verdict
// reads it.
#[allow(clippy::disallowed_methods, clippy::too_many_lines)]
pub fn run(config: &SoakConfig, budgets: &SoakBudgets) -> SoakReport {
    let wall = std::time::Instant::now();
    soak::set_idle(false);
    soak::take_anticheat();
    let n = config.clients;
    let mut report = SoakReport {
        scene: SCENE,
        config: config.clone(),
        budgets: budgets.clone(),
        not_started: None,
        ticks: 0,
        clients: Vec::new(),
        seconds: Vec::new(),
        anticheat: AntiCheatRow::default(),
        detectors: Vec::new(),
        end_state: EndState::default(),
        encounters: Encounters::default(),
        confirm_ticks: ConfirmTicks::default(),
        unfired_shots: UnfiredShots::default(),
        verdict_breakdown: VerdictBreakdown::default(),
        shot_paths: ShotPaths::default(),
        correction_distances: CorrectionDistances::default(),
        netc42: crate::netc42::Netc42Row::default(),
        bytes: BytesBreakdown::default(),
        failures: Vec::new(),
        passed: false,
        server_tick_time: TickTime {
            note: "the server App's frame only; wall time on this host's cores",
            ..TickTime::default()
        },
        wall_s: 0.0,
    };
    let mut scene = Scene::with_conditioners(n, |i| conditioner(config, i), false, soak::setup());
    let anticheat = soak::take_anticheat();
    // Each client's prediction from its first tick (NETC-28): through the connect too.
    let mut watches: Vec<soak::records::PredictionWatch> = (0..n)
        .map(|_| soak::records::PredictionWatch::default())
        .collect();
    let observe =
        |scene: &Scene, watches: &mut [soak::records::PredictionWatch], frame: Option<u64>| {
            for (i, w) in watches.iter_mut().enumerate() {
                if let Some(sample) = scene.clients[i]
                    .netcode
                    .inspect(|p, _, _| soak::records::PredictionSample::of(p))
                {
                    let excused = config.spike.zip(frame).is_some_and(|(s, f)| {
                        s.client == i && s.excuses(f, sample.tick_hz, sample.ring_ticks as u64)
                    });
                    w.observe(&sample, excused);
                }
            }
        };
    if let Err(why) = scene.try_connect_and_own_watched(|scene| observe(scene, &mut watches, None))
    {
        report.not_started = Some(why);
        judge(&mut report);
        report.wall_s = wall.elapsed().as_secs_f64();
        return report;
    }
    if let Some(Fault::DroppedFire { client }) = config.fault
        && let Some(conn) = scene.conn(client)
    {
        drop_fire_press(&mut scene, conn);
    }
    // T0.
    let mut tracks: Vec<Track> = (0..n).map(|_| Track::default()).collect();
    let mut encounters = Encounters::default();
    let mut push_trace = PushTrace::new(n);
    let mut netc42 = crate::netc42::Netc42Trace::new(n);
    for (i, t) in tracks.iter_mut().enumerate() {
        t.t0 = counters(&scene, i);
        t.edge = t.t0;
        t.last = t.t0;
        if let Some(stats) = scene.conn(i).and_then(|conn| {
            lock(&scene.server_world)
                .resource::<euc_netcode::ServerInputs>()
                .and_then(|inputs| inputs.stats.get(&conn).copied())
        }) {
            t.synth0 = (stats.synthesized, stats.late);
        }
        // Its weapon on the server (slot 0), for the server's own shot count (NETC-25).
        let pawn = scene.pawns[i];
        let mut server = lock(&scene.server_world);
        let server: &mut World = &mut server;
        t.server_weapon = server
            .query::<(Entity, &euc_gameplay_net::NetWeaponOf)>()
            .iter(server)
            .find(|(_, of)| of.pawn == pawn && of.slot == 0)
            .map(|(e, _)| e);
    }
    // NETC-32: a spike's client, and the measured ticks its excused window covers. A confirm
    // whose wait overlaps it is reported, not judged against the limit.
    let spike_window = config.spike.and_then(|s| {
        let sample = scene
            .clients
            .get(s.client)?
            .netcode
            .inspect(|p, _, _| soak::records::PredictionSample::of(p))?;
        Some((
            s.client,
            s.at,
            s.at + s.excused_ticks(sample.tick_hz, sample.ring_ticks as u64),
        ))
    });
    // Each shot's path (NETC-25): the server's arrivals and shots, each client's sends.
    let mut shot_rec = ServerShotRecorder::new(n);
    shot_rec.begin(&mut lock(&scene.server_world));
    for (i, t) in tracks.iter_mut().enumerate() {
        t.sends.begin(&scene.clients[i].netcode, link_up(&scene, i));
        t.up_lost0 = up_lost(&scene, i);
    }
    let (mut bd_lead, mut bd_margin, mut bd_judge): (Vec<f32>, Vec<f32>, Vec<u32>) =
        Default::default();
    let mut bd_synthesized = 0usize;
    let mut rows: Vec<ClientRow> = (0..n)
        .map(|client| ClientRow {
            client,
            ..ClientRow::default()
        })
        .collect();
    let mut detectors = Detectors::new(n);
    let mut tick_us: Vec<u32> = Vec::new();
    let mut tick_next = 0usize;
    let mut second = SecondRow::default();
    let mut confirmed_hits = 0u64;
    let mut confirm_took: Vec<u32> = Vec::new();
    let mut confirm_legs: Vec<u32> = Vec::new();
    let leg_bound = confirm_leg_bound(config.latency_ms, config.jitter_ms);
    let mut confirm_limits: Vec<u64> = Vec::new();
    let mut corrected_m: Vec<f32> = Vec::new();
    let ticks = config.seconds * u64::from(HZ);
    for frame in 0..ticks {
        if let Some(s) = config.spike {
            if frame == s.at {
                let mut stalled = LinkModel {
                    latency_ms: s.latency_ms,
                    ..LinkModel::default()
                };
                stalled.jitter = JitterModel::None;
                lock(&scene.clients[s.client]._endpoint).set_conditioner(
                    &NetConditioner::symmetric(stalled, link_seed(config.seed, s.client)),
                );
            } else if frame == s.at + s.ticks {
                lock(&scene.clients[s.client]._endpoint)
                    .set_conditioner(&conditioner(config, s.client));
            }
        }
        // One tick of the whole scene: the server's frame, timed, then each client's.
        let started = std::time::Instant::now();
        let server_dt = config
            .stall
            .map_or(Some(harness::DT), |s| s.server_dt(frame));
        if let Some(dt) = server_dt {
            scene.server.step_frames(1, dt);
        }
        let us = u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX);
        if tick_us.len() < 36_000 {
            tick_us.push(us);
        } else {
            tick_us[tick_next] = us;
        }
        tick_next = (tick_next + 1) % 36_000;
        for (i, client) in scene.clients.iter_mut().enumerate() {
            // A scripted drop: the frame that predicts and sends that script tick.
            let start = *client.start.lock().unwrap_or_else(|e| e.into_inner());
            let next = client.netcode.newest_tick().map(|t| t + 1);
            let drop = start.zip(next).is_some_and(|(t0, next)| {
                config
                    .drops
                    .iter()
                    .any(|d| d.client == i && t0 + d.script_tick == next)
            });
            // NETC-51: a scripted downstream drop: what reaches this client this frame.
            let down = config
                .down_drops
                .iter()
                .any(|d| d.client == i && d.frame == frame);
            if drop || down {
                let mut lossy = conditioner(config, i);
                if drop {
                    lossy.upstream.loss = LossModel::Random { p: 1.0 };
                }
                if down {
                    lossy.downstream.loss = LossModel::Random { p: 1.0 };
                }
                lock(&client._endpoint).set_conditioner(&lossy);
            }
            let dt = config
                .stall
                .filter(|s| s.client == i)
                .map_or(Some(harness::DT), |s| s.client_dt(frame));
            if let Some(dt) = dt {
                client.app.step_frames(1, dt);
            }
            if drop || down {
                lock(&client._endpoint).set_conditioner(&conditioner(config, i));
            }
        }
        scene.frames_run += 1;
        let server_tick = harness::server_tick(&scene);

        // Anti-cheat's events and the server's verdicts.
        if let Some((handle, _)) = &anticheat {
            for event in handle.take_events() {
                let SubjectId::Connection(_) = event.subject else {
                    continue;
                };
                match event.severity {
                    Severity::Info => report.anticheat.info += 1,
                    Severity::Review => report.anticheat.review += 1,
                    _ => report.anticheat.restrict += 1,
                }
                if event.severity >= Severity::Review
                    && event.kind == euc_anticheat::ViolationKind::Movement
                {
                    netc42.movement_finding();
                }
                if event.severity >= Severity::Review
                    && event.kind == euc_anticheat::ViolationKind::Movement
                    && let SubjectId::Connection(c) = event.subject
                    && let Some(i) = (0..n).find(|&i| scene.conn(i).is_some_and(|x| x.0 == c))
                {
                    push_trace.review(
                        i,
                        event.at_tick,
                        format!("{:?} {:?} {:?}", event.kind, event.subject, event.detail),
                    );
                }
                if event.severity >= Severity::Review && report.anticheat.first.len() < 8 {
                    report.anticheat.first.push(format!(
                        "tick {} {:?} {:?} {:?}",
                        event.at_tick, event.kind, event.subject, event.detail
                    ));
                }
            }
        }
        let conns: Vec<_> = (0..n).map(|i| scene.conn(i)).collect();
        // The trace takes the world's lock only when it is on (R119).
        if push_trace.on {
            let server = lock(&scene.server_world);
            push_trace.observe(&server, &scene.pawns, frame);
            push_trace.observe_rows(&server, &scene.pawns, &conns, frame);
        }
        shot_rec.tick(&mut lock(&scene.server_world), &conns, &scene.pawns, None);
        for (i, t) in tracks.iter_mut().enumerate() {
            t.sends
                .tick(&scene.clients[i].netcode, link_up(&scene, i), None);
        }
        let (verdicts, outcomes, timing_now): (Vec<HitResolved>, Vec<FireOutcome>, BTreeMap<_, _>) = {
            let w = lock(&scene.server_world);
            (
                w.read_events::<HitResolved>(),
                w.read_events::<FireOutcome>(),
                w.resource::<euc_netcode::ServerInputs>()
                    .map(|inputs| inputs.timing.clone())
                    .unwrap_or_default(),
            )
        };
        for o in outcomes {
            if let Some(i) = conns.iter().position(|c| *c == Some(o.shooter)) {
                tracks[i].judged_fire.insert(o.first_seq, (frame, o.tick));
            }
        }
        for v in verdicts {
            let Some(i) = conns.iter().position(|c| *c == Some(v.shooter)) else {
                continue;
            };
            let t = &mut tracks[i];
            if !t.seen_verdicts.insert(v.shot_seq) {
                continue;
            }
            if matches!(v.verdict, euc_netcode::HitVerdict::Confirmed { .. }) {
                confirmed_hits += 1;
            }
            if let Some(&at) = t.given_up.get(&v.shot_seq) {
                t.shot_log[at].outcome = ShotOutcome::VerdictLate;
            }
            if let Some((_, shot_tick, lead_ms)) = t.fired.remove(&v.shot_seq) {
                t.shot_log.push(ClientShot {
                    seq: v.shot_seq,
                    tick: shot_tick,
                    outcome: ShotOutcome::Heard,
                });
                rows[i].verdicts += 1;
                bd_lead.push(lead_ms * HZ as f32 / 1000.0);
                bd_judge
                    .push(u32::try_from(server_tick.saturating_sub(shot_tick)).unwrap_or(u32::MAX));
                // This tick's timing is read before the tracks take it in.
                let now = timing_now.get(&v.shooter).filter(|x| x.tick == shot_tick);
                match now.or_else(|| t.timing.iter().find(|x| x.tick == shot_tick)) {
                    Some(x) if x.real => bd_margin.extend(x.margin_ticks),
                    Some(_) => bd_synthesized += 1,
                    None => {}
                }
            }
        }

        // Each client.
        {
            let server = lock(&scene.server_world);
            // NETC-42's class: the server's pawns and push totals on this frame.
            let server_at: Vec<Option<[f64; 3]>> = scene
                .pawns
                .iter()
                .map(|&e| {
                    server
                        .get::<WorldTransform>(e)
                        .map(|a| [a.position.0.x, a.position.0.y, a.position.0.z])
                })
                .collect();
            for (i, &e) in scene.pawns.iter().enumerate() {
                if let Some(m) = server.get::<euc_netcode::ServerMotion>(e) {
                    netc42.pushed(i, frame, [m.pushed.x, m.pushed.y, m.pushed.z]);
                }
            }
            for i in 0..n {
                let t = &mut tracks[i];
                let row = &mut rows[i];
                let own = scene.own_pawn(i);
                let synced = scene.clients[i]
                    .netcode
                    .clock_sync()
                    .is_some_and(|s| s.is_synced());
                if conns[i].is_none() || !synced || own.is_none() {
                    row.unstable_ticks += 1;
                }
                if push_trace.on {
                    push_trace.observe_client(i, frame, &mut lock(&scene.clients[i].world));
                }
                if let Some(client_gap) = netc42_client_gap(&scene, i) {
                    netc42.gaps(i, frame, client_gap, server_gap(&server_at, i));
                }
                let now = counters_light(&scene, i);
                if now.corrected > t.last.corrected {
                    row.corrections += 1;
                    second.corrections += 1;
                    let (moved, drawn) = scene.clients[i]
                        .netcode
                        .inspect(|p, _, _| {
                            let r = p.last_report();
                            (r.max_position_error_m, r.max_drawn_snap_m)
                        })
                        .unwrap_or((0.0, 0.0));
                    row.max_correction_m = row.max_correction_m.max(moved);
                    push_trace.correction(i, frame, moved);
                    netc42.correction(i, frame, moved);
                    corrected_m.push(moved);
                    row.max_drawn_snap_m = row.max_drawn_snap_m.max(drawn);
                    if f64::from(drawn) > budgets.snap_m {
                        row.visible_snaps += 1;
                        second.visible_snaps += 1;
                    }
                }
                t.last.corrected = now.corrected;
                // Shots: the newest tick's weapon, as the client's prediction left it.
                // The ticks its prediction ran this frame, re-simulated ones included, with the
                // shot counter each left.
                let counters: Vec<(u64, u32)> = lock(&scene.clients[i].weapons)
                    .iter()
                    .filter_map(|(tick, (weapons, _))| weapons.first().map(|w| (*tick, w.shot_seq)))
                    .collect();
                let newest_seq = counters.last().map(|&(_, seq)| seq);
                if let Some(stats) = conns[i].and_then(|conn| {
                    server
                        .resource::<euc_netcode::ServerInputs>()
                        .and_then(|inputs| inputs.stats.get(&conn))
                }) && stats.synthesized > t.synthesized_seen
                {
                    t.synthesized_seen = stats.synthesized;
                    t.synthesized_at.push_back(server_tick);
                    push_trace.synthesized(i, frame);
                    netc42.synthesised(i, frame);
                    if t.synthesized_at.len() > 64 {
                        t.synthesized_at.pop_front();
                    }
                }
                if let Some(x) = conns[i].and_then(|conn| {
                    server
                        .resource::<euc_netcode::ServerInputs>()
                        .and_then(|inputs| inputs.timing.get(&conn).copied())
                }) {
                    if let Some(m) = x.margin_ticks {
                        t.margins.push(m);
                    }
                    row.buffer_target_ticks = x.target_ticks;
                    row.buffer_jitter_ticks = x.jitter_ticks;
                    row.buffer_late_bump_ticks = x.late_bump_ticks;
                    t.timing.push_back(x);
                    if t.timing.len() > 256 {
                        t.timing.pop_front();
                    }
                }
                if let Some(stats) = conns[i].and_then(|conn| {
                    server
                        .resource::<euc_netcode::ServerInputs>()
                        .and_then(|inputs| inputs.stats.get(&conn))
                }) {
                    row.server_inputs_recovered = stats.recovered;
                }
                let lead_ms = scene.clients[i]
                    .netcode
                    .clock_sync()
                    .map_or(0.0, |c| c.lead_ms());
                if let Some(seq) = newest_seq {
                    if let Some(prev) = t.shot_seq
                        && seq > prev
                        && seq - prev < 64
                    {
                        // The counter reads the shots fired so far: shot `s` raised it to
                        // `s + 1`.
                        for s in prev..seq {
                            // The tick it was fired on: the first this frame whose counter
                            // passed it.
                            let shot_tick = counters
                                .iter()
                                .find(|&&(_, after)| after > s)
                                .map_or(0, |&(tick, _)| tick);
                            if !t.seen_verdicts.contains(&s) {
                                t.fired.insert(s, (frame, shot_tick, lead_ms));
                                row.shots += 1;
                                second.shots += 1;
                            }
                            if t.awaiting.len() < 1024 {
                                let limit =
                                    confirm_limit(rtt_ms(&scene, i), row.buffer_target_ticks)
                                        + budgets.verdict_extra_ticks;
                                t.awaiting.insert(s, (frame, shot_tick, limit));
                            }
                        }
                    }
                    if t.shot_seq.is_none_or(|prev| seq > prev) {
                        t.shot_seq = Some(seq);
                    }
                }
                // NETC-32: the hit confirms that reached the client. A confirm names its fire
                // event's first shot (low 8 bits): it settles every shot of that event.
                // Drained from the client's inbox, as a hit marker would (review M8): an
                // event would be gone by the end of a frame that ran two ticks.
                // NETC-51: the downstream datagrams the conditioner dropped this frame.
                if let Some(lost) = down_lost(&scene, i) {
                    let new = lost.saturating_sub(t.down_lost.unwrap_or(lost));
                    t.down_lost = Some(lost);
                    if new > 0 && t.down_drops.back() != Some(&frame) {
                        t.down_drops.push_back(frame);
                    }
                    while t
                        .down_drops
                        .front()
                        .is_some_and(|f| frame.saturating_sub(*f) > DOWN_DROP_FRAMES)
                    {
                        t.down_drops.pop_front();
                    }
                }
                let confirmed: Vec<HitConfirmed> = lock(&scene.clients[i].world)
                    .resource_mut::<euc_netcode::HitConfirmInbox>()
                    .map(|inbox| inbox.drain().collect())
                    .unwrap_or_default();
                for c in confirmed {
                    let Some((event, shot_tick)) = t
                        .awaiting
                        .iter()
                        .find(|(s, _)| **s as u8 == c.shot)
                        .map(|(s, &(_, tick, _))| (*s, tick))
                    else {
                        continue;
                    };
                    // NETC-51: the judging, the run of snapshots lost from it, and how late the
                    // server fired.
                    let judged = t.judged_fire.get(&event).copied();
                    let judged_at = judged.map(|(f, _)| f);
                    let run = judged_at.map_or(0, |j| lost_run(&t.down_drops, j, frame));
                    // The server ticks this client ran on a synthesised frame: a late fire counts
                    // as loss only when its input frame was lost (review S1).
                    let synthesized: Vec<u64> = t.synthesized_at.iter().copied().collect();
                    t.awaiting.retain(|seq, &mut (fired, tick, limit)| {
                        if tick != shot_tick {
                            return true;
                        }
                        let took = frame.saturating_sub(fired);
                        row.confirms += 1;
                        if spike_window
                            .is_some_and(|(c, from, to)| c == i && fired < to && frame >= from)
                        {
                            row.confirms_excused += 1;
                            return false;
                        }
                        row.confirm_max_ticks = row.confirm_max_ticks.max(took);
                        row.confirms_in_limit += u64::from(took <= limit);
                        let late_fire = judged.map_or(0, |(_, at)| {
                            if synthesized.iter().any(|s| (tick..at).contains(s)) {
                                at - tick
                            } else {
                                0
                            }
                        });
                        row.confirms_fired_late += u64::from(late_fire > 0);
                        let mut late = false;
                        if let Some(j) = judged_at {
                            let leg = frame.saturating_sub(j);
                            confirm_legs.push(u32::try_from(leg).unwrap_or(u32::MAX));
                            if run == 0 {
                                row.confirm_leg_lossless_max =
                                    row.confirm_leg_lossless_max.max(leg);
                            } else {
                                row.confirms_after_drops += 1;
                            }
                            let residual = leg - run;
                            row.confirm_residual_max = row.confirm_residual_max.max(residual);
                            if residual > leg_bound {
                                row.confirms_residual_over += 1;
                                late = true;
                            }
                        } else {
                            row.confirms_unjudged += 1;
                        }
                        match confirm_lateness(took, limit, run, late_fire) {
                            ConfirmLateness::InBound => {}
                            ConfirmLateness::Explained => row.confirms_over_hard_explained += 1,
                            ConfirmLateness::Unexplained => {
                                row.confirms_over_hard += 1;
                                late = true;
                            }
                        }
                        let record = LateConfirm {
                            sequence: *seq,
                            fired,
                            judged: judged_at,
                            arrived: frame,
                            limit,
                            lost_run: run,
                            late_fire,
                        };
                        if late && row.late_confirms.len() < 16 {
                            row.late_confirms.push(record.clone());
                        }
                        let lossy = run > 0 || late_fire > 0;
                        if row.confirm_log.len() < CONFIRM_LOG.0
                            || (lossy && row.confirm_log.len() < CONFIRM_LOG.1)
                        {
                            row.confirm_log.push(record);
                        }
                        confirm_took.push(u32::try_from(took).unwrap_or(u32::MAX));
                        confirm_limits.push(limit);
                        false
                    });
                }
                let judged_fire = &t.judged_fire;
                t.awaiting.retain(|seq, &mut (fired, ..)| {
                    if frame.saturating_sub(fired) < VERDICT_GIVE_UP {
                        return true;
                    }
                    // Judged by the server, never confirmed: a failure. One the server never
                    // fired is counted with the unfired shots.
                    // `judged_fire` holds the hitscan fire events the server judged (their
                    // `FireOutcome`); the soak's arsenal is hitscan only. Projectile and melee
                    // events are confirmed too since NETC-49, judged when they land or end: an
                    // arsenal with them needs VERDICT_GIVE_UP to allow for flight time (NETC-32
                    // review M5).
                    if judged_fire.contains_key(seq) {
                        row.confirms_missing += 1;
                    }
                    false
                });
                let synthesized_at = &t.synthesized_at;
                let unexplained = &mut t.unexplained;
                let (shot_log, given_up) = (&mut t.shot_log, &mut t.given_up);
                let server_seq = t
                    .server_weapon
                    .and_then(|w| server.get::<euc_gameplay_net::NetWeapon>(w))
                    .map(|w| w.shot_seq);
                t.fired.retain(|&seq, (fired, shot_tick, _)| {
                    let waiting = frame.saturating_sub(*fired) < VERDICT_GIVE_UP;
                    if !waiting {
                        given_up.insert(seq, shot_log.len());
                        shot_log.push(ClientShot {
                            seq,
                            tick: *shot_tick,
                            outcome: ShotOutcome::NoVerdict,
                        });
                        row.shots_unfired += 1;
                        let server_fired = server_seq.is_some_and(|n| n > seq);
                        row.shots_unfired_fired += u64::from(server_fired);
                        if row.unfired_at.len() < 64 {
                            row.unfired_at.push(UnfiredShot {
                                sequence: seq,
                                frame: *fired,
                                tick: *shot_tick,
                                nearest_synthesized: synthesized_at
                                    .iter()
                                    .map(|at| at.abs_diff(*shot_tick))
                                    .min(),
                                server_fired,
                            });
                        }
                        if !synthesized_at
                            .iter()
                            .any(|at| at.abs_diff(*shot_tick) <= UNFIRED_EXPLAINED_TICKS)
                        {
                            row.shots_unfired_unexplained += 1;
                            unexplained.push([*fired, *shot_tick]);
                        }
                    }
                    waiting
                });
                if t.seen_verdicts.len() > 4096 {
                    let keep = t.shot_seq.unwrap_or(0).saturating_sub(1024);
                    t.seen_verdicts.retain(|s| *s >= keep);
                }
                // The server's pawn: travel, turning, pushes and the detectors.
                let pawn = scene.pawns[i];
                let Some(at) = server.get::<WorldTransform>(pawn).copied() else {
                    continue;
                };
                let p = [at.position.0.x, at.position.0.y, at.position.0.z];
                let start = *t.start.get_or_insert(p);
                t.travel_m = t.travel_m.max(distance(start, p));
                if let Some(net) = server.get::<NetPawn>(pawn) {
                    let yaw0 = *t.start_yaw.get_or_insert(net.yaw);
                    let mut d = (net.yaw - yaw0).abs();
                    if d > std::f32::consts::PI {
                        d = std::f32::consts::TAU - d;
                    }
                    t.turn_rad = t.turn_rad.max(d);
                }
                if let Some(motion) = server.get::<euc_netcode::ServerMotion>(pawn) {
                    let pushed = [motion.pushed.x, motion.pushed.y, motion.pushed.z];
                    if t.pushed.is_some_and(|last| last != pushed) {
                        t.pushed_ever = true;
                        t.pushed_ticks += 1;
                        if t.last_pushed_frame.is_none_or(|f| frame > f + 60) {
                            t.episodes += 1;
                        }
                        t.last_pushed_frame = Some(frame);
                    }
                    t.pushed = Some(pushed);
                }
                // R149: contact with the nearest pawn, overlaps at a tick's start, and the move
                // report's pushes (R140).
                {
                    let (diameter, skin) = pawn_sizes();
                    let gap = scene
                        .pawns
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j != i)
                        .filter_map(|(_, &e)| server.get::<WorldTransform>(e))
                        .map(|o| (p[0] - o.position.0.x).hypot(p[2] - o.position.0.z) - diameter)
                        .fold(f64::INFINITY, f64::min);
                    if t.gap.is_some_and(|g| g < 0.0) {
                        t.start_overlaps += 1;
                    }
                    if gap <= skin + 0.01 {
                        t.contact_ticks += 1;
                    }
                    t.gap = Some(gap);
                    if let Some(m) = server.get::<euc_gameplay::CharacterMovement>(pawn) {
                        let e = &mut encounters;
                        let raw = m.raw_pushed_out != euc_math::Vec3::ZERO;
                        let walkable = m.static_pushed_out != euc_math::Vec3::ZERO;
                        let steep = m.steep_pushed_out != euc_math::Vec3::ZERO;
                        e.raw_push_ticks += u64::from(raw);
                        e.static_push_ticks += u64::from(walkable);
                        e.steep_push_ticks += u64::from(steep);
                        // Steep only: the floor re-seats the pawn with a walkable push about
                        // every tick, so counting it would make this the raw count.
                        e.static_and_character_ticks += u64::from(raw && steep);
                        if steep {
                            if raw {
                                e.steep_pressed += 1;
                            } else {
                                e.steep_unpressed += 1;
                                let len = m.steep_pushed_out.length();
                                if len > 1e-3 {
                                    e.unpressed_over_mm_count += 1;
                                    if e.unpressed_over_mm.len() < 64 {
                                        e.unpressed_over_mm.push((frame, i, len));
                                    }
                                }
                            }
                        }
                    }
                }
                let buttons = soak::script(i, frame);
                let on_ground = p[1] < 0.05;
                let in_bounds = (YARD_X.0 - 1.0..=YARD_X.1 + 1.0).contains(&p[0])
                    && (YARD_Z.0 - 1.0..=YARD_Z.1 + 1.0).contains(&p[2]);
                let partner = scene.pawns.get(i ^ 1).copied();
                let reachable = partner
                    .and_then(|e| server.get::<WorldTransform>(e))
                    .map(|o| {
                        let o = [o.position.0.x, o.position.0.y, o.position.0.z];
                        in_bounds && distance(p, o) < 40.0
                    });
                let obs = DetectorObservation {
                    bot: BotObservation {
                        player: i as u8,
                        pose: at.position,
                        velocity: euc_math::Vec3::ZERO,
                        on_ground,
                        nav_cell: None,
                        visible: Vec::new(),
                        objectives: vec![ObjectiveView {
                            id: "soak.meet_partner".into(),
                            done: false,
                            target: None,
                            reachable,
                        }],
                    },
                    input_active: soak::moves(buttons),
                    // Pushing against a partner or a wall is the script, not a stuck pawn.
                    idle_intended: !soak::moves(buttons),
                    falling: !on_ground,
                    ground_height: Some(0.0),
                    kill_z: -10.0,
                    in_bounds,
                    bodies: Vec::new(),
                    tick_ms: 0.0,
                    tick_budget_ms: 1000.0 / f64::from(HZ),
                    tick_hz: HZ,
                };
                detectors.observe(i, &obs, frame);
            }
        }
        drop_records(&scene);

        // A second's edge.
        if (frame + 1) % u64::from(HZ) == 0 {
            second.second = frame / u64::from(HZ);
            let (mut down_sum, mut up_sum) = (0u64, 0u64);
            for i in 0..n {
                let now = counters(&scene, i);
                let t = &mut tracks[i];
                let down = now.down.saturating_sub(t.edge.down);
                let up = now.up_wire.saturating_sub(t.edge.up_wire);
                rows[i].down_peak_bytes_per_s = rows[i].down_peak_bytes_per_s.max(down);
                second.down_max_bytes = second.down_max_bytes.max(down);
                down_sum += down;
                up_sum += up;
                second.rollbacks += now.rollbacks.saturating_sub(t.edge.rollbacks);
                second.resimulated_ticks += now.resimulated.saturating_sub(t.edge.resimulated);
                second.starved_frames += now.interp_starved.saturating_sub(t.edge.interp_starved);
                t.edge = now;
            }
            second.down_mean_bytes = down_sum / n.max(1) as u64;
            second.up_mean_bytes = up_sum / n.max(1) as u64;
            if report.seconds.len() == SECOND_ROWS {
                report.seconds.remove(0);
            }
            report.seconds.push(std::mem::take(&mut second));
        }
        observe(&scene, &mut watches, Some(frame));
    }
    report.ticks = ticks;
    for (i, (row, w)) in rows.iter_mut().zip(&watches).enumerate() {
        row.prediction = w.row().clone();
        // A spike excuses its client's unfired shots predicted from the spike until the first
        // compare inside the history after it, and no others.
        let p = &row.prediction;
        let window = config
            .spike
            .filter(|s| s.client == i)
            .and(p.excused_from_tick.zip(p.recovered_tick));
        for &[fired, tick] in &tracks[i].unexplained {
            if window.is_some_and(|(from, to)| (from..=to).contains(&tick)) {
                row.shots_unfired_unexplained -= 1;
                row.shots_unfired_excused += 1;
                row.shots_unfired_excused_at.push([fired, tick]);
            }
        }
    }

    // Each shot's path (NETC-25, reported).
    for i in 0..n {
        let t = &tracks[i];
        let lost = up_lost(&scene, i)
            .zip(t.up_lost0)
            .map(|(now, t0)| now.saturating_sub(t0));
        let mut paths = shot_path::grade(
            i,
            &t.shot_log,
            &shot_rec.log(i),
            &t.sends.log(lost),
            VERDICT_GIVE_UP,
            None,
        );
        report.shot_paths.merge(&paths);
        // The listed paths go once, in the report's total, with their client.
        paths.listed.clear();
        rows[i].shot_paths = paths;
    }

    // The totals, before anyone stands still.
    let seconds = config.seconds.max(1) as f64;
    for i in 0..n {
        let now = counters(&scene, i);
        let t = &tracks[i];
        let row = &mut rows[i];
        row.rtt_ms = rtt_ms(&scene, i);
        row.confirms_overflowed = scene
            .conn(i)
            .and_then(|c| scene.server_netcode.buffer(c))
            .map_or(0, |b| b.confirms_overflowed);
        row.resyncs = now.resyncs.saturating_sub(t.t0.resyncs);
        let packets = now.down_packets.saturating_sub(t.t0.down_packets);
        let lost = now.down_lost.saturating_sub(t.t0.down_lost);
        row.down_packets = packets;
        row.down_loss_pct = if packets == 0 {
            0.0
        } else {
            lost as f64 * 100.0 / packets as f64
        };
        row.down_avg_bytes_per_s = now.down.saturating_sub(t.t0.down) as f64 / seconds;
        row.down_wire_avg_bytes_per_s =
            now.down_wire.saturating_sub(t.t0.down_wire) as f64 / seconds;
        row.up_avg_bytes_per_s = now.up_wire.saturating_sub(t.t0.up_wire) as f64 / seconds;
        row.rollbacks = now.rollbacks.saturating_sub(t.t0.rollbacks);
        row.resimulated_ticks = now.resimulated.saturating_sub(t.t0.resimulated);
        row.interp_frames = now.interp_frames.saturating_sub(t.t0.interp_frames);
        row.interp_starved_frames = now.interp_starved.saturating_sub(t.t0.interp_starved);
        if let Some(stats) = scene.conn(i).and_then(|conn| {
            lock(&scene.server_world)
                .resource::<euc_netcode::ServerInputs>()
                .and_then(|inputs| inputs.stats.get(&conn).copied())
        }) {
            row.server_inputs_synthesized = stats.synthesized.saturating_sub(t.synth0.0);
            row.server_inputs_late = stats.late.saturating_sub(t.synth0.1);
        }
        if let Some(stats) = scene
            .conn(i)
            .and_then(|conn| lock(&scene.replication).client_stats(conn))
        {
            row.relevant_entities = stats.relevant_entities;
            row.snapshot_bytes_per_s = stats.bytes_per_s;
            if stats.bytes_per_s >= report.bytes.snapshot_bytes_per_s {
                let named = |v: &[euc_replication::ByteCount]| {
                    v.iter()
                        .map(|c| (c.name.clone(), c.bytes))
                        .collect::<Vec<_>>()
                };
                report.bytes = BytesBreakdown {
                    client: i,
                    relevant_entities: stats.relevant_entities,
                    snapshot_bytes_per_s: stats.bytes_per_s,
                    bytes_per_relevant_entity_per_s: f64::from(stats.bytes_per_s)
                        / f64::from(stats.relevant_entities.max(1)),
                    by_class: named(&stats.bytes_by_class),
                    by_component: named(&stats.bytes_by_component),
                };
            }
        }
        // A shot fired in the last moments has no verdict yet: it is not a shot of this run.
        row.shots = row.shots.saturating_sub(t.fired.len() as u64);
    }

    // Everyone stands still; then every client's players are where the server's are.
    soak::set_idle(true);
    // The server's view of each client at each settle tick, the newest few (VER-13).
    let mut views: BTreeMap<euc_transport::ConnectionId, VecDeque<(u64, ReplicatedState)>> =
        BTreeMap::new();
    for frame in 0..SETTLE_TICKS {
        if frame == SETTLE_TICKS / 2
            && let Some(Fault::MovedCopy { client }) = config.fault
            && let Some(c) = scene.clients.get(client)
        {
            let mut w = lock(&c.world);
            let copy = w
                .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
                .iter(&w)
                .next();
            if let Some(copy) = copy {
                if let Some(mut pawn) = w.get::<NetPawn>(copy).copied() {
                    pawn.x += 1.0;
                    let _ = w.insert(copy, pawn);
                }
                if let Some(mut at) = w.get::<WorldTransform>(copy).copied() {
                    at.position.0.x += 1.0;
                    let _ = w.insert(copy, at);
                }
            }
        }
        scene.frame();
        drop_records(&scene);
        record_views(&scene, &mut views);
    }
    if let Some(Fault::CorruptedWeapon { client }) = config.fault
        && let Some(c) = scene.clients.get(client)
    {
        let mut w = lock(&c.world);
        let weapon = w
            .query_filtered::<Entity, With<euc_gameplay_net::NetWeapon>>()
            .iter(&w)
            .next();
        if let Some(weapon) = weapon
            && let Some(mut value) = w.get::<euc_gameplay_net::NetWeapon>(weapon).copied()
        {
            value.ammo_in_mag = value.ammo_in_mag.wrapping_add(7);
            let _ = w.insert(weapon, value);
        }
    }
    let server = pawn_positions(&mut lock(&scene.server_world));
    // Every replicated component of every held entity, against the server's view (VER-13), at
    // the tick the client holds it for: a remote proxy's state tick, whose value it settled on;
    // a predicted entity's server tick, as the client's prediction history has it then (written
    // into the client's world: the run ends here).
    let server_tick = harness::server_tick(&scene);
    let server_entities: BTreeMap<euc_replication::NetEntity, Entity> = {
        let core = lock(&scene.replication);
        let mut world = lock(&scene.server_world);
        let entities: Vec<Entity> = world
            .query_filtered::<Entity, With<euc_replication::NetReplicate>>()
            .iter(&world)
            .collect();
        entities
            .into_iter()
            .filter_map(|e| core.net_entity(e).map(|n| (n, e)))
            .collect()
    };
    for (i, c) in scene.clients.iter().enumerate() {
        let Some(conn) = scene.conn(i) else {
            continue;
        };
        let Some(ring) = views.get(&conn) else {
            continue;
        };
        {
            let client = lock(&c.replication);
            let server = lock(&scene.server_world);
            c.netcode.inspect(|p, w, _| {
                at_server_tick(p, &client, w, &server, &server_entities, server_tick);
            });
        }
        let first = {
            let client = lock(&c.replication);
            let world = lock(&c.world);
            first_component_difference(&client, &world, ring, server_tick)
        };
        if let Some((net, id)) = first {
            let core = lock(&scene.replication);
            report
                .end_state
                .components_mismatched
                .push(ComponentMismatch {
                    client: i,
                    net_entity: net.to_bits(),
                    component: id.map(|id| {
                        core.registry().component(id).map_or_else(
                            || format!("component {}", id.index()),
                            |c| c.name.to_string(),
                        )
                    }),
                });
        }
    }
    for (i, c) in scene.clients.iter().enumerate() {
        let d = end_distance(&server, &pawn_positions(&mut lock(&c.world)));
        if d.is_finite() {
            report.end_state.max_distance_m = report.end_state.max_distance_m.max(d);
        }
        if d > END_STATE_M {
            report.end_state.mismatched.push((i, d));
        }
    }
    report.end_state.pushed_players = tracks.iter().filter(|t| t.pushed_ever).count() as u64;
    report.end_state.met_players = tracks
        .iter()
        .filter(|t| t.pushed_ever || t.contact_ticks > 0)
        .count() as u64;
    let mut ticks_pushed: Vec<u64> = tracks.iter().map(|t| t.pushed_ticks).collect();
    ticks_pushed.sort_unstable();
    if let (Some(&least), Some(&most)) = (ticks_pushed.first(), ticks_pushed.last()) {
        report.end_state.pushed_ticks = [least, ticks_pushed[ticks_pushed.len() / 2], most];
    }
    let spread = |f: &dyn Fn(&Track) -> u64| {
        let mut v: Vec<u64> = tracks.iter().map(f).collect();
        v.sort_unstable();
        match (v.first(), v.last()) {
            (Some(&a), Some(&b)) => ([a, v[v.len() / 2], b], v.iter().sum()),
            _ => ([0; 3], 0),
        }
    };
    (encounters.episodes, encounters.episodes_total) = spread(&|t| t.episodes);
    (encounters.contact_ticks, encounters.contact_ticks_total) = spread(&|t| t.contact_ticks);
    (encounters.start_overlaps, encounters.start_overlaps_total) = spread(&|t| t.start_overlaps);
    report.encounters = encounters;
    push_trace.print();
    report.netc42 = netc42.row.clone();
    for c in &scene.clients {
        if let Some(st) = c.netcode.inspect(|p, _, _| p.proxy_lead_stats()) {
            report.netc42.led_posed += st.posed;
            report.netc42.led_met += st.met;
            report.netc42.led_blocked += st.blocked;
        }
    }
    report.end_state.confirmed_hits = confirmed_hits;
    report.end_state.min_travel_m = tracks
        .iter()
        .map(|t| t.travel_m)
        .fold(f64::INFINITY, f64::min);
    report.end_state.min_turn_rad = tracks
        .iter()
        .map(|t| t.turn_rad)
        .fold(f32::INFINITY, f32::min);
    if let Some((handle, validators)) = &anticheat {
        report.anticheat.validators = validators.len();
        report.anticheat.validator_names = validators.clone();
        report.anticheat.cases = handle
            .with_cases(|book| book.cases().count() as u64)
            .unwrap_or(0);
    }
    report.detectors = detectors.found;
    report.clients = rows;
    {
        let sum = |f: &dyn Fn(&ClientRow) -> u64| report.clients.iter().map(f).sum::<u64>();
        let unfired = sum(&|r| r.shots_unfired);
        let unexplained = sum(&|r| r.shots_unfired_unexplained);
        let excused = sum(&|r| r.shots_unfired_excused);
        report.unfired_shots = UnfiredShots {
            shots: sum(&|r| r.shots),
            unfired,
            explained: unfired - unexplained - excused,
            unexplained,
            excused,
            strict_judged: config.strict_unfired,
            explained_judged: true,
            note: "a press in an input frame that arrives late is lost: the server runs that tick on a synthesised frame (NETC-25)",
        };
    }
    for (row, t) in rows_margins(&mut report.clients, &mut tracks) {
        row.buffer_margin_p5_ticks = percentile_f32(t, 5);
    }
    bd_judge.sort_unstable();
    report.verdict_breakdown = VerdictBreakdown {
        samples: bd_judge.len(),
        lead_p50_ticks: percentile_f32(&mut bd_lead, 50),
        lead_p99_ticks: percentile_f32(&mut bd_lead, 99),
        margin_p5_ticks: percentile_f32(&mut bd_margin, 5),
        margin_p50_ticks: percentile_f32(&mut bd_margin, 50),
        synthesized: bd_synthesized,
        judge_p50_ticks: percentile(&bd_judge, 50),
        judge_p99_ticks: percentile(&bd_judge, 99),
    };
    confirm_took.sort_unstable();
    confirm_legs.sort_unstable();
    let total_rows = |f: &dyn Fn(&ClientRow) -> u64| report.clients.iter().map(f).sum::<u64>();
    report.confirm_ticks = ConfirmTicks {
        p50: percentile(&confirm_took, 50),
        p99: percentile(&confirm_took, 99),
        max: confirm_took.last().copied().unwrap_or(0),
        samples: confirm_took.len(),
        in_limit: total_rows(&|r| r.confirms_in_limit),
        over_hard: total_rows(&|r| r.confirms_over_hard),
        over_hard_explained: total_rows(&|r| r.confirms_over_hard_explained),
        leg_p50: percentile(&confirm_legs, 50),
        leg_p99: percentile(&confirm_legs, 99),
        leg_max: confirm_legs.last().copied().unwrap_or(0),
        after_drops: total_rows(&|r| r.confirms_after_drops),
        fired_late: total_rows(&|r| r.confirms_fired_late),
        residual_max: report
            .clients
            .iter()
            .map(|r| r.confirm_residual_max)
            .max()
            .unwrap_or(0),
        residual_bound: leg_bound,
        residual_over: total_rows(&|r| r.confirms_residual_over),
        unjudged: total_rows(&|r| r.confirms_unjudged),
        leg_lossless_max: report
            .clients
            .iter()
            .map(|r| r.confirm_leg_lossless_max)
            .max()
            .unwrap_or(0),
        limit_min: confirm_limits.iter().copied().min().unwrap_or(0),
        limit_max: confirm_limits.iter().copied().max().unwrap_or(0),
        missing: total_rows(&|r| r.confirms_missing),
        overflowed: total_rows(&|r| r.confirms_overflowed),
        excused: total_rows(&|r| r.confirms_excused),
    };
    corrected_m.sort_unstable_by(f32::total_cmp);
    let at = |p: usize| {
        if corrected_m.is_empty() {
            0.0
        } else {
            corrected_m[((corrected_m.len() * p).div_ceil(100)).clamp(1, corrected_m.len()) - 1]
        }
    };
    report.correction_distances = CorrectionDistances {
        p50_m: at(50),
        p99_m: at(99),
        max_m: corrected_m.last().copied().unwrap_or(0.0),
        samples: corrected_m.len(),
    };
    tick_us.sort_unstable();
    report.server_tick_time.p50_us = percentile(&tick_us, 50);
    report.server_tick_time.p95_us = percentile(&tick_us, 95);
    report.server_tick_time.p99_us = percentile(&tick_us, 99);
    report.server_tick_time.samples = tick_us.len();
    judge(&mut report);
    report.wall_s = wall.elapsed().as_secs_f64();
    soak::set_idle(false);
    report
}

/// Each client's row beside its measured margins (NETC-25).
fn rows_margins<'a>(
    rows: &'a mut [ClientRow],
    tracks: &'a mut [Track],
) -> impl Iterator<Item = (&'a mut ClientRow, &'a mut [f32])> {
    rows.iter_mut()
        .zip(tracks.iter_mut().map(|t| &mut t.margins[..]))
}

/// Client `i`'s upstream conditioner counts now.
fn link_up(scene: &Scene, i: usize) -> Option<euc_transport::LinkStats> {
    lock(&scene.clients[i]._endpoint)
        .link_stats()
        .map(|(up, _)| up)
}

/// Client `i`'s downstream datagrams its conditioner dropped so far (NETC-51).
fn down_lost(scene: &Scene, i: usize) -> Option<u64> {
    lock(&scene.clients[i]._endpoint)
        .link_stats()
        .map(|(_, down)| down.lost)
}

/// Client `i`'s upstream datagrams its conditioner dropped so far.
fn up_lost(scene: &Scene, i: usize) -> Option<u64> {
    lock(&scene.clients[i]._endpoint)
        .link_stats()
        .map(|(up, _)| up.lost)
}

/// The per-tick part of [`counters`]: prediction's corrections only.
/// NETC-42's class: client `i`'s gap (surface to surface, flat) from its predicted pawn to the
/// nearest other pawn's collision proxy: its led pose from the last predicted step when the
/// prediction led one, else its pose in the client's world.
fn netc42_client_gap(scene: &Scene, i: usize) -> Option<f64> {
    let diameter = pawn_sizes().0;
    let leads = scene.clients[i]
        .netcode
        .inspect(|p, _, _| p.last_leads().to_vec())
        .unwrap_or_default();
    let mut world = lock(&scene.clients[i].world);
    let at = |w: &World, e: Entity| w.get::<WorldTransform>(e).map(|t| t.position.0);
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(&world)
        .next()?;
    let p = at(&world, own)?;
    let others: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(&world)
        .collect();
    let gap = others
        .iter()
        .filter_map(|&e| {
            leads
                .iter()
                .find(|l| l.0 == e)
                .map(|l| l.2 .0 .0)
                .or_else(|| at(&world, e))
        })
        .map(|q| (p.x - q.x).hypot(p.z - q.z) - diameter)
        .fold(f64::INFINITY, f64::min);
    gap.is_finite().then_some(gap)
}

/// The server's gap from pawn `i` to its nearest other pawn on this frame (NETC-42's class).
fn server_gap(at: &[Option<[f64; 3]>], i: usize) -> f64 {
    let diameter = pawn_sizes().0;
    let Some(p) = at.get(i).copied().flatten() else {
        return f64::INFINITY;
    };
    at.iter()
        .enumerate()
        .filter(|&(j, _)| j != i)
        .filter_map(|(_, q)| *q)
        .map(|q| (p[0] - q[0]).hypot(p[2] - q[2]) - diameter)
        .fold(f64::INFINITY, f64::min)
}

fn counters_light(scene: &Scene, i: usize) -> Counters {
    let mut c = Counters::default();
    if let Some(p) = scene.clients[i]
        .netcode
        .inspect(|p, _, _| p.stats().clone())
    {
        c.corrected = p.rollbacks + p.too_old + p.ahead;
    }
    c
}

/// Fills `report.failures` and `report.passed` from what the run measured, against
/// `report.budgets`. Every message names the seed and the metric.
pub fn judge(report: &mut SoakReport) {
    let seed = report.config.seed;
    let b = report.budgets.clone();
    let mut failures = Vec::new();
    let mut fail = |criterion: &'static str, detail: String| {
        failures.push(Failure {
            criterion,
            detail: format!("{detail} (seed {seed})"),
        });
    };
    if let Some(why) = &report.not_started {
        fail("stability", format!("the run never reached T0: {why}"));
    }
    let rtt = f64::from(report.config.rtt_ms());
    let loss = f64::from(report.config.loss_pct);
    for r in &report.clients {
        let c = r.client;
        // A spike may resync its client once, inside its excused window.
        let excused_resyncs = if report.config.spike.is_some_and(|s| s.client == c) {
            r.prediction.excused_resyncs.min(1)
        } else {
            0
        };
        if r.unstable_ticks > 0 || r.resyncs > excused_resyncs {
            fail(
                "stability",
                format!(
                    "client {c} was not connected, synced and predicting its pawn on {} ticks, with {} resyncs",
                    r.unstable_ticks, r.resyncs
                ),
            );
        }
        if let Some(why) = r.prediction.fault(c) {
            fail("prediction", why);
        }
        // The link each client was given, judged against its own configuration: the round
        // trip it measured (acks wait up to three ticks), and the loss the server counted.
        if f64::from(r.rtt_ms) < rtt - 5.0 || f64::from(r.rtt_ms) > rtt + 50.0 {
            fail(
                "link",
                format!(
                    "client {c} measured a {:.1} ms round trip on a {rtt} ms link",
                    r.rtt_ms
                ),
            );
        }
        // Judged once the link should have dropped at least ten packets.
        let expected_lost = r.down_packets as f64 * loss / 100.0;
        if expected_lost >= 10.0 && (r.down_loss_pct < loss / 4.0 || r.down_loss_pct > loss * 3.0) {
            fail(
                "link",
                format!(
                    "client {c} lost {:.2}% of its packets on a {loss}% link",
                    r.down_loss_pct
                ),
            );
        }
        if r.down_avg_bytes_per_s > b.down_avg_bytes_per_s {
            fail(
                "bandwidth",
                format!(
                    "client {c} averaged {:.0} B/s down, over {:.0}",
                    r.down_avg_bytes_per_s, b.down_avg_bytes_per_s
                ),
            );
        }
        if r.down_peak_bytes_per_s as f64 > b.down_peak_bytes_per_s {
            fail(
                "bandwidth",
                format!(
                    "client {c} was sent {} B in one second, over {:.0}",
                    r.down_peak_bytes_per_s, b.down_peak_bytes_per_s
                ),
            );
        }
        if f64::from(r.max_correction_m) > b.snap_distance_m {
            fail(
                "corrections",
                format!(
                    "client {c} was corrected by {:.2} m, past the {:.2} m snap distance",
                    r.max_correction_m, b.snap_distance_m
                ),
            );
        }
    }
    let total = |f: &dyn Fn(&ClientRow) -> u64| report.clients.iter().map(f).sum::<u64>();
    let (corrections, snaps) = (total(&|r| r.corrections), total(&|r| r.visible_snaps));
    if corrections > 0 && snaps as f64 > corrections as f64 * b.snap_share {
        fail(
            "corrections",
            format!(
                "{snaps} of {corrections} corrections jumped more than {:.0} cm on screen, over {:.1}%",
                b.snap_m * 100.0,
                b.snap_share * 100.0
            ),
        );
    }
    let shots = total(&|r| r.shots);
    if report.not_started.is_none() && !report.clients.is_empty() {
        // NETC-32's direct rows (NETC-25's Resolution): 99% of shots' confirms within the
        // round trip, the buffer target and the row's extra tick; all within one tick more;
        // none the server judged left unconfirmed; none dropped by the server's ring.
        let k = &report.confirm_ticks;
        let u = &report.unfired_shots;
        if shots == 0 {
            fail("hit_verdicts", "nobody fired".into());
        }
        if shots > 0 && k.samples == 0 {
            fail("hit_confirms", "no hit confirm reached a client".into());
        }
        if (k.in_limit as f64) < k.samples as f64 * b.verdict_share {
            fail(
                "hit_confirms",
                format!(
                    "{} of {} confirms arrived within the limit, under {:.0}% (p99 {} ticks, limits {} to {})",
                    k.in_limit,
                    k.samples,
                    b.verdict_share * 100.0,
                    k.p99,
                    k.limit_min,
                    k.limit_max
                ),
            );
        }
        if k.over_hard > 0 {
            fail(
                "hit_confirms",
                format!(
                    "{} confirms took over the hard limit (the limit plus a tick, plus a tick per lost snapshot or late fire) (max {} ticks; {} more explained by loss)",
                    k.over_hard, k.max, k.over_hard_explained
                ),
            );
        }
        if k.residual_over > 0 {
            fail(
                "hit_confirms",
                format!(
                    "{} confirms took more than {} frames from the judging to the arrival, less the snapshots lost (most {})",
                    k.residual_over, k.residual_bound, k.residual_max
                ),
            );
        }
        if k.missing > 0 || k.overflowed > 0 {
            fail(
                "hit_confirms",
                format!(
                    "{} shots the server judged were never confirmed; {} confirms overflowed the server's ring",
                    k.missing, k.overflowed
                ),
            );
        }
        if u.unexplained > 0 {
            let by_client: Vec<String> = report
                .clients
                .iter()
                .enumerate()
                .filter(|(_, r)| r.shots_unfired_unexplained > 0)
                .map(|(i, r)| format!("client {i}: {}", r.shots_unfired_unexplained))
                .collect();
            fail(
                "unfired_shots",
                format!(
                    "{} shots had no verdict with no late input beside them ({})",
                    u.unexplained,
                    by_client.join(", ")
                ),
            );
        } else if u.strict_judged
            && u.unfired > u.excused
            && let Some(why) = report
                .shot_paths
                .late_claim_failure(u.unfired, report.config.loss_pct == 0.0)
        {
            // A spike's excused shots are not judged in the strict form either. The rest meet
            // the late-claim bar (NETC-25 PR 2, L14): phantoms are NETC-39's, reported.
            fail(
                "unfired_shots",
                format!(
                    "{} of {shots} shots had no verdict from the server: {why}",
                    u.unfired - u.excused
                ),
            );
        }
        let e = &report.end_state;
        if e.min_travel_m < 1.0 || e.min_turn_rad < 0.1 || e.met_players == 0 {
            fail(
                "stability",
                format!(
                    "the players did not play: least travel {:.2} m, least turn {:.2} rad, {} met another",
                    e.min_travel_m, e.min_turn_rad, e.met_players
                ),
            );
        }
        let missing: Vec<&str> = ENGINE_VALIDATORS
            .iter()
            .copied()
            .filter(|name| !report.anticheat.validator_names.contains(name))
            .collect();
        if !missing.is_empty() {
            fail(
                "anticheat",
                format!(
                    "the server did not run the engine validators {missing:?}; it ran {:?}",
                    report.anticheat.validator_names
                ),
            );
        }
    }
    for (client, d) in &report.end_state.mismatched {
        fail(
            "desync",
            format!(
                "client {client}'s players are {d:.3} m from the server's after standing still"
            ),
        );
    }
    for m in &report.end_state.components_mismatched {
        let what = m
            .component
            .as_deref()
            .map_or_else(|| "presence".to_string(), |c| format!("`{c}`"));
        fail(
            "desync",
            format!(
                "client {}'s {what} on entity {} differs from the server's after standing still (players within {:.3} m)",
                m.client, m.net_entity, report.end_state.max_distance_m
            ),
        );
    }
    let a = &report.anticheat;
    if a.review + a.restrict > 0 || a.cases > 0 {
        fail(
            "anticheat",
            format!(
                "{} Review and {} Restrict findings about clients, {} cases: {:?}",
                a.review, a.restrict, a.cases, a.first
            ),
        );
    }
    for found in &report.detectors {
        fail("detectors", found.clone());
    }
    report.passed = failures.is_empty();
    report.failures = failures;
}

/// The project root from this crate's manifest directory, for the specs' budget rows.
pub fn project_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NETC-51: a confirm one tick over the limit is in the bound; past that, each tick over the
    /// limit needs a lost carrying snapshot or a late-fire tick, and the free tick is not added
    /// on top of loss.
    #[test]
    fn a_late_confirm_is_explained_only_by_enough_loss() {
        use super::{confirm_lateness, ConfirmLateness as L};
        assert_eq!(confirm_lateness(10, 10, 0, 0), L::InBound);
        assert_eq!(confirm_lateness(11, 10, 0, 0), L::InBound);
        // Seed 1's two shots: 12 ticks against 10, two snapshots lost in a row.
        assert_eq!(confirm_lateness(12, 10, 2, 0), L::Explained);
        assert_eq!(confirm_lateness(12, 10, 1, 0), L::Unexplained);
        // A late fire counts as loss: one lost input frame and one lost snapshot.
        assert_eq!(confirm_lateness(12, 10, 1, 1), L::Explained);
        assert_eq!(confirm_lateness(12, 10, 0, 2), L::Explained);
        assert_eq!(confirm_lateness(13, 10, 1, 1), L::Unexplained);
        assert_eq!(confirm_lateness(13, 10, 3, 0), L::Explained);
    }

    /// NETC-51 (M1): only the unbroken run from the judging frame counts, each frame once.
    #[test]
    fn only_the_run_from_the_judging_frame_counts() {
        let drops: VecDeque<u64> = [100, 101, 104, 110].into_iter().collect();
        assert_eq!(lost_run(&drops, 100, 120), 2);
        assert_eq!(lost_run(&drops, 102, 120), 0);
        assert_eq!(lost_run(&drops, 104, 120), 1);
        // Never past the arrival.
        assert_eq!(lost_run(&drops, 100, 101), 1);
        // The gate's link: 50 ms and 2 ms of jitter at 60 Hz.
        assert_eq!(confirm_leg_bound(50.0, 2.0), 5);
    }
    use soak::records::{PredictionSample, PredictionWatch};

    /// NETC-45: the stall's server frames catch up every paused tick at most 8 a frame, and the
    /// client's one long frame takes its pause's time.
    #[test]
    fn a_host_stall_catches_the_server_up_and_steps_the_client_once() {
        let s = HostStall::netc45();
        let ticks = |dt: Option<f64>| dt.map(|dt| (dt / harness::DT).round() as u64);
        let server: Vec<Option<u64>> = (598..618).map(|f| ticks(s.server_dt(f))).collect();
        let mut want = vec![Some(1), Some(1)];
        want.extend([None; 13]);
        want.extend([Some(8), Some(7), Some(1), Some(1), Some(1)]);
        assert_eq!(server, want);
        let client: Vec<Option<u64>> = (602..615).map(|f| ticks(s.client_dt(f))).collect();
        let mut want = vec![Some(1)];
        want.extend([None; 10]);
        want.extend([Some(11), Some(1)]);
        assert_eq!(client, want);
    }

    /// NETC-28 P3 and P7: the spike's excused window comes from the tick rate and the ring, and
    /// a snap inside it is reported while one a tick after it fails the `prediction` row.
    #[test]
    fn a_snap_after_the_spikes_window_fails() {
        let s = Spike::netc28();
        let window = s.excused_ticks(60, 16);
        // The spike, a round trip at 400 ms each way, the ring, and clock sync's resync.
        assert_eq!(window, 2 + 48 + 16 + 3 + 3 + 48);
        assert_eq!(s.excused_ticks(30, 8), 2 + 24 + 8 + 3 + 3 + 24);
        assert!(!s.excuses(s.at - 1, 60, 16));
        assert!(s.excuses(s.at, 60, 16) && s.excuses(s.at + window - 1, 60, 16));
        assert!(!s.excuses(s.at + window, 60, 16));
        for snap_at in [s.at + 5, s.at + window - 1, s.at + window] {
            let mut w = PredictionWatch::default();
            let mut stats = euc_netcode::PredictionStats::default();
            for frame in 0..s.at + window + 60 {
                stats.predicted_ticks = frame + 1;
                stats.compared += 1;
                if frame == snap_at {
                    stats.compared += 1;
                    stats.too_old += 1;
                }
                let sample = PredictionSample {
                    stats: stats.clone(),
                    newest: Some(stats.predicted_ticks),
                    history_from: Some(1),
                    ring_ticks: 16,
                    tick_hz: 60,
                    skip_window: None,
                };
                w.observe(&sample, s.excuses(frame, 60, 16));
            }
            let fault = w.row().fault(s.client);
            assert_eq!(
                fault.is_some(),
                snap_at >= s.at + window,
                "{snap_at}: {fault:?}"
            );
        }
    }
}
