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
//!   and `detectors`. The spec's "verdict within RTT + 1 tick" row is reported and not judged
//!   until NETC-25 amends it; an interim fence on the measured ticks is judged instead. The server's tick time is reported and never judged (`judged: false`):
//!   it is wall time on whatever host ran the soak.
//! - **The limits** come from the specs' budget rows by name ([`SoakBudgets::from_specs`]).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::PoisonError;

use euc_anticheat::integrity::{anticheat_channels, AcceptedManifests};
use euc_anticheat::{
    AntiCheatHandle, AntiCheatServerConfig, AntiCheatServerPlugin, AntiCheatSettings, InputLimits,
    MatchId, Severity, SubjectId,
};
use euc_anticheat_integrity::{DevNull, IntegrityClientPlugin, ProviderSource};
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::harness::{wp, GreyboxBuilder};
use euc_gameplay::{eye_of, look_angles_to};
use euc_gameplay_net::harness::{self, intent, Scene, Setup, HZ};
use euc_gameplay_net::{hitreg, make_networked_weapon, NetPawn};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponId, WeaponLibrary};
use euc_kernel::App;
use euc_math::WorldPos;
use euc_netcode::{HitResolved, InterpolationClock, NetcodeConfig, Predicted};
use euc_physics::{drawn_transform, WorldTransform};
use euc_replication::{ReplicationPlugin, ReplicationRegistry};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner, TransportPlugin};
use euc_verify::budgets::{parse_budget_table, BudgetRow};
use serde::Serialize;

use crate::{
    BotObservation, BotSettings, Detector, DetectorObservation, FallThroughDetector, ObjectiveView,
    OutOfBoundsDetector, SoftLockDetector, StuckDetector,
};

/// The scene's name in every report, so its numbers are never read as a game's.
pub const SCENE: &str = "harness:soak";
/// Ticks in one script loop.
pub const LOOP: u64 = 600;
/// Ticks the players stand still before the end state is compared.
pub const SETTLE_TICKS: u64 = 240;
/// Per-second rows a report keeps: the newest, in a ring.
pub const SECOND_ROWS: usize = 900;
/// The interim fence on shot-to-verdict ticks at the gate's link, judged until NETC-25 lands
/// and the spec row's amended criterion turns on (reviews/mcp10-ver05-plan-review.md, section
/// 8): one tick above what the first run measured.
pub const INTERIM_VERDICT_P99_TICKS: u32 = 13;
pub const INTERIM_VERDICT_MAX_TICKS: u32 = 14;
/// Ticks after which a shot with no verdict counts as one the server never fired.
const VERDICT_GIVE_UP: u64 = 120;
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

/// The yard: the course's open floor west of its features, walled on four sides.
const YARD_X: (f64, f64) = (-19.0, 8.5);
const YARD_Z: (f64, f64) = (-2.0, 20.0);

/// A fault a test injects to show the run fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Fault {
    /// One client's copy of another player is moved a metre while everyone stands still: the
    /// server has nothing new to send, so the copy stays wrong.
    MovedCopy { client: usize },
    /// One client gets a clean link instead of the configured one.
    CleanLinkFor { client: usize },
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
    /// Whether any shot the server never fired fails the run (the nightly form). Otherwise
    /// only an unfired shot with no synthesised frame beside it does (the pre-merge form,
    /// until NETC-25).
    pub strict_unfired: bool,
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
            strict_unfired: false,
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
    /// The share of shots judged in time: prediction's hit verdict latency row. Reported.
    pub verdict_share: f64,
    /// The interim fence on shot-to-verdict ticks, judged.
    pub verdict_p99_ticks: u32,
    pub verdict_max_ticks: u32,
    /// Ticks over the round trip a verdict may take: the same row.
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
            verdict_p99_ticks: INTERIM_VERDICT_P99_TICKS,
            verdict_max_ticks: INTERIM_VERDICT_MAX_TICKS,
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
    /// Of those, shots the server judged and the client heard of in time.
    pub verdicts_in_time: u64,
    pub verdicts_late: u64,
    /// Shots its prediction fired that the server never fired: no verdict within two seconds.
    pub shots_unfired: u64,
    /// Of those, the ones with no synthesised server input frame within
    /// [`UNFIRED_EXPLAINED_TICKS`] of the shot's tick.
    pub shots_unfired_unexplained: u64,
    /// Ticks from a shot to its verdict reaching the client, at most.
    pub verdict_max_ticks: u64,
    pub interp_frames: u64,
    pub interp_starved_frames: u64,
    /// Server ticks that ran this client's pawn on a synthesised input frame, because its own
    /// had not arrived (reported). A press in such a frame is a shot the server never fires.
    pub server_inputs_synthesized: u64,
    /// Of those, ticks whose real frame arrived afterwards (reported).
    pub server_inputs_late: u64,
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
    pub verdicts_late: u64,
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

