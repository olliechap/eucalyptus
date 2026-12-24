//! The 16-client net soak over real UDP sockets (MCP-23 PR 2b, `gate.net_soak_udp`): a server and
//! its bot clients as separate `eucalyptus-session` processes on 127.0.0.1, each client behind
//! its own conditioner, for a run of wall time, judged on VER-05's budgets.
//!
//! - **What it proves and what it does not.** Real sockets on one host's loopback: the real IO
//!   path, separate address spaces, the real key path, wall-clock pacing and per-process
//!   behaviour. Not clock skew, not a real path (loss, latency and jitter are still the seeded
//!   conditioner's), not what a real network adds. Nothing here is deterministic: the seed fixes
//!   the bots' inputs and the links' random streams only.
//! - **The run.** [`run`] opens a UDP session of the `soak` scene through
//!   `euc_verify_scenes::udp`, gives every client one script start, measures `seconds` of wall
//!   time while it drains the server's detector rows, ends every side's window, lets the players
//!   stand still and compares each client's players with the server's (convergence), then
//!   collects each side's record and pairs them.
//! - **The verdict** ([`judge`]) is VER-05's with the UDP changes of the plan review: convergence
//!   instead of desync (C9); shot to verdict and NETC-32's fire to confirm reported, not judged (C10); bandwidth
//!   peaks in 60-tick windows with the wall-second peak reported (C11); the server's kernel drops
//!   judged at 0 with no flooder and reported with one (C11); rows red in `gate.net_soak` for an
//!   open WP carry `known_red` (C13). An overloaded host makes the run inconclusive (C8).
//! - **The flooder** (C19) lives here only: it sends to its own session's server port on
//!   127.0.0.1, at 1 to 100,000 datagrams a second, of at most 1,200 bytes, for the run only.

// The soak runs on the wall clock: the run's length, the host probe, the polls and the flooder's
// pace all read it. Nothing it judges is a simulated quantity read from it.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_math::{DVec3, WorldPos};
use euc_verify_scenes::process::{resident_mb, Launcher};
use euc_verify_scenes::soak::records::{self, ClientRecord, ObsRow, ServerRecord};
use euc_verify_scenes::soak::{self, YARD_X, YARD_Z};
use euc_verify_scenes::udp::{Side, UdpConfig, UdpError, UdpScene, UdpSession, WebClients};
use serde::Serialize;
use serde_json::{json, Value};

use crate::net_soak::{SoakBudgets, END_STATE_M, ENGINE_VALIDATORS, SECOND_ROWS, SETTLE_TICKS};
use crate::{
    BotObservation, BotSettings, BrowserBounds, Detector, DetectorObservation, FallThroughDetector,
    HostRule, ObjectiveView, OutOfBoundsDetector, SoftLockDetector, StuckDetector,
};

/// The scene's name in every report.
pub const SCENE: &str = soak::SCENE;
/// Ticks the stand-still may extend to, 30 at a time, while some copy is still out (C9).
pub const MAX_SETTLE_TICKS: u64 = 300;
/// Ticks the settle grows by each time.
pub const SETTLE_STEP_TICKS: u64 = 30;
/// Server ticks between the server's window opening and every script's start: the clients
/// hear `soak_begin` before their scripts move.
pub const START_LEAD_TICKS: u64 = 30;
/// Wall time a session gets to open: every client connected, synced and predicting.
pub const OPEN_BUDGET_S: u64 = 120;
/// Margin on the driver's own deadline past the run, its open and its settle (C16).
pub const DEADLINE_MARGIN_S: u64 = 300;
/// The flooder's bounds (C19).
pub const FLOOD_MAX_RATE: u32 = 100_000;
pub const FLOOD_MAX_PAYLOAD: usize = 1200;
/// Each child's memory limit.
pub const CHILD_MEMORY_MB: u64 = 4096;
/// The longest run over UDP: each child keeps its lists for an hour at most
/// (`records::MAX_ROWS`), so a longer run would stop counting without a word (#465 F4f).
pub const MAX_UDP_SECONDS: u64 = 3600;
/// The WP each known-red row waits on (C13): none now. The unfired row's NETC-25 came off with
/// its PR 2, and the #509 fix re-review (R7) put a label back: one valid 10-minute run of three
/// at 1% failed on shots lost beside a stall's backlog under the flood cap, after NETC-25's late
/// path. NETC-43's G3 then left one unheard shot whose claim rode too few messages, NETC-55, and
/// NETC-55's G3 (`ci-logs/netc55/`, three valid runs at 1%, 0 unexplained) took the label off: an
/// unfired row fails unlabelled.
pub const KNOWN_RED_UNFIRED: Option<&str> = None;

/// A flood of junk datagrams at the session's own server (C19).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Flood {
    pub rate_per_s: u32,
    pub payload_bytes: usize,
    /// Stop after this long, or with the run.
    pub max_s: Option<u64>,
    /// Stop after this many datagrams.
    pub max_datagrams: Option<u64>,
}

impl Flood {
    /// Refuses a flood outside C19's bounds.
    pub fn check(&self) -> Result<(), String> {
        if !(1..=FLOOD_MAX_RATE).contains(&self.rate_per_s) {
            return Err(format!(
                "the flood rate must be 1 to {FLOOD_MAX_RATE} datagrams a second"
            ));
        }
        if !(1..=FLOOD_MAX_PAYLOAD).contains(&self.payload_bytes) {
            return Err(format!(
                "the flood payload must be 1 to {FLOOD_MAX_PAYLOAD} bytes"
            ));
        }
        Ok(())
    }
}

/// L4 and #465 F2: whether this binary may run a soak over UDP. `build` is its own
/// `EUC_BUILD_IDENTITY`, `expected` the identity xtask built it with (`EUC_EXPECT_BUILD`),
/// `scratch` whether `--scratch` marks the run as not evidence. A binary xtask did not just
/// build, one from a tree with uncommitted changes and one with no named tree are refused
/// unless `--scratch`; a binary other than the one xtask built is refused even then.
pub fn check_build(build: &str, expected: Option<&str>, scratch: bool) -> Result<(), String> {
    if let Some(expected) = expected
        && expected != build
    {
        return Err(format!(
            "REFUSED: this net-soak was built from {build}, but xtask built {expected}: a stale binary is not run (#465 F2)"
        ));
    }
    if scratch {
        return Ok(());
    }
    if build == "unset" {
        return Err("net-soak was built from no named tree (EUC_BUILD_IDENTITY was not set): run it through `cargo run -p xtask -- soak net --transport udp` from a committed tree, or pass --scratch for a run that is not evidence".into());
    }
    if build.ends_with("-dirty") {
        return Err(format!("net-soak was built from a tree with uncommitted changes ({build}): commit them, or pass --scratch for a run that is not evidence"));
    }
    if expected.is_none() {
        return Err("net-soak over UDP is run by `cargo run -p xtask -- soak net --transport udp`, which says which build it made (EUC_EXPECT_BUILD); pass --scratch for a run that is not evidence".into());
    }
    Ok(())
}

/// What to run.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UdpSoakConfig {
    pub clients: usize,
    /// Wall seconds measured.
    pub seconds: u64,
    pub seed: u64,
    /// Each way, so the round trip is twice this.
    pub latency_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub flood: Option<Flood>,
    /// Of `clients`, how many run in a browser page through the WebTransport gateway (VER-34):
    /// the last ones.
    pub web_clients: usize,
    /// How each browser client's child starts, from `xtask soak net --web-clients`.
    #[serde(skip)]
    pub web: Option<WebClients>,
    /// How far a browser client may fall behind the native clients, from
    /// `verification.settings.ron` (#1046 review C4); recorded in the report.
    pub browser_bounds: BrowserBounds,
    /// The file `xtask soak net` copies this run's stdout and stderr into as it prints them
    /// (`EUC_STEP_LOG`): the step's log, with the server's and native clients' stderr, which
    /// the key check reads too (#1046 review C5).
    #[serde(skip)]
    pub step_log: Option<std::path::PathBuf>,
}

impl UdpSoakConfig {
    /// The gate's shape: 100 ms round trip, 1% loss, no flooder.
    pub fn gate(clients: usize, seconds: u64, seed: u64) -> Self {
        Self {
            clients,
            seconds,
            seed,
            latency_ms: 50.0,
            jitter_ms: 2.0,
            loss_pct: 1.0,
            flood: None,
            web_clients: 0,
            web: None,
            browser_bounds: BrowserBounds::default(),
            step_log: None,
        }
    }

    pub fn rtt_ms(&self) -> f32 {
        self.latency_ms * 2.0
    }

    /// The driver's own deadline (C16): the run, its open, its settle and a margin.
    pub fn deadline(&self) -> Duration {
        Duration::from_secs(self.seconds + OPEN_BUDGET_S + 60 + DEADLINE_MARGIN_S)
    }
}

/// One client over the run, from both sides' records.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpClientRow {
    pub client: usize,
    /// Its own measured ticks (#465 F4b: at least 90% of the server's).
    pub ticks: u64,
    /// Its own ticks in the window on which it was not connected, synced and predicting.
    pub unstable_ticks: u64,
    pub resyncs: u64,
    pub rtt_ms: f32,
    pub down_packets: u64,
    pub down_loss_pct: f64,
    /// UDP payload a second over the server's measured ticks (judged).
    pub down_avg_bytes_per_s: f64,
    /// The most payload in one window of 60 server ticks (judged).
    pub down_peak_window_bytes: u64,
    /// The most payload in one wall second (reported).
    pub down_peak_wall_second_bytes: u64,
    pub down_wire_avg_bytes_per_s: f64,
    pub relevant_entities: u32,
    pub snapshot_bytes_per_s: u32,
    pub up_avg_bytes_per_s: f64,
    pub rollbacks: u64,
    pub resimulated_ticks: u64,
    pub corrections: u64,
    pub visible_snaps: u64,
    pub max_correction_m: f32,
    pub max_drawn_snap_m: f32,
    pub shots: u64,
    /// Of those, shots the server fired and sent a verdict for: confirmed, or with no confirm
    /// `VERDICT_GIVE_UP` ticks or more before the end (#465 F3, NETC-32).
    pub judged: u64,
    /// Of those, shots with no hit confirm by the end (NETC-32; fails `hit_verdicts`).
    pub unconfirmed: u64,
    pub shots_unfired: u64,
    pub shots_unfired_unexplained: u64,
    /// Each shot's path, graded from the server's own records (NETC-25, reported; the listed
    /// paths are in the report's total).
    pub shot_paths: crate::shot_path::ShotPaths,
    pub interp_frames: u64,
    pub interp_starved_frames: u64,
    pub server_inputs_synthesized: u64,
    pub server_inputs_late: u64,
    /// Its own socket's kernel drops (reported, never conditioner loss; Q7).
    pub os_dropped: Option<u64>,
    /// How far its players stood from the server's at the end of the settle.
    pub end_distance_m: f64,
    pub travel_m: f64,
    pub turn_rad: f32,
    pub pushed: bool,
    /// Ticks the child ran late, and skipped after a stall (reported).
    pub late_ticks: u64,
    pub skipped_ticks: u64,
    /// Its prediction from its first predicted tick (NETC-28; judged as `prediction`).
    #[serde(serialize_with = "wire_json")]
    pub prediction: records::PredictionRow,
    /// Its snapshot digests against the server's for the same (tick, piece) (VER-34).
    pub digests: DigestRow,
    /// It ran in a browser page and reached the server through the WebTransport gateway
    /// (VER-34); it is judged on every row a native client is.
    pub browser: bool,
    /// Its round trip and added loss over the window (VER-34's round-trip and loss rows).
    pub link: LinkRow,
    /// A browser client's page and gateway numbers (VER-34).
    pub web: Option<WebRow>,
}

/// A client's round trip, sampled once a measured second, and the loss its transport saw beyond
/// its conditioner's own drops, each way (VER-34).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LinkRow {
    pub rtt_samples: usize,
    pub rtt_p50_ms: f64,
    pub rtt_p95_ms: f64,
    /// Up: packets its transport declared lost less its conditioner's upstream drops, over the
    /// packets it sent, in percent.
    pub added_up_loss_pct: f64,
    /// Down: the server's declared losses to it less its conditioner's downstream drops, over
    /// the packets the server sent it, in percent.
    pub added_down_loss_pct: f64,
    /// The counts behind them, reported: [sent, declared lost, the conditioner's drops], up
    /// (the client's) and down (the server's to it, and the client's conditioner's).
    pub up_counts: [u64; 3],
    pub down_counts: [u64; 3],
}

impl LinkRow {
    fn of(c: &ClientRecord, s: &records::ServerClient) -> Self {
        let mut rtt: Vec<f64> = c
            .seconds
            .iter()
            .map(|sec| f64::from(sec.rtt_ms))
            .filter(|&v| v > 0.0)
            .collect();
        rtt.sort_by(f64::total_cmp);
        let at = |p: usize| {
            if rtt.is_empty() {
                return 0.0;
            }
            rtt[((rtt.len() * p).div_ceil(100)).clamp(1, rtt.len()) - 1]
        };
        let pct = |lost: u64, link: u64, sent: u64| {
            if sent == 0 {
                return 0.0;
            }
            (lost as f64 - link as f64) * 100.0 / sent as f64
        };
        Self {
            rtt_samples: rtt.len(),
            rtt_p50_ms: at(50),
            rtt_p95_ms: at(95),
            added_up_loss_pct: pct(c.up_declared_lost, c.link_up_dropped, c.up_packets),
            added_down_loss_pct: pct(s.down_lost, c.link_down_dropped, s.down_packets),
            up_counts: [c.up_packets, c.up_declared_lost, c.link_up_dropped],
            down_counts: [s.down_packets, s.down_lost, c.link_down_dropped],
        }
    }
}

/// A browser client's own numbers (VER-34): the page's (`maxDatagramSize`, inbox drops, frame
/// interval) and its gateway's counters, from its child's `web_stats`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct WebRow {
    pub max_datagram: Option<u64>,
    /// Judged at 0.
    pub inbox_dropped: Option<u64>,
    pub frame_ms_p50: Option<f64>,
    pub frame_ms_p95: Option<f64>,
    /// The ONLN-26 sign-in from the page's origin: signed in, and the profile read back under
    /// the same name. Judged.
    pub signin_ok: Option<bool>,
    /// The same call from an origin the services do not list failed as a refused fetch (the
    /// browser's CORS refusal). Judged.
    pub cors_refused: Option<bool>,
    /// The whole answer, reported: the gateway's per-session counts and the renderer's CPU.
    pub stats: Value,
}