/// The players as each side has them once everyone stands still.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct EndState {
    /// Clients whose players do not match the server's, with the worst distance in metres.
    pub mismatched: Vec<(usize, f64)>,
    pub max_distance_m: f64,
    /// Players that pushed another at least once (their running push total moved).
    pub pushed_players: u64,
    pub confirmed_hits: u64,
    /// The furthest any player walked from its start, metres: bots that never move pass nothing.
    pub min_travel_m: f64,
    pub min_turn_rad: f32,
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
    /// Whether "every shot the client fired was fired by the server" was judged: in the
    /// nightly form, and pre-merge once NETC-25 lands.
    pub strict_judged: bool,
    /// Whether "every unfired shot is explained" was judged: always.
    pub explained_judged: bool,
    pub note: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct VerdictTicks {
    /// The configured round trip in ticks, rounded up, and the limit with the budget's extra.
    pub rtt_ticks: u64,
    pub limit_ticks: u64,
    pub p50: u32,
    pub p99: u32,
    pub max: u32,
    pub samples: usize,
    /// Shots heard of within `limit_ticks`: the spec row "≤ RTT + 1 tick for 99%".
    pub in_spec_limit: u64,
    /// The spec row is reported, not judged, until NETC-25.
    pub judged: bool,
    pub note: &'static str,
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
    pub verdict_ticks: VerdictTicks,
    pub unfired_shots: UnfiredShots,
    pub correction_distances: CorrectionDistances,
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
            "  shots {}, never fired by the server {} ({} with no late input beside them); shot to verdict at the client p50 {} p99 {} max {} ticks (fence p99 {} max {}); within the spec row's {} ticks: {} (not judged, NETC-25)\n",
            sum(&|r| r.shots),
            sum(&|r| r.shots_unfired),
            sum(&|r| r.shots_unfired_unexplained),
            self.verdict_ticks.p50,
            self.verdict_ticks.p99,
            self.verdict_ticks.max,
            self.budgets.verdict_p99_ticks,
            self.budgets.verdict_max_ticks,
            self.verdict_ticks.limit_ticks,
            self.verdict_ticks.in_spec_limit,
        );
        let d = &self.correction_distances;
        out += &format!(
            "  correction distance: p50 {:.3} m, p99 {:.3} m, max {:.3} m (snap distance {:.1} m)\n",
            d.p50_m, d.p99_m, d.max_m, self.budgets.snap_distance_m
        );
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
            "  players: {} pushed another, {} confirmed hits, least travel {:.1} m; end state within {:.3} m\n",
            self.end_state.pushed_players,
            self.end_state.confirmed_hits,
            self.end_state.min_travel_m,
            self.end_state.max_distance_m,
        );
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

// ---------- the scene ----------

thread_local! {
    /// Set once the measured time is over: every script lets go of its buttons.
    static IDLE: Cell<bool> = const { Cell::new(false) };
    static SERVER: RefCell<Option<(AntiCheatHandle, Vec<&'static str>)>> = const { RefCell::new(None) };
}

fn pair_phase(i: usize) -> u64 {
    37 * (i / 2) as u64
}

/// Each player's buttons at script tick `t`. Both players of a pair keep the same phase, so
/// they walk into each other, push, and back off together before either jumps.
pub fn script(i: usize, t: u64) -> &'static [&'static str] {
    if IDLE.with(Cell::get) {
        return &[];
    }
    match (t + pair_phase(i)) % LOOP {
        0..90 => &["move_forward", "fire"],
        90..96 => &["move_forward"],
        96..120 => &["move_back", "fire"],
        120..126 => &["move_back", "jump"],
        126..150 => &["move_back"],
        150..180 => &["move_left"],
        180..240 => &["move_right", "fire"],
        240..270 => &["move_left"],
        270..330 => &["fire"],
        330..360 => &["move_forward", "sprint"],
        360..420 => &["move_back", "crouch"],
        420..450 => &["move_right"],
        450..510 => &["move_left", "fire"],
        510..540 => &["move_right"],
        540..575 => &["fire"],
        575..580 => &["reload"],
        _ => &[],
    }
}

fn moves(buttons: &[&str]) -> bool {
    buttons.iter().any(|b| b.starts_with("move_"))
}