impl WebRow {
    fn of(stats: &Value) -> Self {
        Self {
            max_datagram: stats["max_datagram"].as_u64(),
            inbox_dropped: stats["inbox_dropped"].as_u64(),
            frame_ms_p50: stats["frame_ms_p50"].as_f64(),
            frame_ms_p95: stats["frame_ms_p95"].as_f64(),
            signin_ok: stats.get("signin").map(|v| {
                v["ok"] == true
                    && v["name"].as_str().is_some_and(|n| !n.is_empty())
                    && v["profile_name"] == v["name"]
            }),
            cors_refused: stats.get("cors").map(|v| {
                v["ok"] == false
                    && v["error"]
                        .as_str()
                        .is_some_and(|e| e.contains(CORS_REFUSAL))
            }),
            stats: stats.clone(),
        }
    }
}

/// A frame interval under this, in a page paced from its timer, means headless Chromium no
/// longer caps the page's frames, so the soak can step from them (VER-56).
pub const RAF_READY_FRAME_MS: f64 = 20.0;

/// Warnings on the browser clients, never failures: a timer-paced page whose frames came under
/// [`RAF_READY_FRAME_MS`] (the #1044 review's C5 ruling).
pub fn browser_warnings(report: &UdpSoakReport) -> Vec<String> {
    report
        .clients
        .iter()
        .filter_map(|r| {
            let w = r.web.as_ref()?;
            let frame = w.frame_ms_p50?;
            (w.stats["pace"] == "timer" && frame < RAF_READY_FRAME_MS).then(|| {
                format!(
                    "browser client {} was paced from its timer, but its frames came every {frame:.1} ms (under {RAF_READY_FRAME_MS}): step it from requestAnimationFrame (VER-56)",
                    r.client
                )
            })
        })
        .collect()
}

/// How `FetchTransport` reports a refused fetch, a CORS refusal among them (ONLN-26).
pub const CORS_REFUSAL: &str = "fetch failed";

/// The share of the measured seconds on which each client of a browser run must have read a
/// round trip (#1046 review C3 (b)).
pub const RTT_SAMPLES_PCT: u64 = 90;

/// The browser rows of VER-34: each browser client against the native clients of the same run,
/// within the run's [`BrowserBounds`] (from `verification.settings.ron`, recorded in the
/// report's config), its page's and gateway's drops and sheds, and the server's relay faults.
/// None of them passes for want of numbers (#1046 review C3): a run with no native client to
/// compare with, a client with no round-trip samples, or a client or server that sent nothing
/// fails.
#[allow(clippy::too_many_lines)]
pub fn browser_faults(report: &UdpSoakReport) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let browsers: Vec<&UdpClientRow> = report.clients.iter().filter(|r| r.browser).collect();
    if browsers.is_empty() {
        return out;
    }
    let bounds = report
        .config
        .as_ref()
        .map(|c| c.browser_bounds)
        .unwrap_or_default();
    let natives: Vec<&UdpClientRow> = report.clients.iter().filter(|r| !r.browser).collect();
    if natives.is_empty() {
        for criterion in ["browser_rtt", "browser_loss"] {
            out.push((
                criterion,
                "no native client in the run to compare with (--web-clients must be under --clients)".to_string(),
            ));
        }
    }
    // Every client in the comparison, the browsers and the native baseline, needs a round trip
    // on at least RTT_SAMPLES_PCT of the measured seconds.
    let seconds = report.config.as_ref().map_or(0, |c| c.seconds);
    let rtt_floor = (seconds * RTT_SAMPLES_PCT).div_ceil(100).max(1);
    for r in &report.clients {
        let c = r.client;
        if (r.link.rtt_samples as u64) < rtt_floor {
            out.push((
                "browser_rtt",
                format!(
                    "client {c} has {} round-trip samples, under {rtt_floor} ({RTT_SAMPLES_PCT}% of {seconds} measured seconds), so its round trip was not compared",
                    r.link.rtt_samples
                ),
            ));
        }
        if r.link.up_counts[0] == 0 || r.link.down_counts[0] == 0 {
            out.push((
                "browser_loss",
                format!(
                    "client {c} sent {} packets and the server sent it {}, so its loss was not compared (each must be over 0)",
                    r.link.up_counts[0], r.link.down_counts[0]
                ),
            ));
        }
    }
    let max = |f: &dyn Fn(&UdpClientRow) -> f64| {
        natives
            .iter()
            .map(|r| f(r))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    for b in &browsers {
        let c = b.client;
        if !natives.is_empty() {
            for (way, mine, theirs) in [
                (
                    "up",
                    b.link.added_up_loss_pct,
                    max(&|r| r.link.added_up_loss_pct),
                ),
                (
                    "down",
                    b.link.added_down_loss_pct,
                    max(&|r| r.link.added_down_loss_pct),
                ),
            ] {
                if mine > theirs + bounds.loss_slack_pct {
                    out.push(("browser_loss", format!(
                        "browser client {c}'s added loss {way} is {mine:.2}%, over the native clients' largest {theirs:.2}% + {}",
                        bounds.loss_slack_pct
                    )));
                }
            }
            for (name, mine, theirs, slack) in [
                (
                    "median",
                    b.link.rtt_p50_ms,
                    max(&|r| r.link.rtt_p50_ms),
                    bounds.rtt_p50_slack_ms,
                ),
                (
                    "p95",
                    b.link.rtt_p95_ms,
                    max(&|r| r.link.rtt_p95_ms),
                    bounds.rtt_p95_slack_ms,
                ),
            ] {
                if mine > theirs + slack {
                    out.push(("browser_rtt", format!(
                        "browser client {c}'s round-trip {name} is {mine:.1} ms, over the native clients' largest {theirs:.1} ms + {slack}"
                    )));
                }
            }
        }
        match &b.web {
            None => out.push((
                "browser_loss",
                format!("browser client {c} gave no page or gateway numbers (web_stats)"),
            )),
            Some(w) => {
                if w.inbox_dropped != Some(0) {
                    out.push(("browser_loss", format!(
                        "browser client {c}'s WebTransport inbox dropped {:?} datagrams (must be 0)",
                        w.inbox_dropped
                    )));
                }
                if w.signin_ok != Some(true) {
                    out.push((
                        "signin",
                        format!(
                        "browser client {c}'s ONLN-26 sign-in and profile read did not succeed: {}",
                        w.stats["signin"]
                    ),
                    ));
                }
                if w.cors_refused != Some(true) {
                    out.push(("signin", format!(
                        "browser client {c}'s call from an unlisted origin was not refused as CORS: {}",
                        w.stats["cors"]
                    )));
                }
            }
        }
    }
    let gateway = report.gateway.as_ref();
    let dropped = gateway.and_then(|g| g.counter("datagrams_dropped"));
    if dropped != Some(0) {
        out.push((
            "browser_loss",
            format!("the browser clients' gateway dropped {dropped:?} datagrams (must be 0)"),
        ));
    }
    // Its shared per-address budget, which one gateway in front of every browser client exists
    // to load (#1044 review C6, #1046 review C2).
    let shed = gateway.and_then(|g| g.counter("datagrams_shed"));
    if shed != Some(0) {
        out.push((
            "browser_loss",
            format!("the browser clients' gateway shed {shed:?} datagrams over its per-address budget (must be 0)"),
        ));
    }
    if let Some(k) = &report.key {
        if k.gateway_log_holds_key {
            out.push(("key", "the gateway's log holds the session key".to_string()));
        }
        for t in &k.transcripts {
            if t.bytes == 0 {
                out.push((
                    "key",
                    format!(
                        "browser client {}'s transcript is missing, so the key check saw nothing",
                        t.client
                    ),
                ));
            } else if t.holds_key {
                out.push((
                    "key",
                    format!(
                        "browser client {}'s transcript holds the session key",
                        t.client
                    ),
                ));
            }
        }
        match &k.step_log {
            None => out.push((
                "key",
                "the run was given no step log (EUC_STEP_LOG, set by `xtask soak net`), so the key check did not read it".to_string(),
            )),
            Some(l) if l.bytes == 0 => out.push((
                "key",
                "the step log was empty, so the key check saw nothing".to_string(),
            )),
            Some(l) if l.holds_key => {
                out.push(("key", "the step's log holds the session key".to_string()));
            }
            Some(_) => {}
        }
        if k.report_holds_key {
            out.push(("key", "the report holds the session key".to_string()));
        }
    }
    let r = &report.relay;
    if r.untrusted + r.malformed + r.peer_changed > 0 {
        out.push(("relay", format!(
            "the server counted relay faults: {} untrusted, {} malformed, {} peer changed (each must be 0)",
            r.untrusted, r.malformed, r.peer_changed
        )));
    }
    out
}

/// The shared gateway's counters, from the line it printed as it stopped (VER-34).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GatewayRow {
    /// `None` when it printed no counters.
    pub counters: Option<BTreeMap<String, u64>>,
}

impl GatewayRow {
    /// One counter; `datagrams_dropped` and `datagrams_shed` are judged at 0.
    pub fn counter(&self, name: &str) -> Option<u64> {
        self.counters.as_ref()?.get(name).copied()
    }
}

/// The session key looked for in what a page or a log could see (VER-34, #1046 review C5):
/// - each browser client's transcript: every navigation and answer its child gave the page,
///   the page's console and errors, and the page's call answers;
/// - the shared gateway's log, everything it printed;
/// - the step's log as `xtask soak net` printed it so far ([`StepLogRow`]): net-soak's own
///   lines, and the server's, the native clients' and the browser clients' children's stderr,
///   up to the moment every child had stopped;
/// - and this report.
///
/// It does not read the online services' own log files (each browser client's child prints
/// their lines into the step log as it stops them), the browser's profile or cache on disk, or
/// what the report summary prints after the check.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct KeyRow {
    pub transcripts: Vec<TranscriptRow>,
    pub gateway_log_holds_key: bool,
    /// `None` when the run was given no step log (not through `xtask soak net`), which fails.
    pub step_log: Option<StepLogRow>,
    pub report_holds_key: bool,
}

/// The step's log as the key check read it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StepLogRow {
    /// Its length when read; 0 fails as a key found would.
    pub bytes: u64,
    pub holds_key: bool,
}

/// How long the key check waits, once every child has stopped, for `xtask` to copy the last
/// lines they printed into the step log.
const STEP_LOG_SETTLE: Duration = Duration::from_millis(500);

/// Reads the step log for the key (#1046 review C5).
fn step_log_row(
    path: Option<&std::path::Path>,
    key: &euc_verify_scenes::udp::KeyCheck,
) -> Option<StepLogRow> {
    let path = path?;
    std::thread::sleep(STEP_LOG_SETTLE);
    let text = std::fs::read(path).unwrap_or_default();
    Some(StepLogRow {
        bytes: text.len() as u64,
        holds_key: key.holds(&text),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TranscriptRow {
    pub client: usize,
    /// Its length; 0 when it is missing, which fails as a key found would.
    pub bytes: u64,
    pub holds_key: bool,
}

/// The shared gateway's log, beside the transcripts, which the key check reads too.
const GATEWAY_LOG: &str = "gateway.log";

/// Reads each browser client's transcript and looks for the key (VER-34).
fn transcripts_row(
    web: Option<&WebClients>,
    clients: usize,
    key: &euc_verify_scenes::udp::KeyCheck,
) -> Option<KeyRow> {
    let web = web?;
    let dir = web.launcher.transcripts.as_ref();
    let rows = (clients - web.count..clients)
        .map(|client| {
            let text = dir
                .and_then(|d| {
                    std::fs::read(euc_verify_scenes::process::transcript_path(d, client)).ok()
                })
                .unwrap_or_default();
            TranscriptRow {
                client,
                bytes: text.len() as u64,
                holds_key: key.holds(&text),
            }
        })
        .collect();
    let gateway_log = dir
        .and_then(|d| std::fs::read(d.join(GATEWAY_LOG)).ok())
        .unwrap_or_default();
    Some(KeyRow {
        transcripts: rows,
        gateway_log_holds_key: key.holds(&gateway_log),
        step_log: None,
        report_holds_key: false,
    })
}

/// One client's REPL-47 digests against the server's (VER-34, "same state", exact), by REPL-47's
/// comparison rule (the replication spec's REPL-47 status): every (tick, piece) both hold
/// complete must agree, and the client must hold at least [`DIGEST_COVERAGE_PCT`] of those the
/// server sampled for it. A client digest with fewer entities than the server's is incomplete
/// (its delta baseline was gone): neither a match nor a mismatch, and it counts against
/// coverage. Empty pieces are left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DigestRow {
    /// Digests the server sampled for this client in the window, empty pieces left out.
    pub server: u64,
    /// The ticks those were sampled on: the floor reads them (#1044 review C7).
    pub server_ticks: u64,
    /// Of those, the ones the client also holds complete, compared.
    pub compared: u64,
    /// Of those, the ones the client holds with fewer entities (a missing baseline).
    pub incomplete: u64,
    pub coverage_pct: f64,
    pub mismatches: u64,
    /// The first mismatches: (tick, server's entities, client's entities).
    pub first_mismatches: Vec<(u64, u64, u64)>,
}

/// The least share of a run's sampling ticks on which the server must have sampled a digest for
/// each client (#1044 review C7): a server that sampled too little makes coverage hollow.
pub const DIGEST_TICKS_FLOOR_PCT: f64 = 90.0;

/// The sampling ticks a run of `seconds` holds: one every
/// [`records::DIGEST_EVERY_TICKS`] at `hz`.
pub fn digest_ticks_expected(seconds: u64, hz: u64) -> u64 {
    seconds * hz / records::DIGEST_EVERY_TICKS
}

/// The floor's verdict on one client's row.
pub fn digest_floor_fault(c: usize, row: &DigestRow, expected: u64) -> Option<String> {
    let floor = expected as f64 * DIGEST_TICKS_FLOOR_PCT / 100.0;
    ((row.server_ticks as f64) < floor).then(|| {
        format!(
            "the server sampled digests for client {c} on {} ticks, under {DIGEST_TICKS_FLOOR_PCT}% of the run's {expected} sampling ticks",
            row.server_ticks
        )
    })
}

/// The least share of the server's sampled digests a client must hold (VER-34).
pub const DIGEST_COVERAGE_PCT: f64 = 90.0;
/// Mismatches a row lists.
const DIGEST_MISMATCHES_LISTED: usize = 8;

/// Pairs a client's digests with the server's by (tick, piece): `[tick, piece, digest,
/// entities]` each.
pub fn compare_digests(server: &[[u64; 4]], client: &[[u64; 4]]) -> DigestRow {
    let held: BTreeMap<(u64, u64), [u64; 4]> = client.iter().map(|d| ((d[0], d[1]), *d)).collect();
    let mut row = DigestRow::default();
    let mut ticks = std::collections::BTreeSet::new();
    for s in server.iter().filter(|s| !(s[1] == u64::MAX && s[3] == 0)) {
        row.server += 1;
        ticks.insert(s[0]);
        let Some(c) = held.get(&(s[0], s[1])) else {
            continue;
        };
        if c[3] < s[3] {
            row.incomplete += 1;
            continue;
        }
        row.compared += 1;
        if c[2] != s[2] {
            row.mismatches += 1;
            if row.first_mismatches.len() < DIGEST_MISMATCHES_LISTED {
                row.first_mismatches.push((s[0], s[3], c[3]));
            }
        }
    }
    row.server_ticks = ticks.len() as u64;
    row.coverage_pct = if row.server > 0 {
        row.compared as f64 * 100.0 / row.server as f64
    } else {
        0.0
    };
    row
}

/// A record that crosses as JSON, serialized the same way.
pub(crate) fn wire_json<S: serde::Serializer, T: euc_verify_scenes::Wire>(
    value: &T,
    s: S,
) -> Result<S::Ok, S::Error> {
    value.to_json().serialize(s)
}

/// One window of 60 server ticks: the most and the mean payload sent to a client.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpWindow {
    pub window: u64,
    pub down_max_bytes: u64,
    pub down_mean_bytes: u64,
}

/// The end-state comparison after the stand-still (C9).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Convergence {
    pub settle_ticks: u64,
    pub max_distance_m: f64,
    /// Clients whose players were still out of tolerance, with their distance.
    pub mismatched: Vec<(usize, f64)>,
    pub tolerance_m: f64,
}

/// NETC-32: fire to hit confirm at the client, in its own ticks, reported on UDP (C10; the
/// in-process soak judges them), and shots the server judged with no confirm by the end, which
/// fail `hit_verdicts`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpConfirmTicks {
    pub p50: u64,
    pub p99: u64,
    pub max: u64,
    pub samples: usize,
    pub unconfirmed: u64,
    /// The ticks are reported, not judged.
    pub judged: bool,
    pub note: &'static str,
}

/// Shots a client's prediction fired and the server never did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpUnfired {
    pub shots: u64,
    pub unfired: u64,
    pub explained: u64,
    pub unexplained: u64,
    /// The nightly rule: any unfired shot fails (C10).
    pub strict_judged: bool,
}

/// The server socket's kernel drops over the window (C11).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct KernelDrops {
    pub backend: String,
    pub io_threads: usize,
    pub recv_buffer_granted: Option<usize>,
    pub total: Option<u64>,
    pub per_thread: Vec<Option<u64>>,
    /// Judged at 0 with no flooder; reported with one.
    pub judged: bool,
    pub flooded: bool,
    pub note: &'static str,
    /// What the server's IO threads and endpoint refused or received over the window (#465 F6):
    /// reported, never judged.
    pub refused: UdpRefused,
}

/// [`records::IoRefused`], for the report.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpRefused {
    pub io_dropped: u64,
    pub io_source_drops: u64,
    pub io_unconfirmed_drops: u64,
    pub io_unconfirmed_cap_drops: u64,
    pub datagrams_received: u64,
    pub malformed_packets: u64,
    pub foreign_datagrams: u64,
}

impl From<&records::IoRefused> for UdpRefused {
    fn from(r: &records::IoRefused) -> Self {
        Self {
            io_dropped: r.io_dropped,
            io_source_drops: r.io_source_drops,
            io_unconfirmed_drops: r.io_unconfirmed_drops,
            io_unconfirmed_cap_drops: r.io_unconfirmed_cap_drops,
            datagrams_received: r.datagrams_received,
            malformed_packets: r.malformed_packets,
            foreign_datagrams: r.foreign_datagrams,
        }
    }
}

impl UdpRefused {
    /// One line for the kernel-drop and flood lines.
    pub fn line(&self) -> String {
        format!(
            "{} datagrams received, {} malformed, {} foreign; IO refused {} (inbox full), {} (source budget), {} (unconfirmed budget), {} (unconfirmed share)",
            self.datagrams_received,
            self.malformed_packets,
            self.foreign_datagrams,
            self.io_dropped,
            self.io_source_drops,
            self.io_unconfirmed_drops,
            self.io_unconfirmed_cap_drops
        )
    }
}

/// The host probe (C8): a thread sleeping 1 ms in a loop, the host's steal time and the
/// session's own CPU time.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HostProbe {
    pub samples: usize,
    pub overshoot_p99_ms: f64,
    pub overshoot_max_ms: f64,
    pub steal_pct: Option<f64>,
    /// The session's processes' share of the host's CPU over the run.
    pub session_cpu_share: Option<f64>,
    pub host_cpus: usize,
    pub rule: Option<HostRule>,
    /// Whether the host looked overloaded by the probe or steal.
    pub overloaded: bool,
}

/// The flooder's run (C19).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FloodRow {
    pub rate_per_s: u32,
    pub payload_bytes: usize,
    pub sent: u64,
    pub seconds: f64,
}

/// A failed criterion. `known_red` names the open WP a row waits on (C13): it is still a
/// failure, never waived.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UdpFailure {
    pub criterion: &'static str,
    pub detail: String,
    pub known_red: Option<&'static str>,
}

/// Anti-cheat over the run.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpAntiCheat {
    pub validator_names: Vec<String>,
    pub info: u64,
    pub review: u64,
    pub restrict: u64,
    pub cases: u64,
    /// Each finding at Review or above: tick, client, kind and detail (the first 64).
    pub first: Vec<String>,
    /// Every finding at Review or above, counted by kind (#465 F5).
    pub serious_by_kind: Vec<(String, u64)>,
}

/// A run's report.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UdpSoakReport {
    pub scene: &'static str,
    pub transport: &'static str,
    pub deterministic: bool,
    /// The tree both binaries were built from (L4), and whether this was a scratch run.
    pub build: String,
    pub scratch: bool,
    pub config: Option<UdpSoakConfig>,
    pub budgets: Option<SoakBudgets>,
    pub not_started: Option<String>,
    /// A child of another build answered (L4): refused, exit 2, never judged.
    pub refused: Option<String>,
    /// The signal that stopped the run, if one did: the exit code is 128 plus its number.
    pub signal: Option<i32>,
    /// Why the run stopped early: a signal, the deadline, or a side that ended.
    pub stopped: Option<String>,
    /// Set when the host, not the session, was overloaded (C8): the run is neither green nor
    /// judged red, and exits 2.
    pub inconclusive: Option<String>,
    pub server_ticks: u64,
    pub clients: Vec<UdpClientRow>,
    /// The server endpoint's relay counters (TRAN-41; VER-34 judges the faults at 0).
    #[serde(serialize_with = "wire_json")]
    pub relay: records::RelayCounters,
    /// The key check on the browser clients' transcripts and this report (VER-34); `None`
    /// without browser clients.
    pub key: Option<KeyRow>,
    /// What the judge noticed without failing the run (VER-34): printed as `WARN` lines.
    pub warnings: Vec<String>,
    /// The gateway the browser clients shared (#1044 review C6): its counters as it stopped.
    /// `None` without browser clients.
    pub gateway: Option<GatewayRow>,
    /// The newest 60-tick windows: the most and the mean payload sent to a client.
    pub windows: Vec<UdpWindow>,
    pub anticheat: UdpAntiCheat,
    pub detectors: Vec<String>,
    pub obs_dropped_ticks: u64,
    pub convergence: Convergence,
    pub confirm_ticks: UdpConfirmTicks,
    pub unfired_shots: UdpUnfired,
    /// Every client's shot paths together (NETC-25, reported).
    pub shot_paths: crate::shot_path::ShotPaths,
    pub correction_p99_m: f32,
    pub kernel_drops: KernelDrops,
    pub host: HostProbe,
    pub flood: Option<FloodRow>,
    /// Peak resident memory summed over the children, sampled each second.
    pub children_peak_rss_mb: u64,
    /// The server's tick time and late ticks: wall time, never judged.
    pub server_tick_p99_us: u32,
    pub server_late_ticks: u64,
    pub server_skipped_ticks: u64,
    pub failures: Vec<UdpFailure>,
    pub passed: bool,
    pub wall_s: f64,
}

impl UdpSoakReport {
    /// The process exit code: 0 green, 1 red, 2 inconclusive (C8).
    pub fn exit_code(&self) -> u8 {
        if let Some(n) = self.signal {
            128u8.saturating_add(u8::try_from(n).unwrap_or(0))
        } else if self.refused.is_some() || self.inconclusive.is_some() {
            2
        } else if self.passed {
            0
        } else {
            1
        }
    }

    /// A screen of text. An inconclusive run's first line says so (C8).
    pub fn summary(&self) -> String {
        let mut out = String::new();
        if let Some(why) = &self.refused {
            out += &format!("REFUSED: {why}\n");
        }
        if let Some(why) = &self.inconclusive {
            out += &format!("INCONCLUSIVE: host {why}\n");
        }
        let (clients, seconds, seed, rtt, loss) =
            self.config.as_ref().map_or((0, 0, 0, 0.0, 0.0), |c| {
                (c.clients, c.seconds, c.seed, c.rtt_ms(), c.loss_pct)
            });
        out += &format!(
            "net soak over UDP {}: {clients} clients, {seconds} wall s, seed {seed}, {rtt} ms round trip, {loss}% loss ({}, real sockets on one host's loopback, not deterministic; build {}{})\n",
            if self.passed { "PASSED" } else { "FAILED" },
            self.scene,
            self.build,
            if self.scratch { ", scratch" } else { "" },
        );
        let c = &self.clients;
        let max = |f: &dyn Fn(&UdpClientRow) -> f64| c.iter().map(f).fold(0.0f64, f64::max);
        let sum = |f: &dyn Fn(&UdpClientRow) -> u64| c.iter().map(f).sum::<u64>();
        out += &format!(
            "  down per client (payload): worst average {:.0} B/s, worst 60-tick window {:.0} B, worst wall second {:.0} B (reported)\n",
            max(&|r| r.down_avg_bytes_per_s),
            max(&|r| r.down_peak_window_bytes as f64),
            max(&|r| r.down_peak_wall_second_bytes as f64),
        );
        out += &format!(
            "  corrections {}, visible snaps {}, largest {:.3} m, p99 {:.3} m\n",
            sum(&|r| r.corrections),
            sum(&|r| r.visible_snaps),
            max(&|r| f64::from(r.max_correction_m)),
            self.correction_p99_m,
        );
        let v = &self.confirm_ticks;
        let snapped: Vec<String> = c
            .iter()
            .filter(|r| r.prediction.start_snaps > 0)
            .map(|r| format!("{}: {}", r.client, r.prediction.start_snaps))
            .collect();
        out += &format!(
            "  prediction (from connect): compared {}, inside the history {}, skipped from before the history {} ({} at start), snaps after the {}-tick warm-up {}; start-up snaps by client {:?} (reported)\n",
            sum(&|r| r.prediction.compared),
            sum(&|r| r.prediction.in_history),
            sum(&|r| r.prediction.before_history),
            sum(&|r| r.prediction.start_before_history),
            c.iter().map(|r| r.prediction.warmup_ticks).max().unwrap_or(0),
            sum(&|r| r.prediction.late_too_old + r.prediction.late_ahead),
            snapped,
        );
        // NETC-45: the skip windows, each client's with its recoveries.
        let windows: Vec<String> = c
            .iter()
            .filter(|r| r.prediction.skip_windows > 0)
            .map(|r| {
                format!(
                    "{}: {} windows, recovered at {:?}",
                    r.client, r.prediction.skip_windows, r.prediction.skip_window_recoveries
                )
            })
            .collect();
        out += &format!(
            "  prediction skips of states older than the ring (NETC-45): {} in {} windows, {} recovered, longest {} ticks, past a window's deadline {} (judged); by client {:?} (reported)\n",
            sum(&|r| r.prediction.too_old_skipped),
            sum(&|r| r.prediction.skip_windows),
            sum(&|r| r.prediction.skip_windows_recovered),
            c.iter()
                .map(|r| r.prediction.longest_skip_window_ticks)
                .max()
                .unwrap_or(0),
            sum(&|r| r.prediction.late_skips_past_deadline),
            windows,
        );
        out += &format!(
            "  shots {}, judged by the server {}, no verdict by the give-up {} ({} unexplained); hit confirms (NETC-32) {}, fire to confirm p50 {} p99 {} max {} ticks (reported on UDP), judged and unconfirmed {}\n",
            self.unfired_shots.shots,
            sum(&|r| r.judged),
            self.unfired_shots.unfired,
            self.unfired_shots.unexplained,
            v.samples,
            v.p50,
            v.p99,
            v.max,
            v.unconfirmed,
        );
        out += &self.shot_paths.summary();
        out += &format!(
            "  ticks: server {}, fewest of any client {}, fewest shots of any client {}\n",
            self.server_ticks,
            c.iter().map(|r| r.ticks).min().unwrap_or(0),
            c.iter().map(|r| r.shots).min().unwrap_or(0),
        );
        out += &format!(
            "  convergence: within {:.3} m after {} settle ticks (tolerance {:.2} m)\n",
            self.convergence.max_distance_m, self.convergence.settle_ticks, END_STATE_M
        );
        let browsers: Vec<usize> = c.iter().filter(|r| r.browser).map(|r| r.client).collect();
        out += &format!(
            "  same state (REPL-47 digests): compared {}, mismatches {}, incomplete {}, least coverage {:.1}% (bar {DIGEST_COVERAGE_PCT}%); browser clients {:?}\n",
            sum(&|r| r.digests.compared),
            sum(&|r| r.digests.mismatches),
            sum(&|r| r.digests.incomplete),
            c.iter()
                .map(|r| r.digests.coverage_pct)
                .fold(f64::INFINITY, f64::min)
                .min(100.0),
            browsers,
        );
        for r in c {
            out += &format!(
                "  client {}{}: round trip p50 {:.1} ms, p95 {:.1} ms over {} s; added loss up {:.2}%, down {:.2}% (sent, declared lost, conditioner drops: up {:?}, down {:?})",
                r.client,
                if r.browser { " (browser)" } else { "" },
                r.link.rtt_p50_ms,
                r.link.rtt_p95_ms,
                r.link.rtt_samples,
                r.link.added_up_loss_pct,
                r.link.added_down_loss_pct,
                r.link.up_counts,
                r.link.down_counts,
            );
            if let Some(w) = &r.web {
                out += &format!(
                    "; largest datagram {:?} B, inbox dropped {:?}, frame p50 {:?} ms, p95 {:?} ms",
                    w.max_datagram, w.inbox_dropped, w.frame_ms_p50, w.frame_ms_p95,
                );
            }
            out += "\n";
        }
        if let Some(g) = &self.gateway {
            out += &format!(
                "  gateway (shared by the browser clients): {:?}\n",
                g.counters
            );
        }
        let rl = &self.relay;
        out += &format!(
            "  relay: {} frames, {} untrusted, {} malformed, {} peer changed\n",
            rl.frames, rl.untrusted, rl.malformed, rl.peer_changed,
        );
        let k = &self.kernel_drops;
        out += &format!(
            "  server kernel drops: {:?} over {} IO threads ({}){}; {} (reported)\n",
            k.total,
            k.io_threads,
            if k.judged { "judged" } else { "reported" },
            if k.flooded { ", with a flooder" } else { "" },
            k.refused.line(),
        );
        let a = &self.anticheat;
        out += &format!(
            "  anti-cheat: {} validators, info {}, review {}, restrict {}, cases {}; Review and above by kind {:?}; detector rows dropped on {} ticks\n",
            a.validator_names.len(),
            a.info,
            a.review,
            a.restrict,
            a.cases,
            a.serious_by_kind,
            self.obs_dropped_ticks,
        );
        let h = &self.host;
        out += &format!(
            "  host probe: overshoot p99 {:.2} ms, max {:.2} ms over {} samples; steal {:?}%; session CPU share {:?}; children peak RSS {} MB\n",
            h.overshoot_p99_ms,
            h.overshoot_max_ms,
            h.samples,
            h.steal_pct,
            h.session_cpu_share,
            self.children_peak_rss_mb,
        );
        out += &format!(
            "  server tick p99 {} us, late ticks {}, skipped {} (reported); run took {:.1} s\n",
            self.server_tick_p99_us, self.server_late_ticks, self.server_skipped_ticks, self.wall_s
        );
        if let Some(f) = &self.flood {
            out += &format!(
                "  FLOODED: {} datagrams of {} B at {}/s over {:.1} s; the server's endpoint: {}\n",
                f.sent,
                f.payload_bytes,
                f.rate_per_s,
                f.seconds,
                k.refused.line()
            );
        }
        if let Some(why) = &self.not_started {
            out += &format!("  not started: {why}\n");
        }
        if let Some(why) = &self.stopped {
            out += &format!("  stopped: {why}\n");
        }
        for w in &self.warnings {
            out += &format!("  WARN {w}\n");
        }
        for f in &self.failures {
            match f.known_red {
                Some(wp) => {
                    out += &format!("  FAIL {} (known red, {wp}): {}\n", f.criterion, f.detail)
                }
                None => out += &format!("  FAIL {}: {}\n", f.criterion, f.detail),
            }
        }
        out
    }
}