/// Pair `i / 2` along x: one player at z = 5 facing +Z, its partner 8 m further on facing back.
pub fn place(i: usize) -> (WorldPos, f32) {
    let x = -16.0 + 3.2 * (i / 2) as f64;
    if i.is_multiple_of(2) {
        (wp(x, 0.0, 5.0), std::f32::consts::PI)
    } else {
        (wp(x, 0.0, 13.0), 0.0)
    }
}

/// A client's look: at the chest of the nearest other player as this client draws it.
fn aim(world: &mut World, _i: usize) -> Option<(f32, f32)> {
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()?;
    let at = world.get::<WorldTransform>(own)?.position;
    let remote: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .collect();
    let target = remote
        .into_iter()
        .filter_map(|e| drawn_transform(world, e))
        .min_by(|a, b| {
            a.position
                .relative_to(at)
                .length()
                .total_cmp(&b.position.relative_to(at).length())
        })?;
    let point = target
        .position
        .offset(
            target
                .rotation
                .rotate(euc_math::Vec3::new(0.0, hitreg::CHEST_Y, 0.0)),
        );
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

fn yard(world: &mut World) {
    let (x0, x1) = YARD_X;
    let (z0, z1) = YARD_Z;
    GreyboxBuilder::new()
        .block(wp(x0 - 1.0, 0.0, z0 - 1.0), wp(x0, 4.0, z1 + 1.0), 0)
        .block(wp(x1, 0.0, z0 - 1.0), wp(x1 + 1.0, 4.0, z1 + 1.0), 0)
        .block(wp(x0, 0.0, z0 - 1.0), wp(x1, 4.0, z0), 0)
        .block(wp(x0, 0.0, z1), wp(x1, 4.0, z1 + 1.0), 0)
        .spawn(world);
}

fn server_world(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    yard(world);
    hitreg::arsenal(world);
    let Some(class) = reg.class("weapon") else {
        return;
    };
    let Some(library) = world.resource::<WeaponLibrary>().cloned() else {
        return;
    };
    for (p, &pawn) in pawns.iter().enumerate() {
        let weapon = world.spawn();
        let _ = world.insert(
            weapon,
            Weapon::new(WeaponId(0), pawn, &library).with_seed(0x50AC + p as u64),
        );
        let _ = world.insert(pawn, ActiveWeapon(weapon));
        let _ = make_networked_weapon(world, weapon, pawn, 0, class);
    }
}

fn client_world(world: &mut World) {
    yard(world);
    hitreg::arsenal(world);
}

fn server_plugins(app: &mut App, replication: &ReplicationPlugin, transport: &TransportPlugin) {
    let settings = AntiCheatSettings {
        integrity_required: true,
        heartbeat_s: 5,
        ..AntiCheatSettings::default()
    };
    let mut config =
        AntiCheatServerConfig::from_settings(MatchId(5), HZ, settings, AcceptedManifests::new());
    config.accept_dev = true;
    let Ok(plugin) = AntiCheatServerPlugin::new(replication, transport.poll_time(), config) else {
        return;
    };
    let schema = intent().layout.schema().clone();
    if plugin
        .register_engine_validators(&schema, InputLimits::default())
        .is_err()
        || plugin.install(app).is_err()
    {
        return;
    }
    let validators = plugin
        .handle()
        .server(|s| s.validators().collect::<Vec<_>>())
        .unwrap_or_default();
    SERVER.with(|s| *s.borrow_mut() = Some((plugin.handle(), validators)));
}

fn client_plugins(app: &mut App, replication: &ReplicationPlugin, transport: &TransportPlugin) {
    if let Ok(plugin) = IntegrityClientPlugin::new(
        replication,
        transport.poll_time(),
        ProviderSource::Ready(Box::new(DevNull::new())),
    ) {
        let _ = plugin.install(app);
    }
}

/// The scene's setup: the yard, a rifle each, the script, the aim and anti-cheat on both ends.
pub fn setup() -> Setup {
    Setup {
        script: |_| &[],
        server: server_world,
        client: client_world,
        place: Some(place),
        script_for: Some(script),
        aim: Some(aim),
        channels: Some(anticheat_channels),
        server_plugins: Some(server_plugins),
        client_plugins: Some(client_plugins),
        ..Setup::pawn()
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
    fired: BTreeMap<u32, (u64, u64)>,
    /// The newest server ticks that ran this client on a synthesised input frame.
    synthesized_at: VecDeque<u64>,
    synthesized_seen: u64,
    /// Verdicts waiting for the client to hear the server's tick: (server tick, fired frame).
    judged: Vec<(u64, u64)>,
    seen_verdicts: BTreeSet<u32>,
    /// The server's synthesised and late input counts for this client at T0.
    synth0: (u64, u64),
    start: Option<[f64; 3]>,
    start_yaw: Option<f32>,
    travel_m: f64,
    turn_rad: f32,
    pushed: Option<[f64; 3]>,
    pushed_ever: bool,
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
    IDLE.with(|idle| idle.set(false));
    SERVER.with(|s| s.borrow_mut().take());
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
        verdict_ticks: VerdictTicks::default(),
        unfired_shots: UnfiredShots::default(),
        correction_distances: CorrectionDistances::default(),
        bytes: BytesBreakdown::default(),
        failures: Vec::new(),
        passed: false,
        server_tick_time: TickTime {
            note: "the server App's frame only; wall time on this host's cores",
            ..TickTime::default()
        },
        wall_s: 0.0,
    };
    let mut scene = Scene::with_conditioners(n, |i| conditioner(config, i), false, setup());
    let anticheat = SERVER.with(|s| s.borrow_mut().take());
    if let Err(why) = scene.try_connect_and_own() {
        report.not_started = Some(why);
        judge(&mut report);
        report.wall_s = wall.elapsed().as_secs_f64();
        return report;
    }
    // T0.
    let mut tracks: Vec<Track> = (0..n).map(|_| Track::default()).collect();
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
    }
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
    let mut verdict_took: Vec<u32> = Vec::new();
    let mut corrected_m: Vec<f32> = Vec::new();
    let rtt_ticks = (f64::from(config.rtt_ms()) * f64::from(HZ) / 1000.0).ceil() as u64;
    let in_time = rtt_ticks + budgets.verdict_extra_ticks;
    let ticks = config.seconds * u64::from(HZ);
    for frame in 0..ticks {
        // One tick of the whole scene: the server's frame, timed, then each client's.
        let started = std::time::Instant::now();
        scene.server.step_frames(1, harness::DT);
        let us = u32::try_from(started.elapsed().as_micros()).unwrap_or(u32::MAX);
        if tick_us.len() < 36_000 {
            tick_us.push(us);
        } else {
            tick_us[tick_next] = us;
        }
        tick_next = (tick_next + 1) % 36_000;
        for client in &mut scene.clients {
            client.app.step_frames(1, harness::DT);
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
                if event.severity >= Severity::Review && report.anticheat.first.len() < 8 {
                    report.anticheat.first.push(format!(
                        "tick {} {:?} {:?} {:?}",
                        event.at_tick, event.kind, event.subject, event.detail
                    ));
                }
            }
        }
        let conns: Vec<_> = (0..n).map(|i| scene.conn(i)).collect();
        let verdicts: Vec<HitResolved> = {
            let w = lock(&scene.server_world);
            w.read_events::<HitResolved>()
        };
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
            if let Some((fired, _)) = t.fired.remove(&v.shot_seq) {
                t.judged.push((server_tick, fired));
            }
        }

        // Each client.
        {
            let server = lock(&scene.server_world);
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
                    if t.synthesized_at.len() > 64 {
                        t.synthesized_at.pop_front();
                    }
                }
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
                                t.fired.insert(s, (frame, shot_tick));
                                row.shots += 1;
                                second.shots += 1;
                            }
                        }
                    }
                    if t.shot_seq.is_none_or(|prev| seq > prev) {
                        t.shot_seq = Some(seq);
                    }
                }
                // Verdicts the client has now heard of: the server's tick reached it.
                let heard = lock(&scene.clients[i].world)
                    .resource::<InterpolationClock>()
                    .and_then(InterpolationClock::newest_tick);
                if let Some(heard) = heard {
                    t.judged.retain(|&(tick, fired)| {
                        if heard < tick {
                            return true;
                        }
                        let took = frame.saturating_sub(fired);
                        row.verdict_max_ticks = row.verdict_max_ticks.max(took);
                        verdict_took.push(u32::try_from(took).unwrap_or(u32::MAX));
                        if took <= in_time {
                            row.verdicts_in_time += 1;
                        } else {
                            row.verdicts_late += 1;
                            second.verdicts_late += 1;
                        }
                        false
                    });
                }
                let synthesized_at = &t.synthesized_at;
                t.fired.retain(|_, (fired, shot_tick)| {
                    let waiting = frame.saturating_sub(*fired) < VERDICT_GIVE_UP;
                    if !waiting {
                        row.shots_unfired += 1;
                        if !synthesized_at
                            .iter()
                            .any(|at| at.abs_diff(*shot_tick) <= UNFIRED_EXPLAINED_TICKS)
                        {
                            row.shots_unfired_unexplained += 1;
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
                    }
                    t.pushed = Some(pushed);
                }
                let buttons = script(i, frame);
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
                    input_active: moves(buttons),
                    // Pushing against a partner or a wall is the script, not a stuck pawn.
                    idle_intended: !moves(buttons),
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
    }
    report.ticks = ticks;

    // The totals, before anyone stands still.
    let seconds = config.seconds.max(1) as f64;
    for i in 0..n {
        let now = counters(&scene, i);
        let t = &tracks[i];
        let row = &mut rows[i];
        row.rtt_ms = rtt_ms(&scene, i);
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
        row.shots = row
            .shots
            .saturating_sub((t.fired.len() + t.judged.len()) as u64);
    }

    // Everyone stands still; then every client's players are where the server's are.
    IDLE.with(|idle| idle.set(true));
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
    }
    let server = pawn_positions(&mut lock(&scene.server_world));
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
    verdict_took.sort_unstable();
    {
        let sum = |f: &dyn Fn(&ClientRow) -> u64| report.clients.iter().map(f).sum::<u64>();
        let unfired = sum(&|r| r.shots_unfired);
        let unexplained = sum(&|r| r.shots_unfired_unexplained);
        report.unfired_shots = UnfiredShots {
            shots: sum(&|r| r.shots),
            unfired,
            explained: unfired - unexplained,
            unexplained,
            strict_judged: config.strict_unfired,
            explained_judged: true,
            note: "a press in an input frame that arrives late is lost: the server runs that tick on a synthesised frame (NETC-25)",
        };
    }
    report.verdict_ticks = VerdictTicks {
        rtt_ticks,
        limit_ticks: in_time,
        p50: percentile(&verdict_took, 50),
        p99: percentile(&verdict_took, 99),
        max: verdict_took.last().copied().unwrap_or(0),
        samples: verdict_took.len(),
        in_spec_limit: verdict_took
            .iter()
            .filter(|t| u64::from(**t) <= in_time)
            .count() as u64,
        judged: false,
        note:
            "the spec row leaves out the server's input buffer; NETC-25 amends it and turns it on",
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
    IDLE.with(|idle| idle.set(false));
    report
}