// ---------- the host probe (C8) ----------

/// CPU time from `/proc`, in the kernel's clock ticks (USER_HZ).
#[derive(Clone, Copy, Default)]
struct HostCpu {
    total: u64,
    steal: u64,
}

fn host_cpu() -> Option<HostCpu> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .filter_map(|f| f.parse().ok())
        .collect();
    // user nice system idle iowait irq softirq steal (guest time is inside user)
    let total = fields.iter().take(8).sum();
    Some(HostCpu {
        total,
        steal: fields.get(7).copied().unwrap_or(0),
    })
}

/// A process's user and system CPU time, in clock ticks.
fn process_cpu(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the name: state is field 3, utime 14 and stime 15.
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(utime + stime)
}

/// `pids` and every process descended from them, from `/proc` (VER-34).
fn with_descendants(pids: &[u32]) -> Vec<u32> {
    let mut parents: Vec<(u32, u32)> = Vec::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for entry in dir.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            if let Some(ppid) = parent_pid(pid) {
                parents.push((pid, ppid));
            }
        }
    }
    descendants(pids, &parents)
}

fn parent_pid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the name: state, then the parent's pid.
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// `roots` and every pid whose chain of parents in `parents` (pid, parent) reaches one.
fn descendants(roots: &[u32], parents: &[(u32, u32)]) -> Vec<u32> {
    let mut out: Vec<u32> = roots.to_vec();
    let mut at = 0;
    while at < out.len() {
        let parent = out[at];
        for &(pid, ppid) in parents {
            if ppid == parent && !out.contains(&pid) {
                out.push(pid);
            }
        }
        at += 1;
    }
    out
}

struct Probe {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Vec<u32>>>,
    cpu0: Option<HostCpu>,
    session0: BTreeMap<u32, u64>,
    session: BTreeMap<u32, u64>,
}

impl Probe {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("net_soak.probe".into())
            .spawn(move || {
                let mut overshoot_us = Vec::new();
                while !flag.load(Ordering::Relaxed) {
                    let at = Instant::now();
                    std::thread::sleep(Duration::from_millis(1));
                    let over = at.elapsed().saturating_sub(Duration::from_millis(1));
                    if overshoot_us.len() < 4_000_000 {
                        overshoot_us.push(u32::try_from(over.as_micros()).unwrap_or(u32::MAX));
                    }
                }
                overshoot_us
            })
            .ok();
        Self {
            stop,
            thread,
            cpu0: host_cpu(),
            session0: BTreeMap::new(),
            session: BTreeMap::new(),
        }
    }

    /// Samples the session's processes' CPU time: their first and latest readings are kept.
    /// A browser client's gateway and Chromium are the web child's descendants (VER-34), so
    /// every descendant of the session's processes is sampled too.
    fn sample(&mut self, pids: &[u32]) {
        for pid in with_descendants(pids) {
            if let Some(cpu) = process_cpu(pid) {
                self.session0.entry(pid).or_insert(cpu);
                self.session.insert(pid, cpu);
            }
        }
    }

    fn finish(mut self, rule: HostRule) -> HostProbe {
        self.sample(&[std::process::id()]);
        self.stop.store(true, Ordering::Relaxed);
        let mut samples = self
            .thread
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_default();
        samples.sort_unstable();
        let pick = |p: usize| {
            if samples.is_empty() {
                return 0.0;
            }
            let at = ((samples.len() * p).div_ceil(100)).clamp(1, samples.len()) - 1;
            f64::from(samples[at]) / 1000.0
        };
        let cpu1 = host_cpu();
        let (steal_pct, host_ticks) = match (self.cpu0, cpu1) {
            (Some(a), Some(b)) if b.total > a.total => (
                Some((b.steal - a.steal) as f64 * 100.0 / (b.total - a.total) as f64),
                Some(b.total - a.total),
            ),
            _ => (None, None),
        };
        let used: u64 = self
            .session
            .iter()
            .map(|(pid, now)| now.saturating_sub(self.session0.get(pid).copied().unwrap_or(*now)))
            .sum();
        let session_cpu_share = host_ticks.map(|t| used as f64 / t as f64);
        let mut probe = HostProbe {
            samples: samples.len(),
            overshoot_p99_ms: pick(99),
            overshoot_max_ms: samples.last().map_or(0.0, |&v| f64::from(v) / 1000.0),
            steal_pct,
            session_cpu_share,
            host_cpus: std::thread::available_parallelism().map_or(1, |n| n.get()),
            rule: Some(rule),
            overloaded: false,
        };
        probe.overloaded = probe.overshoot_p99_ms > rule.probe_p99_ms
            || probe.overshoot_max_ms > rule.probe_max_ms
            || steal_pct.is_some_and(|s| s > rule.steal_pct);
        probe
    }
}

/// C8's rule: inconclusive when the host looked overloaded and the session's own processes used
/// less than the share of the host's CPU; a session that caused the load is judged.
pub fn host_verdict(probe: &HostProbe) -> Option<String> {
    let rule = probe.rule?;
    if !probe.overloaded {
        return None;
    }
    let share = probe.session_cpu_share?;
    (share < rule.session_cpu_share).then(|| {
        format!(
            "overloaded: probe overshoot p99 {:.2} ms (limit {:.2}), max {:.2} ms (limit {:.2}), steal {:?}% (limit {:.1}), while the session used {:.0}% of the host's CPU (under {:.0}%)",
            probe.overshoot_p99_ms,
            rule.probe_p99_ms,
            probe.overshoot_max_ms,
            rule.probe_max_ms,
            probe.steal_pct,
            rule.steal_pct,
            share * 100.0,
            rule.session_cpu_share * 100.0
        )
    })
}

// ---------- the flooder (C19) ----------

struct Flooder {
    stop: Arc<AtomicBool>,
    sent: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<f64>>,
    flood: Flood,
}

impl Flooder {
    /// Starts sending to `server`, which must be on 127.0.0.1.
    fn start(flood: Flood, server: SocketAddr) -> Result<Self, String> {
        flood.check()?;
        if server.ip() != std::net::IpAddr::V4(Ipv4Addr::LOCALHOST) {
            return Err("the flooder sends to its own session's server on 127.0.0.1 only".into());
        }
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let sent = Arc::new(AtomicU64::new(0));
        let (flag, count) = (Arc::clone(&stop), Arc::clone(&sent));
        let thread = std::thread::Builder::new()
            .name("net_soak.flood".into())
            .spawn(move || {
                let payload = vec![0xA5u8; flood.payload_bytes];
                let began = Instant::now();
                let period = Duration::from_secs(1) / flood.rate_per_s;
                let mut n: u64 = 0;
                while !flag.load(Ordering::Relaxed)
                    && flood.max_datagrams.is_none_or(|max| n < max)
                    && flood
                        .max_s
                        .is_none_or(|s| began.elapsed() < Duration::from_secs(s))
                {
                    if socket.send_to(&payload, server).is_ok() {
                        n += 1;
                        count.store(n, Ordering::Relaxed);
                    }
                    // Pace by the schedule, so a slow send does not lower the rate for long.
                    let due =
                        period * u32::try_from(n.min(u64::from(u32::MAX))).unwrap_or(u32::MAX);
                    if let Some(wait) = due.checked_sub(began.elapsed()) {
                        std::thread::sleep(wait);
                    }
                }
                began.elapsed().as_secs_f64()
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            sent,
            thread: Some(thread),
            flood,
        })
    }

    fn finish(mut self) -> FloodRow {
        self.stop.store(true, Ordering::Relaxed);
        let seconds = self
            .thread
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or(0.0);
        FloodRow {
            rate_per_s: self.flood.rate_per_s,
            payload_bytes: self.flood.payload_bytes,
            sent: self.sent.load(Ordering::Relaxed),
            seconds,
        }
    }
}

impl Drop for Flooder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ---------- detectors, on the server's rows ----------

struct Detectors {
    per_player: Vec<Vec<Box<dyn Detector>>>,
    found: Vec<String>,
}

impl Detectors {
    fn new(players: usize) -> Self {
        let settings = BotSettings::default();
        let hz = soak_hz();
        Self {
            per_player: (0..players)
                .map(|_| {
                    vec![
                        Box::new(SoftLockDetector::new(&settings, hz)) as Box<dyn Detector>,
                        Box::new(StuckDetector::new(&settings, hz)),
                        Box::new(FallThroughDetector::new(&settings)),
                        Box::new(OutOfBoundsDetector::new(&settings, hz)),
                    ]
                })
                .collect(),
            found: Vec::new(),
        }
    }

    /// One server tick's row: `script_start` is the scripts' common start, `begin` the server's
    /// first measured tick.
    fn observe(&mut self, row: &ObsRow, script_start: u64, begin: u64) {
        let feet: Vec<[f64; 3]> = row
            .feet_mm
            .iter()
            .map(|p| p.map(|v| v as f64 / 1000.0))
            .collect();
        let frame = row.tick.saturating_sub(begin);
        for (i, &p) in feet.iter().enumerate().take(self.per_player.len()) {
            let buttons: &[&str] = row
                .tick
                .checked_sub(script_start)
                .map_or(&[], |t| soak::script(i, t));
            let on_ground = p[1] < 0.05;
            let in_bounds = (YARD_X.0 - 1.0..=YARD_X.1 + 1.0).contains(&p[0])
                && (YARD_Z.0 - 1.0..=YARD_Z.1 + 1.0).contains(&p[2]);
            let reachable = feet.get(i ^ 1).map(|o| in_bounds && distance(p, *o) < 40.0);
            let obs = DetectorObservation {
                bot: BotObservation {
                    player: i as u8,
                    pose: WorldPos(DVec3::new(p[0], p[1], p[2])),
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
                idle_intended: !soak::moves(buttons),
                falling: !on_ground,
                ground_height: Some(0.0),
                kill_z: -10.0,
                in_bounds,
                bodies: Vec::new(),
                tick_ms: 0.0,
                tick_budget_ms: 1000.0 / f64::from(soak_hz()),
                tick_hz: soak_hz(),
            };
            for d in &mut self.per_player[i] {
                if let Some(finding) = d.observe(&obs, frame)
                    && self.found.len() < 16
                {
                    self.found.push(format!(
                        "{}: {} (server tick {})",
                        d.name(),
                        finding.message,
                        row.tick
                    ));
                }
            }
        }
    }
}

fn soak_hz() -> u32 {
    euc_gameplay_net::harness::HZ
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn percentile<T: Copy + Default + Ord>(sorted: &[T], p: usize) -> T {
    if sorted.is_empty() {
        return T::default();
    }
    sorted[((sorted.len() * p).div_ceil(100)).clamp(1, sorted.len()) - 1]
}

// ---------- the run ----------

/// What stops a run early: the driver's own stop flag (a signal) and its deadline (C16).
pub struct Stop<'a> {
    /// A signal asked the driver to stop: its name and number.
    pub requested: &'a dyn Fn() -> Option<(&'static str, i32)>,
    pub deadline: Instant,
}

/// The wall-clock instant `after` from now: a [`Stop`]'s deadline.
pub fn from_now(after: Duration) -> Instant {
    Instant::now() + after
}

impl Stop<'_> {
    fn why(&self) -> Option<String> {
        if let Some((signal, _)) = (self.requested)() {
            return Some(format!("{signal}: the session was closed"));
        }
        (Instant::now() >= self.deadline)
            .then(|| "the driver's own deadline passed (C16): the session was closed".into())
    }
}

fn feet_of(value: &Value) -> Vec<[f64; 3]> {
    value["feet"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    Some([
                        p.first()?.as_f64()?,
                        p.get(1)?.as_f64()?,
                        p.get(2)?.as_f64()?,
                    ])
                })
                .collect()
        })
        .unwrap_or_default()
}

fn read_records<T: euc_verify_scenes::Wire>(
    session: &mut UdpSession,
    side: Side,
    args: &Value,
) -> Result<T, String> {
    let (_, lines) = session
        .ask_records(side, "soak_records", args)
        .map_err(|e| e.to_string())?;
    records::from_lines::<T>(&lines).ok_or_else(|| format!("{}'s record did not read", side.name()))
}

/// What the run collected before it is assembled.
#[derive(Default)]
struct Collected {
    server: Option<ServerRecord>,
    clients: Vec<Option<ClientRecord>>,
    distances: Vec<f64>,
    settle_ticks: u64,
    status: Vec<Value>,
    /// Each browser client's `web_stats` answer (VER-34); `None` for a native client.
    web: Vec<Option<Value>>,
}

/// Runs the soak over UDP and judges it: `launcher` starts the children (`eucalyptus-session`
/// built from the same tree as this binary, L4), `stop` ends the run early. The session is closed
/// and every child killed and reaped on every return path.
pub fn run(
    config: &UdpSoakConfig,
    budgets: &SoakBudgets,
    rule: HostRule,
    launcher: &Launcher,
    stop: &Stop<'_>,
) -> UdpSoakReport {
    let wall = Instant::now();
    let n = config.clients;
    let mut report = UdpSoakReport {
        scene: SCENE,
        transport: "udp",
        deterministic: false,
        build: euc_verify_scenes::BUILD_IDENTITY.to_string(),
        config: Some(config.clone()),
        budgets: Some(budgets.clone()),
        convergence: Convergence {
            tolerance_m: END_STATE_M,
            ..Convergence::default()
        },
        ..UdpSoakReport::default()
    };
    let udp_config = UdpConfig {
        open_budget: Duration::from_secs(OPEN_BUDGET_S),
        call_wait: Duration::from_secs(30),
        memory_mb: CHILD_MEMORY_MB,
        wall_s: config.deadline().as_secs(),
    };
    let scene = UdpScene {
        scene: "soak".into(),
        clients: n,
        link: json!({
            "latency_ms": config.latency_ms,
            "jitter_ms": config.jitter_ms,
            "loss_pct": config.loss_pct,
        }),
        seed: config.seed,
        web: config.web.clone(),
    };
    if config.seconds > MAX_UDP_SECONDS {
        report.not_started = Some(format!(
            "a run over UDP is at most {MAX_UDP_SECONDS} s: each child keeps its lists for an hour"
        ));
        judge(&mut report);
        return report;
    }
    let mut probe = Probe::start();
    let mut session = match UdpSession::open_unless(launcher, &udp_config, &scene, &|| {
        (stop.requested)().is_some()
    }) {
        Ok(session) => session,
        Err(err) => {
            // A signal while the session was still starting: the run stopped early (MCP-45).
            if matches!(err, UdpError::Stopped) {
                report.stopped = stop.why();
                report.signal = (stop.requested)().map(|(_, n)| n);
            }
            if matches!(err, UdpError::Identity { .. }) {
                report.refused = Some(err.to_string());
            }
            report.not_started = Some(err.to_string());
            report.host = probe.finish(rule);
            report.wall_s = wall.elapsed().as_secs_f64();
            judge(&mut report);
            return report;
        }
    };
    let pids: Vec<u32> = std::iter::once(session.server_pid())
        .chain(session.client_pids())
        .chain(std::iter::once(std::process::id()))
        .collect();
    probe.sample(&pids);
    let mut flooder = None;
    if let Some(flood) = config.flood {
        match Flooder::start(flood, session.server_addr()) {
            Ok(f) => flooder = Some(f),
            Err(err) => report.not_started = Some(format!("the flooder did not start: {err}")),
        }
    }
    let mut collected = Collected::default();
    if report.not_started.is_none() {
        match measure(
            config,
            budgets,
            &mut session,
            &mut probe,
            &pids,
            stop,
            &mut report,
        ) {
            Ok(c) => collected = c,
            // A call that failed once a signal had come says the signal first (MCP-45).
            Err(why) => {
                report.stopped = Some(match stop.why() {
                    Some(asked) if asked != why => format!("{asked} ({why})"),
                    _ => why,
                });
            }
        }
    }
    if let Some(f) = flooder.take() {
        report.flood = Some(f.finish());
    }
    probe.sample(&pids);
    let gateway = session.stop_gateway();
    if let Some((_, log)) = &gateway {
        for line in log {
            eprintln!("gateway: {line}");
        }
        // Its log joins the transcripts the key check reads.
        if let Some(dir) = config
            .web
            .as_ref()
            .and_then(|w| w.launcher.transcripts.as_ref())
        {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join(GATEWAY_LOG), log.join("\n"));
        }
    }
    report.gateway = gateway.map(|(counters, _)| GatewayRow { counters });
    let key = session.key_check();
    drop(session);
    report.host = probe.finish(rule);
    assemble(&mut report, collected, n);
    report.key = transcripts_row(config.web.as_ref(), n, &key);
    if let Some(k) = &mut report.key {
        k.step_log = step_log_row(config.step_log.as_deref(), &key);
    }
    if report.key.is_some() {
        let text = serde_json::to_vec(&report).unwrap_or_default();
        if let Some(k) = &mut report.key {
            k.report_holds_key = key.holds(&text);
        }
    }
    report.wall_s = wall.elapsed().as_secs_f64();
    report.signal = (stop.requested)().map(|(_, n)| n);
    report.inconclusive = host_verdict(&report.host);
    judge(&mut report);
    report
}