/// The per-tick part of [`counters`]: prediction's corrections only.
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
        if r.unstable_ticks > 0 || r.resyncs > 0 {
            fail(
                "stability",
                format!(
                    "client {c} was not connected, synced and predicting its pawn on {} ticks, with {} resyncs",
                    r.unstable_ticks, r.resyncs
                ),
            );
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
    let in_time = total(&|r| r.verdicts_in_time);
    if report.not_started.is_none() && !report.clients.is_empty() {
        // The interim fence (see `INTERIM_VERDICT_P99_TICKS`): every shot has a verdict the
        // client heard of, and none took longer than the first run's by more than a tick.
        let v = &report.verdict_ticks;
        let heard = in_time + total(&|r| r.verdicts_late);
        let u = &report.unfired_shots;
        if shots == 0 {
            fail("hit_verdicts", "nobody fired".into());
        } else if heard + u.unfired != shots {
            // Strict everywhere: a shot the server fired has a verdict its client heard.
            fail(
                "hit_verdicts",
                format!(
                    "{heard} verdicts were heard for the {} shots the server fired",
                    shots - u.unfired
                ),
            );
        }
        if u.unexplained > 0 {
            fail(
                "unfired_shots",
                format!(
                    "{} shots were never fired by the server with no late input beside them",
                    u.unexplained
                ),
            );
        } else if u.strict_judged && u.unfired > 0 {
            fail(
                "unfired_shots",
                format!(
                    "{} of {shots} shots were never fired by the server: each press was in an input frame that arrived late (NETC-25)",
                    u.unfired
                ),
            );
        }
        if shots > 0 && (v.p99 > b.verdict_p99_ticks || v.max > b.verdict_max_ticks) {
            fail(
                "hit_verdicts",
                format!(
                    "shot to verdict took p99 {} and at most {} ticks, over the fence of {} and {}",
                    v.p99, v.max, b.verdict_p99_ticks, b.verdict_max_ticks
                ),
            );
        }
        let e = &report.end_state;
        if e.min_travel_m < 1.0 || e.min_turn_rad < 0.1 || e.pushed_players == 0 {
            fail(
                "stability",
                format!(
                    "the players did not play: least travel {:.2} m, least turn {:.2} rad, {} pushed another",
                    e.min_travel_m, e.min_turn_rad, e.pushed_players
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