/// The measured run, the stand-still and the records.
#[allow(clippy::too_many_lines)]
fn measure(
    config: &UdpSoakConfig,
    budgets: &SoakBudgets,
    session: &mut UdpSession,
    probe: &mut Probe,
    pids: &[u32],
    stop: &Stop<'_>,
    report: &mut UdpSoakReport,
) -> Result<Collected, String> {
    let n = config.clients;
    let err = |e: UdpError| e.to_string();
    let begun = session
        .ask(Side::Server, "soak_begin", &json!({}))
        .map_err(err)?;
    let begin_tick = begun["server_tick"].as_u64().unwrap_or(0);
    let script_start = begin_tick + START_LEAD_TICKS;
    for (i, answer) in session
        .ask_clients(
            "soak_begin",
            &json!({ "script_start": script_start, "snap_m": budgets.snap_m }),
        )
        .into_iter()
        .enumerate()
    {
        answer.map_err(|e| format!("client {i} did not begin: {e}"))?;
    }
    let mut detectors = Detectors::new(n);
    let measured_from = Instant::now();
    let run_for = Duration::from_secs(config.seconds);
    let mut rss_peak = 0u64;
    let mut last_poll = Instant::now();
    let mut stopped = None;
    while measured_from.elapsed() < run_for {
        if let Some(why) = stop.why() {
            stopped = Some(why);
            break;
        }
        if let Some(why) = session.ended() {
            stopped = Some(format!("a side of the session ended: {why}"));
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        if last_poll.elapsed() >= Duration::from_secs(1) {
            last_poll = Instant::now();
            let (_, lines) = session
                .ask_records(Side::Server, "soak_obs", &json!({}))
                .map_err(err)?;
            let rows = records::obs_from_lines(&lines)
                .ok_or("the server's detector rows did not read (#465 F4d)")?;
            for row in rows {
                detectors.observe(&row, script_start, begin_tick);
            }
            // Every process this run started, with each browser client's Chromium, its
            // services and the shared gateway (#1044 review C7); not net-soak itself.
            let me = std::process::id();
            let rss: u64 = with_descendants(&[me])
                .into_iter()
                .filter(|&pid| pid != me)
                .filter_map(resident_mb)
                .sum();
            rss_peak = rss_peak.max(rss);
            probe.sample(pids);
        }
    }
    report.children_peak_rss_mb = rss_peak;
    if let Some(why) = stopped {
        return Err(why);
    }
    // The window ends on every side before anyone stands still.
    session
        .ask(Side::Server, "soak_end", &json!({}))
        .map_err(err)?;
    for answer in session.ask_clients("soak_end", &json!({})) {
        answer.map_err(err)?;
    }
    let (_, lines) = session
        .ask_records(Side::Server, "soak_obs", &json!({}))
        .map_err(err)?;
    let rows = records::obs_from_lines(&lines)
        .ok_or("the server's detector rows did not read (#465 F4d)")?;
    for row in rows {
        detectors.observe(&row, script_start, begin_tick);
    }
    report.detectors = detectors.found;
    session
        .ask(Side::Server, "soak_idle", &json!({ "idle": true }))
        .map_err(err)?;
    for answer in session.ask_clients("soak_idle", &json!({ "idle": true })) {
        answer.map_err(err)?;
    }
    // The stand-still: SETTLE_TICKS, then 30 more at a time while some copy is out (C9).
    let mut collected = Collected {
        clients: vec![None; n],
        ..Collected::default()
    };
    let mut settle = SETTLE_TICKS;
    session
        .ask(
            Side::Server,
            "wait",
            &json!({ "ticks": settle, "budget_s": 60 }),
        )
        .map_err(err)?;
    loop {
        if let Some(why) = stop.why() {
            return Err(why);
        }
        let server = feet_of(
            &session
                .ask(Side::Server, "soak_feet", &json!({}))
                .map_err(err)?,
        );
        collected.distances = session
            .ask_clients("soak_feet", &json!({}))
            .into_iter()
            .map(|a| {
                a.map_or(f64::INFINITY, |v| {
                    records::end_distance(&server, &feet_of(&v))
                })
            })
            .collect();
        let out = collected.distances.iter().any(|&d| d > END_STATE_M);
        if !out || settle >= MAX_SETTLE_TICKS {
            break;
        }
        settle += SETTLE_STEP_TICKS;
        session
            .ask(
                Side::Server,
                "wait",
                &json!({ "ticks": SETTLE_STEP_TICKS, "budget_s": 30 }),
            )
            .map_err(err)?;
    }
    collected.settle_ticks = settle;
    // The records: the server's first, then each client's with the server's verdicts for it.
    let server: ServerRecord = read_records(session, Side::Server, &json!({}))?;
    for i in 0..n {
        let row = server.clients.get(i).cloned().unwrap_or_default();
        let args = json!({
            "verdicts": euc_verify_scenes::Wire::to_json(&row.verdicts),
            "synthesized_at": euc_verify_scenes::Wire::to_json(&row.synthesized_at),
        });
        collected.clients[i] = Some(read_records(session, Side::Client(i), &args)?);
    }
    collected.server = Some(server);
    collected.status = std::iter::once(session.ask(Side::Server, "status", &json!({})))
        .chain(session.ask_clients("status", &json!({})))
        .map(|a| a.unwrap_or_default())
        .collect();
    // Last, as it stops each browser client's gateway: the page's and the gateway's numbers.
    collected.web = (0..n)
        .map(|i| {
            session
                .is_web(i)
                .then(|| session.ask(Side::Client(i), "web_stats", &json!({})).ok())
                .flatten()
        })
        .collect();
    Ok(collected)
}

/// Pairs the records into the report's rows.
fn assemble(report: &mut UdpSoakReport, collected: Collected, n: usize) {
    report.convergence.settle_ticks = collected.settle_ticks;
    let Some(server) = collected.server else {
        return;
    };
    report.server_ticks = server.ticks;
    let start = server.windows.len().saturating_sub(SECOND_ROWS);
    report.windows = server.windows[start..]
        .iter()
        .map(|w| UdpWindow {
            window: w.window,
            down_max_bytes: w.down_max_bytes,
            down_mean_bytes: w.down_mean_bytes,
        })
        .collect();
    report.anticheat = UdpAntiCheat {
        validator_names: server.anticheat.validators.clone(),
        serious_by_kind: server.anticheat.serious_by_kind.clone(),
        info: server.anticheat.info,
        review: server.anticheat.review,
        restrict: server.anticheat.restrict,
        cases: server.anticheat.cases,
        first: server.anticheat.first.clone(),
    };
    report.obs_dropped_ticks = server.obs_dropped_ticks;
    report.relay = server.relay.clone();
    report.server_tick_p99_us = server.tick_time.p99_us;
    if let Some(status) = collected.status.first() {
        report.server_late_ticks = status["late_ticks"].as_u64().unwrap_or(0);
        report.server_skipped_ticks = status["skipped_ticks"].as_u64().unwrap_or(0);
    }
    let flooded = report.flood.is_some();
    // On Linux the gate host always counts kernel drops: a count that is missing there fails
    // the row rather than turning it off (#465 F4e).
    let counts_drops = cfg!(target_os = "linux");
    report.kernel_drops = server.socket.as_ref().map_or_else(
        || KernelDrops {
            judged: !flooded && counts_drops,
            flooded,
            note: "the server's socket gave no socket info",
            ..KernelDrops::default()
        },
        |s| KernelDrops {
            backend: s.backend.clone(),
            io_threads: s.io_threads,
            recv_buffer_granted: s.recv_buffer_granted,
            total: s.os_dropped,
            per_thread: s.os_dropped_per_thread.clone(),
            judged: !flooded && (s.os_dropped.is_some() || counts_drops),
            flooded,
            refused: (&s.refused).into(),
            note: if flooded {
                "a flooder ran: reported, not judged (C11)"
            } else if s.os_dropped.is_none() && counts_drops {
                "the server's socket gave no kernel drop count on Linux: judged as a failure"
            } else if s.os_dropped.is_none() {
                "this platform does not count kernel drops: not judged"
            } else {
                "judged at 0 with no flooder (C11); never counted as conditioner loss"
            },
        },
    );
    let seconds = server.ticks as f64 / f64::from(soak_hz());
    let per_s = |bytes: u64| {
        if seconds > 0.0 {
            bytes as f64 / seconds
        } else {
            0.0
        }
    };
    let mut confirmed: Vec<u64> = Vec::new();
    let mut unconfirmed = 0u64;
    let mut corrected = Vec::new();
    let mut unfired = UdpUnfired {
        strict_judged: true,
        ..UdpUnfired::default()
    };
    for i in 0..n {
        let s = server.clients.get(i).cloned().unwrap_or_default();
        let c = collected
            .clients
            .get(i)
            .cloned()
            .flatten()
            .unwrap_or_default();
        let own_seconds = c.ticks as f64 / f64::from(soak_hz());
        let digests = compare_digests(&s.digests, &c.digests);
        let mut row = UdpClientRow {
            client: i,
            ticks: c.ticks,
            unstable_ticks: c.unstable_ticks,
            resyncs: c.resyncs,
            rtt_ms: c.rtt_ms,
            down_packets: s.down_packets,
            down_loss_pct: if s.down_packets > 0 {
                s.down_lost as f64 * 100.0 / s.down_packets as f64
            } else {
                0.0
            },
            down_avg_bytes_per_s: per_s(s.down_bytes),
            down_peak_window_bytes: s.down_peak_window_bytes,
            down_peak_wall_second_bytes: s.down_peak_wall_second_bytes,
            down_wire_avg_bytes_per_s: per_s(s.down_wire_bytes),
            relevant_entities: s.relevant_entities,
            snapshot_bytes_per_s: s.snapshot_bytes_per_s,
            up_avg_bytes_per_s: if own_seconds > 0.0 {
                c.up_wire_bytes as f64 / own_seconds
            } else {
                0.0
            },
            rollbacks: c.rollbacks,
            resimulated_ticks: c.resimulated_ticks,
            corrections: c.corrections,
            visible_snaps: c.visible_snaps,
            max_correction_m: c.max_correction_m,
            max_drawn_snap_m: c.max_drawn_snap_m,
            interp_frames: c.interp_frames,
            interp_starved_frames: c.interp_starved_frames,
            server_inputs_synthesized: s.inputs_synthesized,
            server_inputs_late: s.inputs_late,
            os_dropped: c.os_dropped,
            end_distance_m: collected.distances.get(i).copied().unwrap_or(f64::INFINITY),
            travel_m: s.travel_m,
            turn_rad: s.turn_rad,
            pushed: s.pushed,
            prediction: c.prediction.clone(),
            digests,
            browser: report
                .config
                .as_ref()
                .is_some_and(|config| i + config.web_clients >= n),
            link: LinkRow::of(&c, &s),
            web: collected
                .web
                .get(i)
                .cloned()
                .flatten()
                .map(|w| WebRow::of(&w)),
            ..UdpClientRow::default()
        };
        if let Some(status) = collected.status.get(i + 1) {
            row.late_ticks = status["late_ticks"].as_u64().unwrap_or(0);
            row.skipped_ticks = status["skipped_ticks"].as_u64().unwrap_or(0);
        }
        tally_shots(&mut row, &c.shots);
        unconfirmed += row.unconfirmed;
        confirmed.extend(c.shots.iter().filter_map(|shot| shot.confirmed));
        let shots: Vec<crate::shot_path::ClientShot> = c
            .shots
            .iter()
            .map(|shot| crate::shot_path::ClientShot {
                seq: shot.seq,
                tick: shot.tick,
                // The confirm stands for the verdict reaching the client (NETC-50).
                outcome: match (shot.judged, shot.confirmed) {
                    (true, Some(_)) => crate::shot_path::ShotOutcome::Heard,
                    (true, None) => crate::shot_path::ShotOutcome::VerdictLate,
                    (false, _) => crate::shot_path::ShotOutcome::NoVerdict,
                },
            })
            .collect();
        let mut paths = crate::shot_path::grade(
            i,
            &shots,
            &s.path,
            &c.sends,
            records::VERDICT_GIVE_UP,
            report
                .config
                .as_ref()
                .map(|c| (f64::from(c.rtt_ms()) * 500.0) as u64),
        );
        report.shot_paths.merge(&paths);
        paths.listed.clear();
        row.shot_paths = paths;
        unfired.shots += row.shots;
        unfired.unfired += row.shots_unfired;
        unfired.unexplained += row.shots_unfired_unexplained;
        corrected.extend(c.corrected_m.iter().map(|m| (m * 1000.0) as u32));
        report.clients.push(row);
    }
    unfired.explained = unfired.unfired - unfired.unexplained;
    report.unfired_shots = unfired;
    confirmed.sort_unstable();
    report.confirm_ticks = UdpConfirmTicks {
        p50: percentile(&confirmed, 50),
        p99: percentile(&confirmed, 99),
        max: confirmed.last().copied().unwrap_or(0),
        samples: confirmed.len(),
        unconfirmed,
        judged: false,
        note: "NETC-32's hit confirms: the ticks reported on UDP (C10), a judged shot with no confirm fails",
    };
    corrected.sort_unstable();
    report.correction_p99_m = percentile(&corrected, 99) as f32 / 1000.0;
    report.convergence.mismatched = collected
        .distances
        .iter()
        .enumerate()
        .filter(|(_, d)| **d > END_STATE_M)
        .map(|(i, d)| (i, *d))
        .collect();
    report.convergence.max_distance_m = collected.distances.iter().copied().fold(0.0, f64::max);
}

/// Why client `c`'s digests fail "same state" (VER-34): a mismatch, or coverage under
/// [`DIGEST_COVERAGE_PCT`], or no digest sampled at all.
pub fn digest_fault(c: usize, row: &DigestRow) -> Option<String> {
    if row.mismatches > 0 {
        let listed: Vec<String> = row
            .first_mismatches
            .iter()
            .map(|(tick, server, client)| {
                format!("tick {tick} ({server} entities on the server, {client} on the client)")
            })
            .collect();
        return Some(format!(
            "client {c}'s snapshot digests differ from the server's on {} of {} compared: {}",
            row.mismatches,
            row.compared,
            listed.join(", ")
        ));
    }
    if row.server == 0 {
        return Some(format!(
            "the server sampled no snapshot digest for client {c}"
        ));
    }
    if row.coverage_pct < DIGEST_COVERAGE_PCT {
        return Some(format!(
            "client {c} holds {} of the {} digests the server sampled for it ({:.1}%, under {DIGEST_COVERAGE_PCT}%; {} incomplete, from missing baselines)",
            row.compared, row.server, row.coverage_pct, row.incomplete
        ));
    }
    None
}

/// Counts one client's paired shots into its row: a shot the server judged (and of those, one
/// with no confirm), and one it never fired, apart.
pub fn tally_shots(row: &mut UdpClientRow, shots: &[records::ShotRow]) {
    for shot in shots {
        row.shots += 1;
        if shot.judged {
            row.judged += 1;
            // A shot the server judged with no confirm by the end.
            row.unconfirmed += u64::from(shot.confirmed.is_none());
        } else {
            row.shots_unfired += 1;
            if !shot.explained {
                row.shots_unfired_unexplained += 1;
            }
        }
    }
}

/// Fills `report.failures` and `report.passed` (C9 to C13). Every message names the seed.
#[allow(clippy::too_many_lines)]
pub fn judge(report: &mut UdpSoakReport) {
    let config = report
        .config
        .clone()
        .unwrap_or_else(|| UdpSoakConfig::gate(0, 0, 0));
    let b = report.budgets.clone();
    let seed = config.seed;
    let mut failures = Vec::new();
    let mut fail = |criterion: &'static str, detail: String, known_red: Option<&'static str>| {
        failures.push(UdpFailure {
            criterion,
            detail: format!("{detail} (seed {seed})"),
            known_red,
        });
    };
    if let Some(why) = &report.not_started {
        fail("stability", format!("the run never started: {why}"), None);
    }
    if let Some(why) = &report.stopped {
        fail("stability", format!("the run stopped early: {why}"), None);
    }
    let rtt = f64::from(config.rtt_ms());
    let loss = f64::from(config.loss_pct);
    for r in &report.clients {
        let c = r.client;
        if r.unstable_ticks > 0 || r.resyncs > 0 {
            fail(
                "stability",
                format!(
                    "client {c} was not connected, synced and predicting its pawn on {} ticks, with {} resyncs",
                    r.unstable_ticks, r.resyncs
                ),
                None,
            );
        }
        if let Some(why) = r.prediction.fault(c) {
            fail("prediction", why, None);
        }
        if let Some(why) = digest_fault(c, &r.digests) {
            fail("same_state", why, None);
        } else if report.not_started.is_none()
            && let Some(why) = digest_floor_fault(
                c,
                &r.digests,
                digest_ticks_expected(config.seconds, u64::from(soak_hz())),
            )
        {
            fail("same_state", why, None);
        }
        if f64::from(r.rtt_ms) < rtt - 5.0 || f64::from(r.rtt_ms) > rtt + 50.0 {
            fail(
                "link",
                format!(
                    "client {c} measured a {:.1} ms round trip on a {rtt} ms link",
                    r.rtt_ms
                ),
                None,
            );
        }
        let expected_lost = r.down_packets as f64 * loss / 100.0;
        if expected_lost >= 10.0 && (r.down_loss_pct < loss / 4.0 || r.down_loss_pct > loss * 3.0) {
            fail(
                "link",
                format!(
                    "client {c} lost {:.2}% of its packets on a {loss}% link",
                    r.down_loss_pct
                ),
                None,
            );
        }
        if let Some(b) = &b {
            if r.down_avg_bytes_per_s > b.down_avg_bytes_per_s {
                fail(
                    "bandwidth",
                    format!(
                        "client {c} averaged {:.0} B/s down, over {:.0}",
                        r.down_avg_bytes_per_s, b.down_avg_bytes_per_s
                    ),
                    None,
                );
            }
            if r.down_peak_window_bytes as f64 > b.down_peak_bytes_per_s {
                fail(
                    "bandwidth",
                    format!(
                        "client {c} was sent {} B in one 60-tick window, over {:.0}",
                        r.down_peak_window_bytes, b.down_peak_bytes_per_s
                    ),
                    None,
                );
            }
            if f64::from(r.max_correction_m) > b.snap_distance_m {
                fail(
                    "corrections",
                    format!(
                        "client {c} was corrected by {:.2} m, past the {:.2} m snap distance",
                        r.max_correction_m, b.snap_distance_m
                    ),
                    None,
                );
            }
        }
    }
    let total = |f: &dyn Fn(&UdpClientRow) -> u64| report.clients.iter().map(f).sum::<u64>();
    let (corrections, snaps) = (total(&|r| r.corrections), total(&|r| r.visible_snaps));
    if let Some(b) = &b
        && corrections > 0
        && snaps as f64 > corrections as f64 * b.snap_share
    {
        fail(
            "corrections",
            format!(
                "{snaps} of {corrections} corrections jumped more than {:.0} cm on screen, over {:.1}%",
                b.snap_m * 100.0,
                b.snap_share * 100.0
            ),
            None,
        );
    }
    let started = report.not_started.is_none() && report.stopped.is_none();
    if started {
        // Floors, so a run that did not happen cannot pass (#465 F4a to F4c).
        let floor = (config.seconds * u64::from(soak_hz())) * 9 / 10;
        if report.server_ticks < floor {
            fail(
                "stability",
                format!(
                    "the server ran {} ticks in {} s, under the floor of {floor}",
                    report.server_ticks, config.seconds
                ),
                None,
            );
        }
        if report.clients.len() != config.clients {
            fail(
                "stability",
                format!(
                    "{} of {} clients have a row",
                    report.clients.len(),
                    config.clients
                ),
                None,
            );
        }
        for r in &report.clients {
            if r.ticks < report.server_ticks * 9 / 10 {
                fail(
                    "stability",
                    format!(
                        "client {} ran {} ticks of the server's {}, under 90%",
                        r.client, r.ticks, report.server_ticks
                    ),
                    None,
                );
            }
            if r.shots == 0 {
                fail(
                    "stability",
                    format!("client {} never fired", r.client),
                    None,
                );
            }
        }
    }
    if started && !report.clients.is_empty() {
        let u = &report.unfired_shots;
        let judged = total(&|r| r.judged);
        if u.shots == 0 {
            fail("hit_verdicts", "nobody fired".into(), None);
        } else if judged + u.unfired != u.shots {
            fail(
                "hit_verdicts",
                format!(
                    "the shot counts do not add up: {judged} judged and {} unfired of {} shots",
                    u.unfired, u.shots
                ),
                None,
            );
        }
        // NETC-32: a shot the server judged whose hit confirm never reached its client.
        let unconfirmed = report.confirm_ticks.unconfirmed;
        if unconfirmed > 0 {
            fail(
                "hit_verdicts",
                format!(
                    "{unconfirmed} shots the server judged had no hit confirm reach their client"
                ),
                None,
            );
        }
        if u.unexplained > 0 {
            fail(
                "unfired_shots",
                format!(
                    "{} shots had no verdict with no late input beside them",
                    u.unexplained
                ),
                KNOWN_RED_UNFIRED,
            );
        }
        if u.strict_judged
            && u.unfired > 0
            && let Some(why) = report.shot_paths.late_claim_failure(u.unfired, false)
        {
            // The late-claim bar (NETC-25 PR 2, L14): phantoms are NETC-39's, reported.
            fail(
                "unfired_shots",
                format!(
                    "{} of {} shots had no verdict from the server: {why}",
                    u.unfired, u.shots
                ),
                KNOWN_RED_UNFIRED,
            );
        }
        let least = |f: &dyn Fn(&UdpClientRow) -> f64| {
            report.clients.iter().map(f).fold(f64::INFINITY, f64::min)
        };
        let travel = least(&|r| r.travel_m);
        let turn = least(&|r| f64::from(r.turn_rad));
        let pushed = report.clients.iter().filter(|r| r.pushed).count();
        if travel < 1.0 || turn < 0.1 || pushed == 0 {
            fail(
                "playing",
                format!(
                    "the players did not play: least travel {travel:.2} m, least turn {turn:.2} rad, {pushed} pushed another"
                ),
                None,
            );
        }
        let missing: Vec<&str> = ENGINE_VALIDATORS
            .iter()
            .copied()
            .filter(|name| !report.anticheat.validator_names.iter().any(|v| v == name))
            .collect();
        if !missing.is_empty() {
            fail(
                "anticheat",
                format!("the server did not run the engine validators {missing:?}"),
                None,
            );
        }
        for (client, d) in &report.convergence.mismatched {
            fail(
                "convergence",
                format!(
                    "client {client}'s players were {d:.3} m from the server's after {} settle ticks",
                    report.convergence.settle_ticks
                ),
                None,
            );
        }
        let k = &report.kernel_drops;
        match k.total {
            Some(n) if k.judged && n > 0 => fail(
                "kernel_drops",
                format!(
                    "the server's socket dropped {n} datagrams in the kernel ({:?} by IO thread) with no flooder",
                    k.per_thread
                ),
                None,
            ),
            None if k.judged => fail(
                "kernel_drops",
                "the server's socket gave no kernel drop count where one is required (#465 F4e)"
                    .into(),
                None,
            ),
            _ => {}
        }
        if report.obs_dropped_ticks > 0 {
            fail(
                "detectors",
                format!(
                    "{} server ticks of detector rows were dropped before the host read them",
                    report.obs_dropped_ticks
                ),
                None,
            );
        }
    }
    let a = &report.anticheat;
    if a.review + a.restrict > 0 || a.cases > 0 {
        // Every finding fails, Movement Review included: PHYS-25's mover (PR B) took that row
        // off its known-red label (C13).
        fail(
            "anticheat",
            format!(
                "{} Review and {} Restrict findings about clients, {} cases: {:?}",
                a.review, a.restrict, a.cases, a.first
            ),
            None,
        );
    }
    for found in &report.detectors {
        fail("detectors", found.clone(), None);
    }
    for (criterion, why) in browser_faults(report) {
        fail(criterion, why, None);
    }
    report.warnings = browser_warnings(report);
    report.passed = failures.is_empty();
    report.failures = failures;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VER-34's exact row: a mismatch fails naming the client, the tick and the entity counts;
    /// coverage under 90% fails; none sampled fails; a clean pairing passes.
    #[test]
    fn browser_rows_fail_on_added_loss_a_slow_round_trip_drops_and_relay_faults() {
        let link = |p50, p95, up, down| LinkRow {
            rtt_samples: 100,
            rtt_p50_ms: p50,
            rtt_p95_ms: p95,
            added_up_loss_pct: up,
            added_down_loss_pct: down,
            up_counts: [10_000, 50, 50],
            down_counts: [10_000, 50, 50],
        };
        let clean = WebRow {
            inbox_dropped: Some(0),
            signin_ok: Some(true),
            cors_refused: Some(true),
            ..WebRow::default()
        };
        let row = |client, browser, link: LinkRow, web: Option<WebRow>| UdpClientRow {
            client,
            browser,
            link,
            web,
            ..UdpClientRow::default()
        };
        let gateway = |dropped: u64, shed: u64| {
            Some(GatewayRow {
                counters: Some(BTreeMap::from([
                    ("datagrams_dropped".to_string(), dropped),
                    ("datagrams_shed".to_string(), shed),
                ])),
            })
        };
        let shared = gateway(0, 0);
        let report = |browser: UdpClientRow| UdpSoakReport {
            gateway: shared.clone(),
            clients: vec![
                row(1, false, link(115.0, 130.0, 0.1, 0.2), None),
                row(2, false, link(122.0, 140.0, 0.3, 0.1), None),
                browser,
            ],
            ..UdpSoakReport::default()
        };
        let names = |r: &UdpSoakReport| -> Vec<&'static str> {
            browser_faults(r).into_iter().map(|(n, _)| n).collect()
        };
        // Within the slack of the native clients' largest: passes.
        let good = report(row(
            3,
            true,
            link(138.0, 173.0, 0.35, 0.25),
            Some(clean.clone()),
        ));
        assert!(
            browser_faults(&good).is_empty(),
            "{:?}",
            browser_faults(&good)
        );
        // No browser clients: nothing to judge.
        let mut natives = good.clone();
        natives.clients.pop();
        assert!(browser_faults(&natives).is_empty());

        let lossy = report(row(
            3,
            true,
            link(119.0, 130.0, 0.9, 0.2),
            Some(clean.clone()),
        ));
        let faults = browser_faults(&lossy);
        assert_eq!(names(&lossy), ["browser_loss"]);
        // 0.6 up passed under VER-34's provisional 0.5 points; VER-61's 0.1 fails it.
        let moved = report(row(
            3,
            true,
            link(119.0, 130.0, 0.6, 0.2),
            Some(clean.clone()),
        ));
        assert_eq!(names(&moved), ["browser_loss"]);
        assert!(
            faults[0].1.contains("client 3") && faults[0].1.contains("up"),
            "{faults:?}"
        );

        let slow = report(row(
            3,
            true,
            link(140.0, 175.0, 0.1, 0.1),
            Some(clean.clone()),
        ));
        assert_eq!(names(&slow), ["browser_rtt", "browser_rtt"]);

        let mut dropped = good.clone();
        dropped.gateway = gateway(2, 0);
        assert_eq!(names(&dropped), ["browser_loss"]);
        let mut shed = good.clone();
        shed.gateway = gateway(0, 3);
        assert_eq!(names(&shed), ["browser_loss"]);
        assert!(browser_faults(&shed)[0].1.contains("shed"));
        let mut unsaid = good.clone();
        unsaid.gateway = Some(GatewayRow { counters: None });
        // Neither its drops nor its sheds are known.
        assert_eq!(names(&unsaid), ["browser_loss", "browser_loss"]);
        let silent = report(row(3, true, link(119.0, 130.0, 0.1, 0.1), None));
        assert_eq!(names(&silent), ["browser_loss"]);

        // The sign-in, read from the child's answer.
        let stats = json!({
            "signin": { "ok": true, "name": "web-soak-3", "profile_name": "web-soak-3" },
            "cors": { "ok": false, "error": "transport: fetch failed" },
        });
        let read = WebRow::of(&stats);
        assert_eq!(
            (read.signin_ok, read.cors_refused),
            (Some(true), Some(true))
        );
        let mut open_cors = stats.clone();
        open_cors["cors"] =
            json!({ "ok": true, "name": "web-soak-3", "profile_name": "web-soak-3" });
        assert_eq!(WebRow::of(&open_cors).cors_refused, Some(false));
        let mut no_signin = stats.clone();
        no_signin["signin"] = json!({ "ok": false, "error": "transport: fetch failed" });
        let unsigned = report(row(
            3,
            true,
            link(119.0, 130.0, 0.1, 0.1),
            Some(WebRow::of(&no_signin)),
        ));
        let faults = browser_faults(&unsigned);
        assert!(
            faults
                .iter()
                .any(|(n, w)| *n == "signin" && w.contains("sign-in")),
            "{faults:?}"
        );
        assert_eq!(WebRow::of(&json!({})).signin_ok, None);

        // The key: a missing transcript, a transcript holding it, the report holding it.
        let mut keyed = good.clone();
        keyed.key = Some(KeyRow {
            transcripts: vec![TranscriptRow {
                client: 3,
                bytes: 900,
                holds_key: false,
            }],
            gateway_log_holds_key: false,
            step_log: Some(StepLogRow {
                bytes: 4000,
                holds_key: false,
            }),
            report_holds_key: false,
        });
        assert!(browser_faults(&keyed).is_empty());
        for (bytes, holds, in_report) in [(0, false, false), (900, true, false), (900, false, true)]
        {
            let mut bad = keyed.clone();
            bad.key = Some(KeyRow {
                transcripts: vec![TranscriptRow {
                    client: 3,
                    bytes,
                    holds_key: holds,
                }],
                gateway_log_holds_key: false,
                step_log: Some(StepLogRow {
                    bytes: 4000,
                    holds_key: false,
                }),
                report_holds_key: in_report,
            });
            assert_eq!(names(&bad), ["key"]);
        }
        // The step log: not given, empty, or holding the key.
        for log in [
            None,
            Some(StepLogRow {
                bytes: 0,
                holds_key: false,
            }),
            Some(StepLogRow {
                bytes: 4000,
                holds_key: true,
            }),
        ] {
            let mut bad = keyed.clone();
            if let Some(k) = &mut bad.key {
                k.step_log = log;
            }
            assert_eq!(names(&bad), ["key"]);
        }
        let mut gateway_keyed = keyed.clone();
        if let Some(k) = &mut gateway_keyed.key {
            k.gateway_log_holds_key = true;
        }
        assert_eq!(names(&gateway_keyed), ["key"]);

        let mut relay = good.clone();
        relay.relay.malformed = 1;
        assert_eq!(names(&relay), ["relay"]);

        // The bounds come from the run's config (C4): a tighter p50 slack fails the same row.
        let mut tight = good.clone();
        tight.config = Some(UdpSoakConfig {
            browser_bounds: BrowserBounds {
                rtt_p50_slack_ms: 10.0,
                ..BrowserBounds::default()
            },
            ..UdpSoakConfig::gate(3, 60, 1)
        });
        assert_eq!(names(&tight), ["browser_rtt"]);
    }

    /// No vacuous pass (#1046 review C3): no native client to compare with, a client with no
    /// round-trip samples, or one that sent nothing fails.
    #[test]
    fn a_browser_run_with_nothing_to_compare_fails() {
        let link = || LinkRow {
            rtt_samples: 100,
            rtt_p50_ms: 120.0,
            rtt_p95_ms: 130.0,
            up_counts: [10_000, 50, 50],
            down_counts: [10_000, 50, 50],
            ..LinkRow::default()
        };
        let web = WebRow {
            inbox_dropped: Some(0),
            signin_ok: Some(true),
            cors_refused: Some(true),
            ..WebRow::default()
        };
        let row = |client, browser, link: LinkRow| UdpClientRow {
            client,
            browser,
            link,
            web: browser.then(|| web.clone()),
            ..UdpClientRow::default()
        };
        let report = |clients| UdpSoakReport {
            gateway: Some(GatewayRow {
                counters: Some(BTreeMap::from([
                    ("datagrams_dropped".to_string(), 0),
                    ("datagrams_shed".to_string(), 0),
                ])),
            }),
            clients,
            ..UdpSoakReport::default()
        };
        let names = |r: &UdpSoakReport| -> Vec<&'static str> {
            browser_faults(r).into_iter().map(|(n, _)| n).collect()
        };
        assert!(names(&report(vec![row(0, false, link()), row(1, true, link())])).is_empty());
        assert_eq!(
            names(&report(vec![row(0, true, link()), row(1, true, link())])),
            ["browser_rtt", "browser_loss"]
        );
        // Under 90% of the measured seconds with a round trip, the browser's or a native's.
        let mut deaf = link();
        deaf.rtt_samples = 0;
        assert_eq!(
            names(&report(vec![row(0, false, deaf), row(1, true, link())])),
            ["browser_rtt"]
        );
        let mut thin = report(vec![row(0, false, link()), row(1, true, link())]);
        thin.config = Some(UdpSoakConfig::gate(2, 180, 1));
        thin.clients[0].link.rtt_samples = 180;
        thin.clients[1].link.rtt_samples = 161;
        assert_eq!(names(&thin), ["browser_rtt"]);
        thin.clients[1].link.rtt_samples = 162;
        assert!(names(&thin).is_empty());
        let mut mute = link();
        mute.up_counts[0] = 0;
        assert_eq!(
            names(&report(vec![row(0, false, link()), row(1, true, mute)])),
            ["browser_loss"]
        );
    }

    /// VER-34's nightly step: at most 12 min of cold builds and the run's own deadline for its
    /// measured minutes fit inside the step's limit.
    #[test]
    fn the_nightly_web_soak_fits_its_limit() {
        let nightly = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../ci/nightly.ron"),
        )
        .unwrap();
        let line = nightly
            .lines()
            .find(|l| l.contains("name: \"net soak web\""))
            .expect("the net soak web step");
        let minutes: u64 = line
            .split("timeout_min: Some(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .and_then(|n| n.parse().ok())
            .expect("its timeout_min");
        assert_eq!(minutes, 30);
        let measured: u64 = line
            .split("\"--minutes\", \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|n| n.parse().ok())
            .expect("its --minutes");
        assert!(line.contains("\"--web-clients\", \"1\""), "{line}");
        const BUILDS_S: u64 = 12 * 60;
        let run = UdpSoakConfig::gate(3, measured * 60, 1)
            .deadline()
            .as_secs();
        assert!(
            BUILDS_S + run <= minutes * 60,
            "{BUILDS_S} s of builds and a {run} s run do not fit in {minutes} min"
        );
    }

    /// #1044 review C7: the server must have sampled on 90% of the run's sampling ticks.
    #[test]
    fn a_server_that_sampled_too_few_ticks_fails() {
        assert_eq!(digest_ticks_expected(180, 60), 180);
        let server: Vec<[u64; 4]> = (0..180).map(|t| [t * 60, 7, 1000 + t, 3]).collect();
        let row = compare_digests(&server, &server);
        assert_eq!(row.server_ticks, 180);
        assert_eq!(digest_floor_fault(2, &row, 180), None);
        // Two pieces on a tick count it once.
        let mut doubled = server[..161].to_vec();
        doubled.extend((0..161).map(|t| [t * 60, 8, 1, 3]));
        let row = compare_digests(&doubled, &doubled);
        assert_eq!((row.server, row.server_ticks), (322, 161));
        let why = digest_floor_fault(2, &row, 180).unwrap();
        assert!(
            why.contains("client 2") && why.contains("161 ticks"),
            "{why}"
        );
        assert_eq!(
            digest_floor_fault(2, &compare_digests(&server[..162], &server), 180),
            None
        );
    }

    /// The C5 ruling: a timer-paced page with fast frames is a warning, never a failure.
    #[test]
    fn fast_frames_under_the_timer_warn() {
        let web = |pace: &str, frame: f64| UdpClientRow {
            client: 2,
            browser: true,
            web: Some(WebRow {
                frame_ms_p50: Some(frame),
                stats: json!({ "pace": pace }),
                ..WebRow::default()
            }),
            ..UdpClientRow::default()
        };
        let report = |row| UdpSoakReport {
            clients: vec![row],
            ..UdpSoakReport::default()
        };
        let warned = browser_warnings(&report(web("timer", 16.7)));
        assert_eq!(warned.len(), 1);
        assert!(
            warned[0].contains("client 2") && warned[0].contains("VER-56"),
            "{warned:?}"
        );
        assert!(browser_warnings(&report(web("timer", 66.6))).is_empty());
        assert!(browser_warnings(&report(web("raf", 16.7))).is_empty());
        let mut r = report(web("timer", 16.7));
        judge(&mut r);
        assert_eq!(r.warnings.len(), 1);
        assert!(!r.failures.iter().any(|f| f.detail.contains("VER-56")));
    }

    #[test]
    fn descendants_follow_the_parent_chain() {
        let parents = [(10, 1), (11, 10), (12, 11), (13, 2), (14, 10)];
        let mut found = descendants(&[10], &parents);
        found.sort_unstable();
        assert_eq!(found, [10, 11, 12, 14]);
    }

    #[test]
    fn digests_fail_on_a_mismatch_and_on_thin_coverage() {
        let server: Vec<[u64; 4]> = (0..20).map(|t| [t * 60, 7, 1000 + t, 3]).collect();
        let row = compare_digests(&server, &server);
        assert_eq!((row.compared, row.mismatches), (20, 0));
        assert_eq!(digest_fault(2, &row), None);

        let mut client = server.clone();
        client[4][2] ^= 1;
        let row = compare_digests(&server, &client);
        let why = digest_fault(2, &row).unwrap();
        assert!(
            why.contains("client 2") && why.contains("tick 240"),
            "{why}"
        );
        assert!(
            why.contains("3 entities on the server, 3 on the client"),
            "{why}"
        );

        // Fewer entities is a missing baseline: incomplete, never a mismatch, and it counts
        // against coverage (#1041 review C4).
        let mut client = server.clone();
        client[5][2] ^= 1;
        client[5][3] = 2;
        let row = compare_digests(&server, &client);
        assert_eq!((row.compared, row.incomplete, row.mismatches), (19, 1, 0));
        assert_eq!(digest_fault(2, &row), None);
        let mut thin = server.clone();
        for d in &mut thin[..3] {
            d[3] = 0;
        }
        let why = digest_fault(2, &compare_digests(&server, &thin)).unwrap();
        assert!(why.contains("3 incomplete"), "{why}");

        // Empty pieces are left out of coverage.
        let mut with_empty = server.clone();
        with_empty.extend((0..20).map(|t| [t * 60, u64::MAX, 77, 0]));
        let row = compare_digests(&with_empty, &server);
        assert_eq!((row.server, row.compared), (20, 20));

        let row = compare_digests(&server, &server[..17]);
        assert_eq!(row.compared, 17);
        let why = digest_fault(1, &row).unwrap();
        assert!(
            why.contains("17 of the 20") && why.contains("85.0%"),
            "{why}"
        );
        assert!(digest_fault(1, &compare_digests(&server, &server[..18])).is_none());

        // A piece of the same tick is its own key.
        let other_piece = [[0, 8, 5, 1]];
        assert_eq!(compare_digests(&server[..1], &other_piece).compared, 0);
        let why = digest_fault(0, &compare_digests(&[], &[])).unwrap();
        assert!(why.contains("no snapshot digest"), "{why}");
    }

    fn green() -> UdpSoakReport {
        let config = UdpSoakConfig::gate(2, 60, 1);
        UdpSoakReport {
            scene: SCENE,
            transport: "udp",
            config: Some(config),
            budgets: Some(SoakBudgets {
                down_avg_bytes_per_s: 8000.0,
                down_peak_bytes_per_s: 16000.0,
                snap_m: 0.1,
                snap_share: 0.01,
                verdict_share: 0.99,
                verdict_extra_ticks: 1,
                snap_distance_m: 2.0,
            }),
            clients: (0..2)
                .map(|client| UdpClientRow {
                    client,
                    rtt_ms: 100.0,
                    down_packets: 3600,
                    down_loss_pct: 1.0,
                    down_avg_bytes_per_s: 4000.0,
                    down_peak_window_bytes: 6000,
                    corrections: 100,
                    ticks: 3600,
                    shots: 50,
                    judged: 50,
                    travel_m: 5.0,
                    turn_rad: 1.0,
                    pushed: true,
                    prediction: records::PredictionRow {
                        predicted_ticks: 3700,
                        ring_ticks: 16,
                        warmup_ticks: 120,
                        compared: 3000,
                        in_history: 3000,
                        late_predicted_ticks: 3580,
                        late_in_history: 2900,
                        start_before_history: 8,
                        before_history: 8,
                        ..records::PredictionRow::default()
                    },
                    digests: DigestRow {
                        server: 60,
                        server_ticks: 60,
                        compared: 60,
                        coverage_pct: 100.0,
                        ..DigestRow::default()
                    },
                    ..UdpClientRow::default()
                })
                .collect(),
            anticheat: UdpAntiCheat {
                validator_names: ENGINE_VALIDATORS.iter().map(|s| (*s).to_string()).collect(),
                ..UdpAntiCheat::default()
            },
            unfired_shots: UdpUnfired {
                shots: 100,
                strict_judged: true,
                ..UdpUnfired::default()
            },
            kernel_drops: KernelDrops {
                total: Some(0),
                judged: true,
                ..KernelDrops::default()
            },
            server_ticks: 3600,
            ..UdpSoakReport::default()
        }
    }

    /// One client's shots as `measure` counts them: through `pair_shots`, then `tally_shots`.
    /// The server judges every shot; `confirmed` gives the own tick some confirms arrived on.
    fn tallied(
        fired: &[(u32, u64)],
        end: u64,
        confirmed: &[(u32, u64)],
    ) -> (UdpClientRow, Vec<records::ShotRow>) {
        let fired = fired
            .iter()
            .map(|&(seq, at)| (seq, (at, at)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let shots = records::pair_shots(
            &fired,
            end,
            |_| true,
            |seq| {
                confirmed
                    .iter()
                    .find(|&&(s, _)| s == seq)
                    .map(|&(_, at)| at)
            },
            &[],
        );
        let mut row = UdpClientRow::default();
        tally_shots(&mut row, &shots);
        (row, shots)
    }

    /// #465 F3, NETC-32: a shot the server judged with no hit confirm by the end, given up on,
    /// counts as judged and fails `hit_verdicts`.
    #[test]
    fn a_judged_shot_with_no_confirm_fails_hit_verdicts() {
        let end = 1000;
        let (row, shots) = tallied(&[(1, 100), (2, 200)], end, &[(1, 105)]);
        assert_eq!((row.shots, row.judged, row.shots_unfired), (2, 2, 0));
        // The gate's count: the judged shot with no confirm.
        assert_eq!(row.unconfirmed, 1);
        assert_eq!(
            shots.iter().map(|s| s.confirmed).collect::<Vec<_>>(),
            [Some(5), None]
        );
        // Fired within VERDICT_GIVE_UP of the end with no confirm yet: not a shot of the run.
        let (late, _) = tallied(&[(1, end - 10)], end, &[]);
        assert_eq!((late.shots, late.judged), (0, 0));
        let mut report = green();
        assert!(failed(&mut report).is_empty(), "{:?}", report.failures);
        report.confirm_ticks.unconfirmed = 1;
        let failures = failed(&mut report);
        assert_eq!(failures, ["hit_verdicts"], "{:?}", report.failures);
        assert!(report.summary().contains("judged and unconfirmed 1"));
    }

    /// #465 F5, and PHYS-25 PR B: anti-cheat findings fail with no known-red label, whether
    /// past the 64 the report keeps or Movement Reviews alone.
    #[test]
    fn a_finding_of_another_kind_past_the_first_64_is_not_known_red() {
        let mut report = green();
        report.anticheat.review = 65;
        report.anticheat.first = vec!["tick 5 client 1 Movement \"push\"".into(); 64];
        report.anticheat.serious_by_kind = vec![("Movement".into(), 64), ("FireRate".into(), 1)];
        judge(&mut report);
        assert_eq!(report.failures[0].criterion, "anticheat");
        assert_eq!(report.failures[0].known_red, None);
        report.anticheat.review = 64;
        report.anticheat.serious_by_kind = vec![("Movement".into(), 64)];
        judge(&mut report);
        assert_eq!(report.failures[0].known_red, None);
    }

    /// #465 F4f: a run over UDP longer than the children keep their lists is refused.
    #[test]
    fn a_udp_run_over_an_hour_is_refused() {
        let config = UdpSoakConfig::gate(2, MAX_UDP_SECONDS + 1, 1);
        let never = || None;
        let stop = Stop {
            requested: &never,
            deadline: from_now(Duration::ZERO),
        };
        let launcher = crate::scenes::process::Launcher {
            exe: "/nonexistent/eucalyptus-session".into(),
            root: ".".into(),
            workers: 1,
        };
        let report = run(
            &config,
            &green().budgets.unwrap(),
            HostRule::default(),
            &launcher,
            &stop,
        );
        let why = report.not_started.clone().unwrap_or_default();
        assert!(why.contains("at most 3600 s"), "{why}");
        assert!(!report.passed);
    }

    /// #465 F2: a binary other than the one xtask built is refused even with --scratch; a
    /// dirty or unnamed build, or one xtask did not name, only with --scratch.
    #[test]
    fn a_stale_or_unnamed_build_is_refused() {
        let stale = check_build("aaaa", Some("bbbb"), true).unwrap_err();
        assert!(
            stale.starts_with("REFUSED") && stale.contains("bbbb"),
            "{stale}"
        );
        assert!(check_build("aaaa", Some("bbbb"), false).is_err());
        assert_eq!(check_build("aaaa", Some("aaaa"), false), Ok(()));
        assert!(check_build("aaaa-dirty", Some("aaaa-dirty"), false).is_err());
        assert_eq!(check_build("aaaa-dirty", Some("aaaa-dirty"), true), Ok(()));
        assert!(check_build("unset", None, false).is_err());
        assert!(check_build("aaaa", None, false).is_err());
        assert_eq!(check_build("aaaa", None, true), Ok(()));
    }

    fn failed(report: &mut UdpSoakReport) -> Vec<&'static str> {
        judge(report);
        report.failures.iter().map(|f| f.criterion).collect()
    }

    /// C20: every judged row can fail, with no sockets.
    #[test]
    fn every_judged_udp_row_can_fail() {
        assert_eq!(failed(&mut green()), Vec::<&str>::new());
        type Fault = fn(&mut UdpSoakReport);
        let cases: [(&str, Fault); 28] = [
            ("stability", |r| r.clients[0].unstable_ticks = 1),
            ("stability", |r| r.stopped = Some("SIGTERM".into())),
            // #465 F4: the floors.
            ("stability", |r| r.server_ticks = 100),
            ("stability", |r| r.clients[1].ticks = 3000),
            ("stability", |r| r.clients[0].shots = 0),
            ("stability", |r| {
                r.clients.pop();
            }),
            ("link", |r| r.clients[1].rtt_ms = 400.0),
            ("link", |r| r.clients[0].down_loss_pct = 10.0),
            ("bandwidth", |r| r.clients[0].down_avg_bytes_per_s = 9000.0),
            ("bandwidth", |r| r.clients[0].down_peak_window_bytes = 20000),
            ("corrections", |r| r.clients[0].max_correction_m = 3.0),
            ("corrections", |r| r.clients[0].visible_snaps = 50),
            ("hit_verdicts", |r| r.clients[0].judged = 40),
            ("hit_verdicts", |r| r.confirm_ticks.unconfirmed = 1),
            ("playing", |r| r.clients[1].travel_m = 0.2),
            ("convergence", |r| r.convergence.mismatched = vec![(1, 0.2)]),
            ("kernel_drops", |r| r.kernel_drops.total = Some(3)),
            ("kernel_drops", |r| r.kernel_drops.total = None),
            ("detectors", |r| r.obs_dropped_ticks = 1),
            // NETC-28: a client snapping after the warm-up, one stuck comparing nothing inside
            // its history, one comparing under one state for two ticks after the warm-up, one
            // that never got past the warm-up, and a skip a whole ring after the history began.
            ("prediction", |r| r.clients[1].prediction.late_too_old = 1),
            ("same_state", |r| r.clients[1].digests.mismatches = 1),
            ("same_state", |r| r.clients[0].digests.coverage_pct = 80.0),
            ("prediction", |r| r.clients[0].prediction.in_history = 0),
            ("prediction", |r| {
                r.clients[0].prediction.late_in_history = 1789
            }),
            ("prediction", |r| {
                r.clients[1].prediction.predicted_ticks = 120
            }),
            ("prediction", |r| {
                r.clients[0].prediction.late_stale_skips = 1
            }),
            // NETC-45: a skip of a state older than the ring at or past its window's deadline.
            ("prediction", |r| {
                r.clients[1].prediction.late_skips_past_deadline = 1
            }),
            ("detectors", |r| {
                r.detectors = vec!["stuck: player 0".into()]
            }),
        ];
        for (criterion, fault) in cases {
            let mut report = green();
            fault(&mut report);
            assert!(
                failed(&mut report).contains(&criterion),
                "{criterion}: {:?}",
                report.failures
            );
            assert!(!report.passed);
        }
        // Shots with no verdict the shot paths cannot account for fail, whether the late-claim
        // bar or the unexplained count fails; unlabelled since NETC-55's G3.
        let mut report = green();
        report.unfired_shots.unfired = 2;
        report.unfired_shots.explained = 2;
        report.clients[0].judged = 48;
        judge(&mut report);
        assert!(!report.passed);
        assert_eq!(report.failures[0].criterion, "unfired_shots");
        assert_eq!(report.failures[0].known_red, None);
        let mut report = green();
        report.unfired_shots.unfired = 2;
        report.unfired_shots.unexplained = 2;
        report.clients[0].judged = 48;
        judge(&mut report);
        assert!(!report.passed);
        let unexplained = report
            .failures
            .iter()
            .find(|f| f.detail.contains("no late input beside them"))
            .expect("the unexplained count fails");
        assert_eq!(unexplained.known_red, None);
        // Movement Reviews alone fail unlabelled since PHYS-25 PR B.
        let mut report = green();
        report.anticheat.review = 2;
        report.anticheat.first = vec!["tick 5 client 1 Movement \"push\"".into(); 2];
        report.anticheat.serious_by_kind = vec![("Movement".into(), 2)];
        judge(&mut report);
        assert_eq!(report.failures[0].known_red, None);
        report.anticheat.review = 3;
        report
            .anticheat
            .first
            .push("tick 9 client 0 FireRate \"x\"".into());
        report
            .anticheat
            .serious_by_kind
            .push(("FireRate".into(), 1));
        judge(&mut report);
        assert_eq!(report.failures[0].known_red, None);
    }

    /// C11: with a flooder, the kernel-drop row is reported, not judged.
    #[test]
    fn a_flooded_run_reports_its_kernel_drops() {
        let mut report = green();
        report.kernel_drops = KernelDrops {
            total: Some(500),
            judged: false,
            flooded: true,
            ..KernelDrops::default()
        };
        assert_eq!(failed(&mut report), Vec::<&str>::new());
        assert!(report.summary().contains("with a flooder"));
    }

    /// C8: an overloaded host the session did not load is inconclusive; one it loaded is judged.
    #[test]
    fn an_overloaded_host_is_inconclusive_only_when_the_session_did_not_load_it() {
        let rule = HostRule::default();
        let mut probe = HostProbe {
            overshoot_p99_ms: 9.0,
            overshoot_max_ms: 20.0,
            steal_pct: Some(0.0),
            session_cpu_share: Some(0.2),
            rule: Some(rule),
            overloaded: true,
            ..HostProbe::default()
        };
        assert!(host_verdict(&probe).is_some());
        probe.session_cpu_share = Some(0.9);
        assert_eq!(host_verdict(&probe), None);
        probe.overloaded = false;
        probe.session_cpu_share = Some(0.2);
        assert_eq!(host_verdict(&probe), None);
        let mut report = green();
        report.inconclusive = Some("overloaded".into());
        judge(&mut report);
        assert_eq!(report.exit_code(), 2);
        assert!(report.summary().starts_with("INCONCLUSIVE: host"));
    }

    #[test]
    fn a_flood_outside_its_bounds_is_refused() {
        let ok = Flood {
            rate_per_s: 1000,
            payload_bytes: 100,
            max_s: Some(1),
            max_datagrams: None,
        };
        assert_eq!(ok.check(), Ok(()));
        for bad in [
            Flood {
                rate_per_s: 0,
                ..ok
            },
            Flood {
                rate_per_s: 100_001,
                ..ok
            },
            Flood {
                payload_bytes: 0,
                ..ok
            },
            Flood {
                payload_bytes: 1201,
                ..ok
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let elsewhere = SocketAddr::from(([10, 0, 0, 1], 9));
        assert!(Flooder::start(ok, elsewhere).is_err());
    }
}
