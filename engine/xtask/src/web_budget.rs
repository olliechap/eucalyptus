//! VER-52: `xtask web-budget`, a web build's load, frame, memory and download figures in desktop
//! Chrome (`reviews/ver33-tooling-scope-ruling.md`). It serves a built site on loopback (or
//! measures a deployed copy with `--url`), plays it in Chrome over the DevTools protocol on a link
//! emulated before navigation, and records, over cold loads (a fresh profile each) and warm ones
//! (a reload in the same profile):
//!
//! - first frame: the page's `euc:first-frame` User Timing mark, set by `euc_client` at the first
//!   whole frame it shows, and the bytes downloaded before it;
//! - frame times: rAF intervals (median, p95, p99, worst, the share over the target) and the time
//!   spent in each rAF callback, cross-checked with `Performance.getMetrics`' task and script
//!   time, so the report says which limit binds: the main thread, the GPU and present, or the
//!   display's refresh;
//! - memory, sampled each second: wasm linear memory, the JS heap, and the renderer and GPU
//!   processes' footprints, with the source of each;
//! - download: `Network.loadingFinished` bytes, split at the first frame and by kind.
//!
//! Each figure is printed against web-play.md's targets, read from the `verify.web.*` settings,
//! and a report (`euc.web_budget.v1`) is saved with the machine's fingerprint. It never gates: it
//! exits non-zero only when a run itself failed (no first frame, a page error, a `gl` backend for
//! a 3D target, or a page that was hidden). VER-33 is the person's run on the reference machine.

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::cdp::{Browser, Found, Launch, Page};
use crate::web::{console_lines, evaluate, listen_with, Caching};

/// The page's errors, less a missing `/favicon.ico`, which says nothing about the build.
fn page_errors(events: &[Value]) -> Vec<String> {
    crate::web::page_errors(events)
        .into_iter()
        .filter(|e| !(e.starts_with("log: ") && e.trim_end().ends_with("/favicon.ico")))
        .collect()
}

pub const USAGE: &str = "cargo run -p xtask -- web-budget (<site dir> | --url <https URL>) [--targets 3d|2d] [--runs N] [--warm N] [--settle S] [--window S] [--headless] [--allow-chromium] [--native-size] [--played] [--out dir]   (VER-52)";

/// The report's schema.
pub const SCHEMA: &str = "euc.web_budget.v1";
/// The User Timing mark `euc_client` sets at the first whole frame.
pub const FIRST_FRAME_MARK: &str = "euc:first-frame";
/// The page's quality line at its first frame.
const QUALITY_LINE: &str = "euc: first frame quality ";
/// How long a run waits for the first frame, in seconds.
pub const START_LIMIT_S: u64 = 600;
/// How often the run looks at the page while it waits, and samples memory.
const SAMPLE: Duration = Duration::from_secs(1);

/// The settings keys (their constants live in `euc_verify::settings`; xtask resolves them through
/// `euc_knowledge`, as it does `verify.cross_build_ticks`).
pub const LINK_MBIT: &str = "verify.web.link_mbit";
pub const LINK_RTT_MS: &str = "verify.web.link_rtt_ms";
pub const FIRST_FRAME_3D_S: &str = "verify.web.first_frame_3d_s";
pub const FPS_3D: &str = "verify.web.fps_3d";
pub const CANVAS_HEIGHT_3D_PX: &str = "verify.web.canvas_height_3d_px";
pub const TAB_MEMORY_3D_MIB: &str = "verify.web.tab_memory_3d_mib";
pub const DOWNLOAD_2D_MB: &str = "verify.web.download_2d_mb";
pub const FIRST_FRAME_2D_S: &str = "verify.web.first_frame_2d_s";

/// Which of web-play.md's targets a run is judged against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The 3D slice: first frame, 60 fps at 1080p, tab memory.
    ThreeD,
    /// A 2D starter: compressed download and first frame.
    TwoD,
}

/// `web-budget`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    pub site: Option<PathBuf>,
    pub url: Option<String>,
    pub kind: Kind,
    pub runs: u32,
    pub warm: u32,
    pub settle_s: u64,
    pub window_s: u64,
    pub headless: bool,
    pub allow_chromium: bool,
    pub native_size: bool,
    pub played: bool,
    pub out: Option<PathBuf>,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            site: None,
            url: None,
            kind: Kind::ThreeD,
            runs: 3,
            warm: 3,
            settle_s: 10,
            window_s: 60,
            headless: false,
            allow_chromium: false,
            native_size: false,
            played: false,
            out: None,
        }
    }
}

/// Reads `web-budget`'s arguments.
pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut it = args.iter();
    let bad = |why: String| format!("web-budget: {why}\n{USAGE}");
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or(bad(format!("{name} needs a value")))
        };
        let mut number = |name: &str, min: u64| -> Result<u64, String> {
            value(name)?
                .parse::<u64>()
                .ok()
                .filter(|n| *n >= min)
                .ok_or(bad(format!(
                    "{name} needs a whole number of at least {min}"
                )))
        };
        match arg.as_str() {
            "--targets" => {
                parsed.kind = match it.next().map(String::as_str) {
                    Some("3d") => Kind::ThreeD,
                    Some("2d") => Kind::TwoD,
                    other => return Err(bad(format!("--targets is 3d or 2d, not {other:?}"))),
                }
            }
            "--runs" => parsed.runs = number("--runs", 1)? as u32,
            "--warm" => parsed.warm = number("--warm", 0)? as u32,
            "--settle" => parsed.settle_s = number("--settle", 0)?,
            "--window" => parsed.window_s = number("--window", 1)?,
            "--url" => {
                let url = value("--url")?;
                if !url.starts_with("https://") {
                    return Err(bad(format!("--url takes an https URL, not {url}")));
                }
                parsed.url = Some(url);
            }
            "--out" => parsed.out = Some(value("--out")?.into()),
            "--headless" => parsed.headless = true,
            "--allow-chromium" => parsed.allow_chromium = true,
            "--native-size" => parsed.native_size = true,
            "--played" => parsed.played = true,
            other if !other.starts_with('-') && parsed.site.is_none() => {
                parsed.site = Some(other.into())
            }
            other => return Err(bad(format!("unknown argument {other}"))),
        }
    }
    match (&parsed.site, &parsed.url) {
        (None, None) => Err(bad("name a built site's folder or --url".into())),
        (Some(_), Some(_)) => Err(bad("a site folder or --url, not both".into())),
        _ => Ok(parsed),
    }
}

/// The link and web-play.md's targets, as the project's settings resolve them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Targets {
    pub kind: Kind,
    pub link_mbit: f64,
    pub link_rtt_ms: f64,
    pub first_frame_s: f64,
    /// 3D only.
    pub fps: Option<f64>,
    /// 3D only: the canvas height, 16:9.
    pub canvas_height: Option<u32>,
    /// 3D only.
    pub memory_mib: Option<f64>,
    /// 2D only.
    pub download_mb: Option<f64>,
}

impl Targets {
    /// The targets of `kind` from `lookup`, which resolves a setting's number; a key it does not
    /// know is an error, so a renamed key never falls back to a number written here.
    pub fn from_lookup(kind: Kind, lookup: &dyn Fn(&str) -> Option<f64>) -> Result<Self, String> {
        let get = |key: &str| lookup(key).ok_or(format!("{key} is not declared"));
        Ok(match kind {
            Kind::ThreeD => Self {
                kind,
                link_mbit: get(LINK_MBIT)?,
                link_rtt_ms: get(LINK_RTT_MS)?,
                first_frame_s: get(FIRST_FRAME_3D_S)?,
                fps: Some(get(FPS_3D)?),
                canvas_height: Some(get(CANVAS_HEIGHT_3D_PX)? as u32),
                memory_mib: Some(get(TAB_MEMORY_3D_MIB)?),
                download_mb: None,
            },
            Kind::TwoD => Self {
                kind,
                link_mbit: get(LINK_MBIT)?,
                link_rtt_ms: get(LINK_RTT_MS)?,
                first_frame_s: get(FIRST_FRAME_2D_S)?,
                fps: None,
                canvas_height: None,
                memory_mib: None,
                download_mb: Some(get(DOWNLOAD_2D_MB)?),
            },
        })
    }

    /// The targets as the project at `project` resolves them: the declared defaults and anything
    /// saved in its `config/`.
    pub fn load(project: &Path, kind: Kind) -> Result<(Self, BTreeMap<String, f64>), String> {
        use euc_knowledge::settings::{load_catalogue, load_values, PROJECT_CONFIG_DIR};
        let loaded =
            load_catalogue(project).map_err(|err| format!("could not read the settings: {err}"))?;
        let (saved, _) = load_values(&project.join(PROJECT_CONFIG_DIR), &loaded.catalogue);
        let resolved = loaded.catalogue.resolve(&saved, None);
        let lookup = |key: &str| resolved.get(key).and_then(|v| v.as_f64());
        let targets = Self::from_lookup(kind, &lookup)?;
        let used = [
            LINK_MBIT,
            LINK_RTT_MS,
            FIRST_FRAME_3D_S,
            FPS_3D,
            CANVAS_HEIGHT_3D_PX,
            TAB_MEMORY_3D_MIB,
            DOWNLOAD_2D_MB,
            FIRST_FRAME_2D_S,
        ]
        .into_iter()
        .filter_map(|key| lookup(key).map(|v| (key.to_string(), v)))
        .collect();
        Ok((targets, used))
    }

    /// The frame time the fps target allows, in ms.
    pub fn frame_ms(&self) -> Option<f64> {
        self.fps.map(|fps| 1000.0 / fps)
    }

    /// The canvas size the targets are stated at (16:9 at the target height), or `None` for 2D.
    pub fn canvas(&self) -> Option<(u32, u32)> {
        self.canvas_height.map(|h| (h * 16 / 9, h))
    }
}

/// Frame-time statistics over a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStats {
    pub count: usize,
    pub median: f64,
    pub p95: f64,
    pub p99: f64,
    pub worst: f64,
    /// The share of frames longer than the target's frame time (0 without a target).
    pub over_share: f64,
}

/// The nearest-rank `q` quantile of sorted `samples`.
fn quantile(sorted: &[f64], q: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * q).round() as usize]
}

/// Frame statistics of `intervals` (ms), the share over `target_ms` among them; `None` without
/// finite samples.
pub fn frame_stats(intervals: &[f64], target_ms: Option<f64>) -> Option<FrameStats> {
    let mut sorted: Vec<f64> = intervals
        .iter()
        .copied()
        .filter(|s| s.is_finite())
        .collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    // A frame "over" the target allows half a millisecond of rAF jitter.
    let over = target_ms.map_or(0, |t| sorted.iter().filter(|s| **s > t + 0.5).count());
    Some(FrameStats {
        count: sorted.len(),
        median: quantile(&sorted, 0.5),
        p95: quantile(&sorted, 0.95),
        p99: quantile(&sorted, 0.99),
        worst: *sorted.last().unwrap_or(&0.0),
        over_share: over as f64 / sorted.len() as f64,
    })
}

/// Which limit binds the frame rate, from the rAF intervals, the time in each rAF callback, the
/// main thread's task time per frame (`TaskDuration`, which counts work outside rAF too: event
/// handling, fetch and IO completions, wasm called from other tasks), the display's refresh
/// interval and the target's frame time (all ms).
pub fn binding_limit(
    intervals: &FrameStats,
    callback_p95: f64,
    task_ms_per_frame: Option<f64>,
    refresh_ms: f64,
    target_ms: f64,
) -> &'static str {
    if intervals.median <= target_ms + 0.5 && intervals.p95 <= target_ms * 1.5 {
        return "none: frames hold the target";
    }
    if refresh_ms > target_ms + 0.5 && intervals.median <= refresh_ms * 1.05 {
        return "the display's refresh (slower than the target)";
    }
    if callback_p95 >= 0.8 * intervals.median {
        return "the main thread (CPU): the frame's own work fills its interval";
    }
    if task_ms_per_frame.is_some_and(|t| t >= 0.8 * intervals.median) {
        return "the main thread (CPU): work outside the frame's callbacks fills its interval";
    }
    "the GPU or present: the main thread is idle for much of each frame"
}

/// Bytes downloaded, split at the first frame and by kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bytes {
    pub before_first_frame: u64,
    pub after_first_frame: u64,
    pub by_kind: BTreeMap<String, u64>,
}

impl Bytes {
    pub fn total(&self) -> u64 {
        self.before_first_frame + self.after_first_frame
    }
}

/// What kind of bytes a response was: a range chunk (206), the wasm, the page and its scripts,
/// the content start set (a content package fetched whole) or other.
pub fn byte_kind(url: &str, status: u64) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if status == 206 {
        "range chunks"
    } else if path.ends_with(".wasm") {
        "wasm"
    } else if path.ends_with(".mpak") || path.contains("content") {
        "content start set"
    } else if path.ends_with('/')
        || path.ends_with(".html")
        || path.ends_with(".js")
        || path.ends_with(".css")
    {
        "page and JS"
    } else {
        "other"
    }
}

/// The bytes of `events` (a page's Network events), split at `first_frame_at` (CDP's monotonic
/// seconds; `None` puts everything before it). Each finished request counts its
/// `encodedDataLength`, headers included.
pub fn split_bytes(events: &[Value], first_frame_at: Option<f64>) -> Bytes {
    let mut responses: BTreeMap<String, (String, u64)> = BTreeMap::new();
    for event in events {
        if event["method"] == "Network.responseReceived" {
            let params = &event["params"];
            if let Some(id) = params["requestId"].as_str() {
                responses.insert(
                    id.to_string(),
                    (
                        params["response"]["url"].as_str().unwrap_or("").to_string(),
                        params["response"]["status"].as_u64().unwrap_or(0),
                    ),
                );
            }
        }
    }
    let mut bytes = Bytes::default();
    for event in events {
        if event["method"] != "Network.loadingFinished" {
            continue;
        }
        let params = &event["params"];
        let n = params["encodedDataLength"].as_f64().unwrap_or(0.0).max(0.0) as u64;
        let at = params["timestamp"].as_f64().unwrap_or(0.0);
        if first_frame_at.is_none_or(|t| at <= t) {
            bytes.before_first_frame += n;
        } else {
            bytes.after_first_frame += n;
        }
        let (url, status) = params["requestId"]
            .as_str()
            .and_then(|id| responses.get(id))
            .cloned()
            .unwrap_or_default();
        *bytes
            .by_kind
            .entry(byte_kind(&url, status).into())
            .or_default() += n;
    }
    bytes
}

/// One memory sample's figures, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemorySample {
    pub wasm: Option<u64>,
    pub js_heap: Option<u64>,
    pub renderer: Option<u64>,
    pub gpu: Option<u64>,
}

/// The peak and end of each memory figure over a run's samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemoryFigures {
    pub peak: MemorySample,
    pub end: MemorySample,
}

/// The peak and last of each figure in `samples`.
pub fn memory_figures(samples: &[MemorySample]) -> MemoryFigures {
    let peak = |f: fn(&MemorySample) -> Option<u64>| samples.iter().filter_map(f).max();
    let end = |f: fn(&MemorySample) -> Option<u64>| samples.iter().rev().find_map(f);
    MemoryFigures {
        peak: MemorySample {
            wasm: peak(|s| s.wasm),
            js_heap: peak(|s| s.js_heap),
            renderer: peak(|s| s.renderer),
            gpu: peak(|s| s.gpu),
        },
        end: MemorySample {
            wasm: end(|s| s.wasm),
            js_heap: end(|s| s.js_heap),
            renderer: end(|s| s.renderer),
            gpu: end(|s| s.gpu),
        },
    }
}

/// What one run (a cold load or a warm reload) measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub cold: bool,
    /// Milliseconds from navigation to the first-frame mark.
    pub first_frame_ms: Option<f64>,
    pub intervals_ms: Vec<f64>,
    pub callback_ms: Vec<f64>,
    /// `Performance.getMetrics`' TaskDuration and ScriptDuration over the window, per frame, ms.
    pub task_ms_per_frame: Option<f64>,
    pub script_ms_per_frame: Option<f64>,
    pub memory: MemoryFigures,
    pub memory_source: String,
    pub bytes: Bytes,
    pub hidden: bool,
    pub unfocused: bool,
    pub backend: Option<String>,
    pub adapter: Option<String>,
    pub content: Option<String>,
    pub quality: Option<String>,
    pub canvas: Option<(u32, u32)>,
    pub errors: Vec<String>,
}

/// Why a run is not a measurement, or `None` when it is one.
pub fn run_invalid(run: &Run, kind: Kind) -> Option<String> {
    if let Some(error) = run.errors.first() {
        return Some(format!("the page logged an error: {error}"));
    }
    if run.first_frame_ms.is_none() {
        return Some(format!(
            "no first frame: the page never set {FIRST_FRAME_MARK}"
        ));
    }
    if run.hidden {
        return Some("the page was hidden during the window, so rAF was throttled".into());
    }
    if run.unfocused {
        return Some("the page lost focus during the window".into());
    }
    if kind == Kind::ThreeD && run.backend.as_deref() == Some("gl") {
        return Some(
            "the page fell back to WebGL2 (`gl`): a 3D run on gl is not a measurement".into(),
        );
    }
    None
}

/// Whether an adapter line names a software adapter.
pub fn software_adapter(adapter: &str) -> bool {
    let a = adapter.to_ascii_lowercase();
    a.contains("swiftshader")
        || a.contains("llvmpipe")
        || a.contains("lavapipe")
        || a.contains("(cpu")
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(quantile(values, 0.5))
}

/// The figures judged across runs (the ruling's table): first frame, the median of the cold runs;
/// frame time, the median of the runs' p95; memory, the worst renderer peak across all runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Judged {
    pub first_frame_ms: Option<f64>,
    pub warm_first_frame_ms: Option<f64>,
    pub frame_p95_ms: Option<f64>,
    pub frame_median_ms: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub download_bytes: Option<u64>,
    /// Across runs: the cold first frames', the warm first frames' and the runs' p95s'.
    pub first_frame_range: Option<Range>,
    pub warm_first_frame_range: Option<Range>,
    pub frame_p95_range: Option<Range>,
    /// The main thread's TaskDuration and ScriptDuration per frame, the median over the cold and
    /// over the warm runs that drew frames: `(cold, warm)`.
    pub task_ms_per_frame: (Option<f64>, Option<f64>),
    pub script_ms_per_frame: (Option<f64>, Option<f64>),
}

/// The minimum, maximum and spread (maximum less minimum) of a figure across runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

impl Range {
    pub fn of(values: &[f64]) -> Option<Self> {
        let min = values.iter().copied().reduce(f64::min)?;
        let max = values.iter().copied().reduce(f64::max)?;
        Some(Self { min, max })
    }

    pub fn spread(&self) -> f64 {
        self.max - self.min
    }

    /// ` (min .., max .., spread ..)` in `unit`, scaled by `scale`, or nothing for one value.
    fn text(range: Option<Self>, scale: f64, unit: &str) -> String {
        match range {
            Some(r) if r.spread() > 0.0 => format!(
                " (min {:.2}{unit}, max {:.2}{unit}, spread {:.2}{unit})",
                r.min * scale,
                r.max * scale,
                r.spread() * scale
            ),
            _ => String::new(),
        }
    }

    fn json(range: Option<Self>) -> Value {
        range.map_or(
            Value::Null,
            |r| json!({ "min": r.min, "max": r.max, "spread": r.spread() }),
        )
    }
}

/// The judged figures over the valid `runs`.
pub fn judge_runs(runs: &[Run], targets: &Targets) -> Judged {
    let valid: Vec<&Run> = runs
        .iter()
        .filter(|r| run_invalid(r, targets.kind).is_none())
        .collect();
    let mut cold: Vec<f64> = valid
        .iter()
        .filter(|r| r.cold)
        .filter_map(|r| r.first_frame_ms)
        .collect();
    let mut warm: Vec<f64> = valid
        .iter()
        .filter(|r| !r.cold)
        .filter_map(|r| r.first_frame_ms)
        .collect();
    let stats: Vec<FrameStats> = valid
        .iter()
        .filter_map(|r| frame_stats(&r.intervals_ms, targets.frame_ms()))
        .collect();
    let mut p95: Vec<f64> = stats.iter().map(|s| s.p95).collect();
    let mut med: Vec<f64> = stats.iter().map(|s| s.median).collect();
    let mut cold_bytes: Vec<f64> = valid
        .iter()
        .filter(|r| r.cold)
        .map(|r| r.bytes.total() as f64)
        .collect();
    let per_frame = |cold_runs: bool, f: fn(&Run) -> Option<f64>| {
        let mut v: Vec<f64> = valid
            .iter()
            .filter(|r| r.cold == cold_runs)
            .filter_map(|r| f(r))
            .collect();
        median(&mut v)
    };
    Judged {
        first_frame_range: Range::of(&cold),
        warm_first_frame_range: Range::of(&warm),
        frame_p95_range: Range::of(&p95),
        task_ms_per_frame: (
            per_frame(true, |r| r.task_ms_per_frame),
            per_frame(false, |r| r.task_ms_per_frame),
        ),
        script_ms_per_frame: (
            per_frame(true, |r| r.script_ms_per_frame),
            per_frame(false, |r| r.script_ms_per_frame),
        ),
        first_frame_ms: median(&mut cold),
        warm_first_frame_ms: median(&mut warm),
        frame_p95_ms: median(&mut p95),
        frame_median_ms: median(&mut med),
        memory_bytes: valid.iter().filter_map(|r| r.memory.peak.renderer).max(),
        download_bytes: median(&mut cold_bytes).map(|b| b as u64),
    }
}

/// "not at 1080p" (the target's height) for a 3D run whose canvas backing store is not the
/// target's size, `--native-size` runs included.
pub fn off_size(run: &Run, targets: &Targets) -> Option<String> {
    let want = targets.canvas()?;
    (run.canvas != Some(want)).then(|| format!("not at {}p", want.1))
}

/// What the judged frame times were measured at: each valid run's quality and render scale, and
/// "not at 1080p" when any run's canvas was off the target's size.
fn measured_at(runs: &[Run], targets: &Targets) -> String {
    let valid: Vec<&Run> = runs
        .iter()
        .filter(|r| run_invalid(r, targets.kind).is_none())
        .collect();
    let mut at: Vec<String> = valid.iter().filter_map(|r| r.quality.clone()).collect();
    at.dedup();
    if let Some(off) = valid.iter().find_map(|r| off_size(r, targets)) {
        at.insert(0, off);
    }
    if at.is_empty() {
        String::new()
    } else {
        format!(", at {}", at.join("; "))
    }
}

/// The report's summary lines: each figure against its target (`within`, `PAST` or `not
/// judged`), or "software adapter: not judged" on a software adapter.
pub fn summary(runs: &[Run], targets: &Targets, refresh_ms: Option<f64>) -> Vec<String> {
    let judged = judge_runs(runs, targets);
    let software = runs
        .iter()
        .filter_map(|r| r.adapter.as_deref())
        .any(software_adapter);
    let verdict = |ok: bool| {
        if software {
            "software adapter: not judged:"
        } else if ok {
            "within"
        } else {
            "PAST  "
        }
    };
    let target = |text: String| if software { String::new() } else { text };
    let mib = |b: u64| b as f64 / f64::from(1 << 20);
    let mut lines = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        let stats = frame_stats(&run.intervals_ms, targets.frame_ms());
        let mut cb = run.callback_ms.clone();
        lines.push(format!(
            "run {} ({}): {}",
            i + 1,
            if run.cold { "cold" } else { "warm" },
            match run_invalid(run, targets.kind) {
                Some(why) => format!("invalid: {why}"),
                None => format!(
                    "{}first frame {:.2} s, {}, callback median {}, renderer peak {}, {:.2} MB",
                    off_size(run, targets).map_or(String::new(), |l| format!("{l}: ")),
                    run.first_frame_ms.unwrap_or_default() / 1000.0,
                    stats.map_or("no frame in the window".to_string(), |s| format!(
                        "frames median {:.2} ms p95 {:.2} ms",
                        s.median, s.p95
                    )),
                    median(&mut cb).map_or("none".to_string(), |m| format!("{m:.2} ms")),
                    run.memory
                        .peak
                        .renderer
                        .map_or("unavailable".to_string(), |b| format!("{:.0} MiB", mib(b))),
                    run.bytes.total() as f64 / 1e6
                ),
            }
        ));
    }
    match judged.first_frame_ms {
        Some(ms) => lines.push(format!(
            "{} first frame {:.2} s, cold median{}{}{}",
            verdict(ms / 1000.0 <= targets.first_frame_s),
            ms / 1000.0,
            Range::text(judged.first_frame_range, 0.001, " s"),
            judged
                .warm_first_frame_ms
                .map_or(String::new(), |w| format!(
                    "; warm median {:.2} s{}",
                    w / 1000.0,
                    Range::text(judged.warm_first_frame_range, 0.001, " s")
                )),
            target(format!(" (target {} s)", targets.first_frame_s))
        )),
        None => lines.push("not judged: first frame (no valid cold run)".into()),
    }
    if let Some(cold) = runs
        .iter()
        .find(|r| r.cold && run_invalid(r, targets.kind).is_none())
    {
        let at_link = cold.bytes.before_first_frame as f64 * 8.0 / (targets.link_mbit * 1e6);
        lines.push(format!(
            "bytes before the first frame {:.2} MB, {:.1} s at {} Mbit/s; the rest of the first frame is start-up work",
            cold.bytes.before_first_frame as f64 / 1e6,
            at_link,
            targets.link_mbit
        ));
    }
    let both = |(c, w): (Option<f64>, Option<f64>)| {
        let ms = |v: Option<f64>| v.map_or("none".to_string(), |v| format!("{v:.2} ms"));
        format!("cold {}, warm {}", ms(c), ms(w))
    };
    if let (Some(p95), Some(median)) = (judged.frame_p95_ms, judged.frame_median_ms) {
        match targets.frame_ms() {
            Some(target_ms) => {
                let all: Vec<f64> = runs
                    .iter()
                    .filter(|r| run_invalid(r, targets.kind).is_none())
                    .flat_map(|r| r.intervals_ms.iter().copied())
                    .collect();
                let callbacks: Vec<f64> = runs
                    .iter()
                    .filter(|r| run_invalid(r, targets.kind).is_none())
                    .flat_map(|r| r.callback_ms.iter().copied())
                    .collect();
                let stats = frame_stats(&all, Some(target_ms));
                let cb = frame_stats(&callbacks, None);
                lines.push(format!(
                    "{} frame time p95 {p95:.2} ms{}, median {median:.2} ms{}{}{}",
                    verdict(p95 <= target_ms + 0.5),
                    Range::text(judged.frame_p95_range, 1.0, " ms"),
                    measured_at(runs, targets),
                    stats.map_or(String::new(), |s| format!(
                        ", p99 {:.2} ms, worst {:.2} ms, {:.1}% over {:.2} ms",
                        s.p99,
                        s.worst,
                        s.over_share * 100.0,
                        target_ms
                    )),
                    target(format!(" (target {} fps)", targets.fps.unwrap_or_default()))
                ));
                if let (Some(stats), Some(cb)) = (stats, cb) {
                    let (task_cold, task_warm) = judged.task_ms_per_frame;
                    lines.push(format!(
                        "main thread per frame: rAF callback median {:.2} ms, p95 {:.2} ms; TaskDuration {}; ScriptDuration {}; binding limit: {}",
                        cb.median,
                        cb.p95,
                        both(judged.task_ms_per_frame),
                        both(judged.script_ms_per_frame),
                        binding_limit(
                            &stats,
                            cb.p95,
                            match (task_cold, task_warm) {
                                (Some(c), Some(w)) => Some(c.max(w)),
                                (c, w) => c.or(w),
                            },
                            refresh_ms.unwrap_or(target_ms),
                            target_ms
                        )
                    ));
                }
            }
            None => {
                lines.push(format!(
                    "frame time p95 {p95:.2} ms{}, median {median:.2} ms (no target)",
                    Range::text(judged.frame_p95_range, 1.0, " ms"),
                ));
                lines.push(format!(
                    "main thread per frame: TaskDuration {}; ScriptDuration {}",
                    both(judged.task_ms_per_frame),
                    both(judged.script_ms_per_frame),
                ));
            }
        }
    } else {
        lines.push("not judged: frame times (no valid run drew frames)".into());
    }
    match (judged.memory_bytes, targets.memory_mib) {
        (Some(bytes), Some(max)) => lines.push(format!(
            "{} tab memory {:.0} MiB, the renderer process's worst peak{}",
            verdict(mib(bytes) < max),
            mib(bytes),
            target(format!(" (target under {max:.0} MiB)"))
        )),
        (Some(bytes), None) => lines.push(format!(
            "tab memory {:.0} MiB, the renderer process's worst peak (no target)",
            mib(bytes)
        )),
        (None, _) => {
            lines.push("not judged: tab memory (the renderer's footprint was unavailable)".into())
        }
    }
    let gpu = runs.iter().filter_map(|r| r.memory.peak.gpu).max();
    let wasm = runs.iter().filter_map(|r| r.memory.peak.wasm).max();
    let js = runs.iter().filter_map(|r| r.memory.peak.js_heap).max();
    let show =
        |b: Option<u64>| b.map_or("unavailable".to_string(), |b| format!("{:.0} MiB", mib(b)));
    lines.push(format!(
        "beside it: GPU process peak {}, main-realm WebAssembly memories peak {}, JS heap peak {} (a person decides whether the GPU process counts toward the target)",
        show(gpu),
        show(wasm),
        show(js)
    ));
    if let Some(bytes) = judged.download_bytes {
        lines.push(match targets.download_mb {
            Some(max) => format!(
                "{} download {:.2} MB as served, cold median{}",
                verdict(bytes as f64 / 1e6 < max),
                bytes as f64 / 1e6,
                target(format!(" (target under {max} MB compressed)"))
            ),
            None => format!(
                "download {:.2} MB as served, cold median (no target)",
                bytes as f64 / 1e6
            ),
        });
    }
    lines
}

/// The probe the page runs before its own scripts: rAF intervals and the time spent in each
/// frame's callbacks (from the first callback's start to the last one's end), and a way to clear
/// them for the measured window.
const FRAME_PROBE: &str = r#"(() => {
  const intervals = [], callbacks = [];
  let last = null, frameStart = null, frameEnd = null;
  const raf = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (cb) => raf((now) => {
    if (frameStart === null) frameStart = performance.now();
    try { cb(now); } finally { frameEnd = performance.now(); }
  });
  const tick = (now) => {
    if (last !== null) intervals.push(now - last);
    if (frameStart !== null) callbacks.push(frameEnd - frameStart);
    frameStart = null; frameEnd = null; last = now;
    if (intervals.length > 200000) { intervals.shift(); callbacks.shift(); }
    raf(tick);
  };
  raf(tick);
  window.__eucBudget = {
    intervals, callbacks, hidden: false, unfocused: false,
    clear() { intervals.length = 0; callbacks.length = 0; this.hidden = false; this.unfocused = false; },
  };
  document.addEventListener("visibilitychange", () => { if (document.visibilityState !== "visible") window.__eucBudget.hidden = true; });
  window.addEventListener("blur", () => { window.__eucBudget.unfocused = true; });
})();"#;

/// The display's size in CSS pixels and its device scale, on the blank page.
const DISPLAY_PROBE: &str =
    "({ width: screen.width, height: screen.height, device_scale: devicePixelRatio })";

/// The display's refresh interval, from rAF on a blank page, in ms.
const REFRESH_PROBE: &str = "new Promise((ok) => { const t = []; let last = null; const f = (now) => { if (last !== null) t.push(now - last); last = now; if (t.length < 120) requestAnimationFrame(f); else { t.sort((a, b) => a - b); ok(t[60]); } }; requestAnimationFrame(f); })";

/// Whether the page still shows euc_client's loading line (`#euc-status`).
const LOADING_PROBE: &str = "document.getElementById('euc-status') !== null";

/// The page's first-frame mark, if set: its `startTime`, ms from navigation.
const MARK_PROBE: &str = "(() => { const m = performance.getEntriesByName('euc:first-frame'); return m.length ? m[0].startTime : null; })()";

/// The canvas's backing size.
const CANVAS_PROBE: &str = "(() => { const c = document.querySelector('canvas'); return c ? [c.width, c.height] : null; })()";

fn wait(ms: u128) -> String {
    format!("new Promise((ok) => setTimeout(() => ok(0), {ms}))")
}

/// One of `Performance.getMetrics`' values.
fn metric(metrics: &Value, name: &str) -> Option<f64> {
    metrics["metrics"]
        .as_array()?
        .iter()
        .find(|m| m["name"] == name)?["value"]
        .as_f64()
}

/// The footprint of process `pid` from the OS, in bytes, and the figure's name.
fn process_footprint(pid: u64) -> Option<(u64, &'static str)> {
    if cfg!(target_os = "linux") {
        let text = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        let kib: u64 = text
            .lines()
            .filter(|l| l.starts_with("Private_Clean:") || l.starts_with("Private_Dirty:"))
            .filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            .sum();
        return Some((kib * 1024, "private memory (/proc smaps_rollup)"));
    }
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let kib: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        return Some((kib * 1024, "resident set (ps)"));
    }
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let field = text.trim().rsplit("\",\"").next()?;
        let kib: u64 = field
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()?;
        return Some((kib * 1024, "working set (tasklist)"));
    }
    None
}

/// The renderer and GPU processes' footprints, from the browser's process list and the OS.
fn process_memory(browser: &mut Page) -> (Option<u64>, Option<u64>, String) {
    let Ok(info) = browser.call("SystemInfo.getProcessInfo", json!({})) else {
        return (None, None, "unavailable (no process list)".into());
    };
    let mut renderer = None;
    let mut gpu = None;
    let mut source = "unavailable (the OS gave no figure)".to_string();
    for process in info["processInfo"].as_array().into_iter().flatten() {
        let Some(pid) = process["id"].as_u64() else {
            continue;
        };
        let Some((bytes, how)) = process_footprint(pid) else {
            continue;
        };
        source = how.to_string();
        match process["type"].as_str() {
            // One page: the largest renderer is the tab's.
            Some("renderer") => renderer = Some(renderer.map_or(bytes, |r: u64| r.max(bytes))),
            Some("GPU") | Some("gpu-process") | Some("gpu") => gpu = Some(bytes),
            _ => {}
        }
    }
    (renderer, gpu, source)
}

/// One memory sample of the page and its processes.
fn sample_memory(page: &mut Page, browser: &mut Page, source: &mut String) -> MemorySample {
    let js_heap = page
        .call("Performance.getMetrics", json!({}))
        .ok()
        .and_then(|m| metric(&m, "JSHeapUsedSize"))
        .map(|v| v as u64);
    let (renderer, gpu, how) = process_memory(browser);
    *source = how;
    MemorySample {
        wasm: None,
        js_heap,
        renderer,
        gpu,
    }
}

/// The page's WebAssembly linear memories, in bytes: every live `WebAssembly.Memory`'s buffer.
/// A linear memory never shrinks, so one reading at the window's end is its peak. Read once, not
/// every second, because `Runtime.queryObjects` walks the heap and would stall frames.
fn wasm_memory(page: &mut Page) -> Option<u64> {
    let prototype = page
        .call(
            "Runtime.evaluate",
            json!({ "expression": "WebAssembly.Memory.prototype" }),
        )
        .ok()?;
    let prototype = prototype["result"]["objectId"].as_str()?.to_string();
    let found = page
        .call(
            "Runtime.queryObjects",
            json!({ "prototypeObjectId": prototype }),
        )
        .ok()?;
    let memories = found["objects"]["objectId"].as_str()?.to_string();
    let total = page
        .call(
            "Runtime.callFunctionOn",
            json!({
                "objectId": memories,
                "functionDeclaration": "function () { return this.reduce((n, m) => n + m.buffer.byteLength, 0); }",
                "returnByValue": true,
            }),
        )
        .ok()?;
    total["result"]["value"].as_f64().map(|v| v as u64)
}

/// Plays one load (`cold`: navigate a fresh browser's page; otherwise reload it) and measures
/// it.
fn measure(
    page: &mut Page,
    browser: &mut Page,
    url: &str,
    args: &Args,
    cold: bool,
) -> Result<Run, String> {
    page.events.clear();
    let mut run = Run {
        cold,
        ..Run::default()
    };
    if cold {
        page.call("Page.navigate", json!({ "url": url }))?;
    } else {
        page.call("Page.reload", json!({ "ignoreCache": false }))?;
    }
    let started = Instant::now();
    let mut samples = Vec::new();
    let mut source = String::new();
    let mut loading_seen = false;
    loop {
        if let Some(ms) = evaluate(page, MARK_PROBE).ok().and_then(|v| v.as_f64()) {
            run.first_frame_ms = Some(ms);
            break;
        }
        run.errors = page_errors(&page.events);
        if !run.errors.is_empty() || started.elapsed() > Duration::from_secs(START_LIMIT_S) {
            return Ok(run);
        }
        // euc_client removes the loading line and sets the mark in one call, so a page whose
        // loading line went without a mark was built before VER-52: stop rather than wait.
        let loading = evaluate(page, LOADING_PROBE).ok().and_then(|v| v.as_bool());
        if loading == Some(false) && loading_seen {
            if evaluate(page, MARK_PROBE)
                .ok()
                .and_then(|v| v.as_f64())
                .is_none()
            {
                println!("web budget: the page started without the {FIRST_FRAME_MARK} mark; is its build older than VER-52?");
                return Ok(run);
            }
            continue;
        }
        loading_seen |= loading == Some(true);
        samples.push(sample_memory(page, browser, &mut source));
        evaluate(page, &wait(SAMPLE.as_millis()))?;
    }
    // The first frame on CDP's monotonic clock: the document's request plus the mark.
    let doc_at = page
        .events
        .iter()
        .find(|e| e["method"] == "Network.requestWillBeSent" && e["params"]["type"] == "Document")
        .and_then(|e| e["params"]["timestamp"].as_f64());
    let first_frame_at = doc_at
        .zip(run.first_frame_ms)
        .map(|(t, ms)| t + ms / 1000.0);
    println!(
        "web budget: {} load: first frame after {:.2} s; settling {} s, then measuring {} s",
        if cold { "cold" } else { "warm" },
        run.first_frame_ms.unwrap_or_default() / 1000.0,
        args.settle_s,
        args.window_s
    );
    for _ in 0..args.settle_s {
        samples.push(sample_memory(page, browser, &mut source));
        evaluate(page, &wait(SAMPLE.as_millis()))?;
    }
    evaluate(page, "window.__eucBudget.clear()")?;
    let before = page.call("Performance.getMetrics", json!({}))?;
    for _ in 0..args.window_s {
        samples.push(sample_memory(page, browser, &mut source));
        evaluate(page, &wait(SAMPLE.as_millis()))?;
    }
    let after = page.call("Performance.getMetrics", json!({}))?;
    let probe = evaluate(
        page,
        "({ intervals: window.__eucBudget.intervals.slice(), callbacks: window.__eucBudget.callbacks.slice(), hidden: window.__eucBudget.hidden || document.visibilityState !== 'visible', unfocused: window.__eucBudget.unfocused || !document.hasFocus() })",
    )?;
    let numbers = |v: &Value| -> Vec<f64> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .collect()
    };
    run.intervals_ms = numbers(&probe["intervals"]);
    run.callback_ms = numbers(&probe["callbacks"]);
    run.hidden = probe["hidden"].as_bool().unwrap_or(false);
    // Headless has no focus to lose.
    run.unfocused = !args.headless && probe["unfocused"].as_bool().unwrap_or(false);
    // After the probe is read: `queryObjects` forces a garbage collection, whose stall must never
    // be a measured frame.
    let wasm = wasm_memory(page);
    // Per frame, so nothing when the window drew none.
    let frames = run.intervals_ms.len() as f64;
    let delta = |name: &str| {
        metric(&after, name)
            .zip(metric(&before, name))
            .filter(|_| frames > 0.0)
            .map(|(a, b)| (a - b) * 1000.0 / frames)
    };
    run.task_ms_per_frame = delta("TaskDuration");
    run.script_ms_per_frame = delta("ScriptDuration");
    run.memory = memory_figures(&samples);
    run.memory.peak.wasm = wasm;
    run.memory.end.wasm = wasm;
    run.memory_source = source;
    run.bytes = split_bytes(&page.events, first_frame_at);
    run.canvas = evaluate(page, CANVAS_PROBE).ok().and_then(|v| {
        let a = v.as_array()?;
        Some((a.first()?.as_u64()? as u32, a.get(1)?.as_u64()? as u32))
    });
    let lines = console_lines(&page.events);
    let after_prefix = |prefix: &str| {
        lines
            .iter()
            .filter(|l| !l.starts_with("euc: gpu adapter retry"))
            .find_map(|l| l.strip_prefix(prefix))
            .map(str::to_string)
    };
    run.backend = after_prefix("euc: gpu backend ");
    run.adapter = after_prefix("euc: gpu adapter ");
    run.content = after_prefix("euc: content package ");
    run.quality = after_prefix(QUALITY_LINE);
    run.errors = page_errors(&page.events);
    Ok(run)
}

/// The machine's fingerprint, for the report's header. `command_line` is Chrome's own answer, which it gives only when
/// started with `--enable-automation`; the caller adds `launch_args`, what xtask passed, and
/// `display`.
fn fingerprint(browser: &mut Page, exe: &Path, found: Found, args: &Args) -> Value {
    let info = browser
        .call("SystemInfo.getInfo", json!({}))
        .unwrap_or(Value::Null);
    let version = browser
        .call("Browser.getVersion", json!({}))
        .unwrap_or(Value::Null);
    let command = browser
        .call("Browser.getBrowserCommandLine", json!({}))
        .unwrap_or(Value::Null);
    let engine = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    json!({
        "os": std::env::consts::OS,
        "os_version": os_version(),
        "arch": std::env::consts::ARCH,
        "cpu": match &info["cpuInfo"] {
            Value::Null => cpu_name().map_or(Value::Null, Value::String),
            given => given.clone(),
        },
        "gpu": { "devices": info["gpu"]["devices"].clone(), "driver_bug_workarounds": Value::Null },
        "model": { "name": info["modelName"].clone(), "version": info["modelVersion"].clone() },
        "browser": {
            "path": exe.display().to_string(),
            "found": format!("{found:?}"),
            "product": version["product"].clone(),
            "user_agent": version["userAgent"].clone(),
            "command_line": command["arguments"].clone(),
        },
        "power": power_source(),
        "engine": {
            "commit": engine(&["rev-parse", "HEAD"]),
            "dirty": engine(&["status", "--porcelain"]).is_some_and(|s| !s.is_empty()),
        },
        "headed": !args.headless,
        "played": args.played,
    })
}

/// The CPU's name from the OS, where Chrome's SystemInfo gives none.
fn cpu_name() -> Option<String> {
    if cfg!(target_os = "linux") {
        let info = fs::read_to_string("/proc/cpuinfo").ok()?;
        info.lines()
            .find_map(|l| l.strip_prefix("model name"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, name)| name.trim().to_string())
    } else if cfg!(target_os = "macos") {
        let out = std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    } else {
        std::env::var("PROCESSOR_IDENTIFIER").ok()
    }
}

fn os_version() -> Option<String> {
    if cfg!(target_os = "linux") {
        return fs::read_to_string("/etc/os-release").ok().and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_string())
        });
    }
    let (cmd, a): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("sw_vers", &["-productVersion"])
    } else {
        ("cmd", &["/C", "ver"])
    };
    std::process::Command::new(cmd)
        .args(a)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Mains or battery, where the OS says; "unknown" otherwise.
fn power_source() -> String {
    if cfg!(target_os = "linux") {
        let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
            return "unknown".into();
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = fs::read_to_string(path.join("type")).unwrap_or_default();
            if kind.trim() == "Mains" {
                let online = fs::read_to_string(path.join("online")).unwrap_or_default();
                return if online.trim() == "1" {
                    "mains"
                } else {
                    "battery"
                }
                .into();
            }
        }
        return "unknown".into();
    }
    if cfg!(target_os = "macos")
        && let Ok(out) = std::process::Command::new("pmset")
            .args(["-g", "batt"])
            .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        if text.contains("AC Power") {
            return "mains".into();
        }
        if text.contains("Battery Power") {
            return "battery".into();
        }
    }
    "unknown".into()
}

/// The site's files and sizes, for the report.
fn site_files(site: &Path) -> Vec<Value> {
    let mut files = Vec::new();
    let mut stack = vec![site.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(meta) = entry.metadata() {
                let name = path
                    .strip_prefix(site)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                files.push(json!({ "path": name, "bytes": meta.len() }));
            }
        }
    }
    files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    files
}

fn run_json(run: &Run, targets: &Targets) -> Value {
    let stats = frame_stats(&run.intervals_ms, targets.frame_ms());
    let cb = frame_stats(&run.callback_ms, None);
    let mem = |s: &MemorySample| json!({ "wasm": s.wasm, "js_heap": s.js_heap, "renderer": s.renderer, "gpu": s.gpu });
    json!({
        "cold": run.cold,
        "invalid": run_invalid(run, targets.kind),
        "first_frame_ms": run.first_frame_ms,
        "frames": stats.map(|s| json!({ "count": s.count, "median_ms": s.median, "p95_ms": s.p95, "p99_ms": s.p99, "worst_ms": s.worst, "over_target_share": s.over_share })),
        "callback": cb.map(|s| json!({ "median_ms": s.median, "p95_ms": s.p95 })),
        "task_ms_per_frame": run.task_ms_per_frame,
        "script_ms_per_frame": run.script_ms_per_frame,
        "memory": { "peak": mem(&run.memory.peak), "end": mem(&run.memory.end), "source": run.memory_source },
        "bytes": { "before_first_frame": run.bytes.before_first_frame, "after_first_frame": run.bytes.after_first_frame, "by_kind": run.bytes.by_kind },
        "backend": run.backend,
        "adapter": run.adapter,
        "content": run.content,
        "quality": run.quality,
        "canvas": run.canvas.map(|(w, h)| json!([w, h])),
        "hidden": run.hidden,
        "unfocused": run.unfocused,
        "errors": run.errors,
    })
}

/// The report: schema, fingerprint, parameters, settings, runs and summary.
pub fn report(
    fingerprint: Value,
    args: &Args,
    targets: &Targets,
    settings: &BTreeMap<String, f64>,
    refresh_ms: Option<f64>,
    site: Option<Vec<Value>>,
    runs: &[Run],
) -> Value {
    let judged = judge_runs(runs, targets);
    json!({
        "schema": SCHEMA,
        "fingerprint": fingerprint,
        "display": { "refresh_ms": refresh_ms },
        "link": { "mbit": targets.link_mbit, "rtt_ms": targets.link_rtt_ms, "server": if args.url.is_some() { "the URL's host" } else { "loopback HTTP/1.1, emulated link" } },
        "parameters": {
            "targets": match targets.kind { Kind::ThreeD => "3d", Kind::TwoD => "2d" },
            "runs": args.runs, "warm": args.warm, "settle_s": args.settle_s, "window_s": args.window_s,
            "headless": args.headless, "native_size": args.native_size, "played": args.played,
            "site": args.site.as_ref().map(|p| p.display().to_string()), "url": args.url,
        },
        "settings": settings,
        "site_files": site,
        "runs": runs.iter().map(|r| run_json(r, targets)).collect::<Vec<_>>(),
        "judged": {
            "first_frame_ms": judged.first_frame_ms,
            "warm_first_frame_ms": judged.warm_first_frame_ms,
            "frame_p95_ms": judged.frame_p95_ms,
            "frame_median_ms": judged.frame_median_ms,
            "memory_bytes": judged.memory_bytes,
            "download_bytes": judged.download_bytes,
            "first_frame_range_ms": Range::json(judged.first_frame_range),
            "warm_first_frame_range_ms": Range::json(judged.warm_first_frame_range),
            "frame_p95_range_ms": Range::json(judged.frame_p95_range),
            "task_ms_per_frame": { "cold": judged.task_ms_per_frame.0, "warm": judged.task_ms_per_frame.1 },
            "script_ms_per_frame": { "cold": judged.script_ms_per_frame.0, "warm": judged.script_ms_per_frame.1 },
        },
        "summary": summary(runs, targets, refresh_ms),
    })
}

/// The run's folder: `--out`, or `<target>/web-budget/<UTC stamp>/`.
pub fn out_dir(args: &Args, target: &Path) -> PathBuf {
    args.out.clone().unwrap_or_else(|| {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        target.join("web-budget").join(format!("{secs}"))
    })
}

/// What a whole budget run leaves.
pub struct Outcome {
    pub dir: PathBuf,
    pub summary: Vec<String>,
    /// Why the run failed as a run (not a missed target), if it did.
    pub failed: Option<String>,
}

/// Runs the budget: `args.runs` cold loads, each in a fresh browser and profile, then
/// `args.warm` warm loads, reloads in the last cold run's browser.
pub fn run(project: &Path, args: &Args, target: &Path) -> Result<Outcome, String> {
    let (targets, settings) = Targets::load(project, args.kind)?;
    let (exe, found) = crate::cdp::find_chrome(args.allow_chromium).ok_or(
        "no desktop Chrome: install Google Chrome stable, or set CHROME; --allow-chromium takes another Chromium",
    )?;
    let url = match (&args.url, &args.site) {
        (Some(url), _) => url.clone(),
        (None, Some(site)) => {
            let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .map_err(|err| format!("could not listen on loopback: {err}"))?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            let root = site.clone();
            std::thread::spawn(move || listen_with(&listener, &root, false, Caching::Static));
            format!("http://127.0.0.1:{port}/")
        }
        (None, None) => return Err("web-budget: no site".into()),
    };
    let size = match (args.native_size, targets.canvas()) {
        (false, Some(size)) => size,
        _ => (1280, 720),
    };
    let dir = out_dir(args, target);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    println!(
        "== web budget: {url} in {} ({found:?}, {}), {} cold and {} warm runs",
        exe.display(),
        if args.headless { "headless" } else { "headed" },
        args.runs,
        args.warm
    );
    // The headless self-check runs on SwiftShader; a person's run leaves the GPU to Chrome.
    let launch = Launch {
        headed: !args.headless,
        real_gpu: !args.headless,
    };
    let extra: &[&str] = if args.headless {
        &[
            "--use-angle=vulkan",
            "--enable-features=Vulkan",
            "--enable-unsafe-webgpu",
        ]
    } else {
        &[]
    };
    let mut runs = Vec::new();
    let mut fingerprint_json = Value::Null;
    let mut refresh_ms = None;
    let mut console = Vec::new();
    let mut no_shot = false;
    for cold in 0..args.runs {
        let browser = Browser::launch_with(&exe, size, extra, launch)?;
        let mut page = browser.page()?;
        let mut target_page = browser.browser_target()?;
        for domain in [
            "Runtime.enable",
            "Log.enable",
            "Page.enable",
            "Network.enable",
        ] {
            page.call(domain, json!({}))?;
        }
        page.call("Performance.enable", json!({}))?;
        if refresh_ms.is_none() {
            refresh_ms = evaluate(&mut page, REFRESH_PROBE)
                .ok()
                .and_then(|v| v.as_f64());
            let display = evaluate(&mut page, DISPLAY_PROBE).unwrap_or(Value::Null);
            fingerprint_json = fingerprint(&mut target_page, &exe, found, args);
            fingerprint_json["display"] = display;
            fingerprint_json["browser"]["launch_args"] = json!(browser.args());
        }
        let bytes_per_s = targets.link_mbit * 1e6 / 8.0;
        page.call(
            "Network.emulateNetworkConditions",
            json!({ "offline": false, "latency": targets.link_rtt_ms, "downloadThroughput": bytes_per_s, "uploadThroughput": bytes_per_s }),
        )?;
        if !args.native_size {
            page.call(
                "Emulation.setDeviceMetricsOverride",
                json!({ "width": size.0, "height": size.1, "deviceScaleFactor": 1, "mobile": false }),
            )?;
        }
        page.call(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": args.headless }),
        )?;
        page.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": FRAME_PROBE }),
        )?;
        let measured = measure(&mut page, &mut target_page, &url, args, true)?;
        console.extend(console_lines(&page.events));
        println!(
            "web budget: cold run {}: {}",
            cold + 1,
            run_line(&measured, &targets)
        );
        runs.push(measured);
        if cold + 1 == args.runs {
            for warm in 0..args.warm {
                let measured = measure(&mut page, &mut target_page, &url, args, false)?;
                console.extend(console_lines(&page.events));
                println!(
                    "web budget: warm run {}: {}",
                    warm + 1,
                    run_line(&measured, &targets)
                );
                runs.push(measured);
            }
            // One screenshot at the end of the window (VER-32 ruling Q2: sunlit surfaces).
            let shot = page
                .call("Page.captureScreenshot", json!({ "format": "png" }))
                .ok()
                .and_then(|png| crate::web::base64_decode(png["data"].as_str().unwrap_or("")))
                .is_some_and(|bytes| fs::write(dir.join("shot.png"), bytes).is_ok());
            if !shot {
                no_shot = true;
            }
        }
    }
    let site = args.site.as_deref().map(site_files);
    let mut report = report(
        fingerprint_json,
        args,
        &targets,
        &settings,
        refresh_ms,
        site,
        &runs,
    );
    let mut summary: Vec<String> = report["summary"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().map(str::to_string))
        .collect();
    if no_shot {
        let line = "no screenshot: Chrome gave none at the window's end".to_string();
        if let Some(lines) = report["summary"].as_array_mut() {
            lines.push(Value::String(line.clone()));
        }
        summary.push(line);
    }
    let pretty = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    fs::write(dir.join("report.json"), pretty).map_err(|e| format!("{}: {e}", dir.display()))?;
    fs::write(dir.join("summary.txt"), summary.join("\n") + "\n")
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    fs::write(dir.join("console.log"), console.join("\n") + "\n")
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let failed = runs
        .iter()
        .find_map(|r| run_invalid(r, targets.kind))
        .map(|why| format!("web budget: a run failed: {why}"));
    Ok(Outcome {
        dir,
        summary,
        failed,
    })
}

fn run_line(run: &Run, targets: &Targets) -> String {
    match run_invalid(run, targets.kind) {
        Some(why) => format!("invalid: {why}"),
        None => format!(
            "{}first frame {:.2} s, {} frames, {:.2} MB",
            off_size(run, targets).map_or(String::new(), |l| format!("{l}: ")),
            run.first_frame_ms.unwrap_or_default() / 1000.0,
            run.intervals_ms.len(),
            run.bytes.total() as f64 / 1e6
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(key: &str) -> Option<f64> {
        Some(match key {
            LINK_MBIT => 50.0,
            LINK_RTT_MS => 20.0,
            FIRST_FRAME_3D_S => 10.0,
            FPS_3D => 60.0,
            CANVAS_HEIGHT_3D_PX => 1080.0,
            TAB_MEMORY_3D_MIB => 2048.0,
            DOWNLOAD_2D_MB => 5.0,
            FIRST_FRAME_2D_S => 3.0,
            _ => return None,
        })
    }

    fn three_d() -> Targets {
        Targets::from_lookup(Kind::ThreeD, &lookup).unwrap()
    }

    fn good_run(cold: bool, first_frame_ms: f64) -> Run {
        Run {
            cold,
            first_frame_ms: Some(first_frame_ms),
            intervals_ms: vec![16.6; 600],
            callback_ms: vec![4.0; 600],
            memory: MemoryFigures {
                peak: MemorySample {
                    wasm: Some(600 << 20),
                    js_heap: Some(40 << 20),
                    renderer: Some(1200 << 20),
                    gpu: Some(900 << 20),
                },
                end: MemorySample::default(),
            },
            backend: Some("webgpu".into()),
            adapter: Some("nvidia ada (discrete)".into()),
            canvas: Some((1920, 1080)),
            ..Run::default()
        }
    }

    #[test]
    fn frame_statistics_from_known_intervals() {
        let mut intervals = vec![16.0; 90];
        intervals.extend([20.0; 8]);
        intervals.extend([50.0, 100.0]);
        let s = frame_stats(&intervals, Some(1000.0 / 60.0)).unwrap();
        assert_eq!(s.count, 100);
        assert_eq!(s.median, 16.0);
        assert_eq!(s.p95, 20.0);
        assert_eq!(s.p99, 50.0);
        assert_eq!(s.worst, 100.0);
        assert!((s.over_share - 0.10).abs() < 1e-9, "{}", s.over_share);
        assert_eq!(frame_stats(&[f64::NAN], None), None);
        assert_eq!(frame_stats(&[1.0], None).unwrap().over_share, 0.0);
    }

    #[test]
    fn first_frame_bytes_split_at_the_mark() {
        let response = |id: &str, url: &str, status: u64| json!({ "method": "Network.responseReceived", "params": { "requestId": id, "response": { "url": url, "status": status } } });
        let done = |id: &str, at: f64, n: f64| json!({ "method": "Network.loadingFinished", "params": { "requestId": id, "timestamp": at, "encodedDataLength": n } });
        let events = vec![
            response("1", "http://h/", 200),
            done("1", 1.0, 1_000.0),
            response("2", "http://h/game.0123456789abcdef_bg.wasm", 200),
            done("2", 2.0, 5_000.0),
            response("3", "http://h/content.0123456789abcdef.mpak", 206),
            done("3", 3.0, 7_000.0),
            response("4", "http://h/content.0123456789abcdef.mpak", 206),
            done("4", 9.0, 11_000.0),
        ];
        let bytes = split_bytes(&events, Some(5.0));
        assert_eq!(bytes.before_first_frame, 13_000);
        assert_eq!(bytes.after_first_frame, 11_000);
        assert_eq!(bytes.by_kind["page and JS"], 1_000);
        assert_eq!(bytes.by_kind["wasm"], 5_000);
        assert_eq!(bytes.by_kind["range chunks"], 18_000);
        assert_eq!(split_bytes(&events, None).before_first_frame, 24_000);
    }

    /// The targets come from the project's settings, and a project's `config/verification.ron`
    /// overrides a key.
    #[test]
    fn figures_are_judged_against_the_settings_targets() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (declared, used) = Targets::load(&root, Kind::ThreeD).unwrap();
        assert_eq!(declared, three_d());
        assert_eq!(used[FPS_3D], 60.0);
        // A project that sets its own first-frame target.
        let project =
            std::env::temp_dir().join(format!("euc-web-budget-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&project);
        fs::create_dir_all(project.join("config")).unwrap();
        for entry in ["docs", "engine"] {
            let from = root.join(entry);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&from, project.join(entry)).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&from, project.join(entry)).unwrap();
        }
        fs::write(
            project.join("config/verification.ron"),
            "{\"verify.web.first_frame_3d_s\": 6.0}\n",
        )
        .unwrap();
        let (overridden, _) = Targets::load(&project, Kind::ThreeD).unwrap();
        let _ = fs::remove_dir_all(&project);
        assert_eq!(overridden.first_frame_s, 6.0);
        let lines = summary(&[good_run(true, 7_000.0)], &overridden, Some(16.6));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("PAST   first frame 7.00 s")),
            "{lines:?}"
        );
        let lines = summary(&[good_run(true, 7_000.0)], &three_d(), Some(16.6));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("within first frame 7.00 s")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("within frame time p95 16.60")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("within tab memory 1200 MiB")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("binding limit: none")),
            "{lines:?}"
        );
        // A key the settings do not declare is an error, never a number written here.
        assert!(Targets::from_lookup(Kind::ThreeD, &|_| None).is_err());
    }

    #[test]
    fn the_binding_limit_names_the_main_thread_or_the_gpu() {
        let slow = frame_stats(&[33.3; 100], Some(16.67)).unwrap();
        assert!(binding_limit(&slow, 30.0, None, 16.67, 16.67).starts_with("the main thread"));
        assert!(binding_limit(&slow, 5.0, None, 16.67, 16.67).starts_with("the GPU or present"));
        assert!(binding_limit(&slow, 5.0, None, 33.3, 16.67).starts_with("the display's refresh"));
        // A small callback but large task time: work outside rAF binds, not the GPU.
        assert!(binding_limit(&slow, 5.0, Some(30.0), 16.67, 16.67)
            .starts_with("the main thread (CPU): work outside"));
        assert!(
            binding_limit(&slow, 5.0, Some(6.0), 16.67, 16.67).starts_with("the GPU or present")
        );
    }

    #[test]
    fn a_run_off_the_target_canvas_is_labelled_not_at_1080p() {
        let mut run = good_run(true, 7_000.0);
        run.canvas = Some((1920, 1080));
        run.quality = Some("High, render scale 1.00".into());
        assert_eq!(off_size(&run, &three_d()), None);
        let lines = summary(std::slice::from_ref(&run), &three_d(), None);
        let frame = lines.iter().find(|l| l.contains("frame time p95")).unwrap();
        assert!(frame.contains("at High, render scale 1.00"), "{frame}");
        assert!(!frame.contains("not at 1080p"), "{frame}");
        run.canvas = Some((1280, 720));
        assert_eq!(off_size(&run, &three_d()).as_deref(), Some("not at 1080p"));
        let lines = summary(&[run.clone()], &three_d(), None);
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("run 1 (cold): not at 1080p: ")),
            "{lines:?}"
        );
        let frame = lines.iter().find(|l| l.contains("frame time p95")).unwrap();
        assert!(frame.contains("at not at 1080p; High"), "{frame}");
        assert!(run_line(&run, &three_d()).starts_with("not at 1080p: "));
    }

    #[test]
    fn the_summary_gives_the_spread_across_runs() {
        let mut runs = vec![
            good_run(true, 6_000.0),
            good_run(true, 8_000.0),
            good_run(true, 7_000.0),
        ];
        runs.push(good_run(false, 2_000.0));
        runs.push(good_run(false, 3_000.0));
        runs.push(good_run(false, 2_500.0));
        for (i, run) in runs.iter_mut().enumerate() {
            run.intervals_ms = vec![16.0 + i as f64; 50];
            run.task_ms_per_frame = Some(4.0 + i as f64);
        }
        let judged = judge_runs(&runs, &three_d());
        let r = judged.first_frame_range.unwrap();
        assert_eq!((r.min, r.max, r.spread()), (6_000.0, 8_000.0, 2_000.0));
        assert_eq!(judged.warm_first_frame_range.unwrap().spread(), 1_000.0);
        assert_eq!(judged.frame_p95_range.unwrap().spread(), 5.0);
        assert_eq!(judged.task_ms_per_frame, (Some(5.0), Some(8.0)));
        let lines = summary(&runs, &three_d(), None);
        let first = lines
            .iter()
            .find(|l| l.contains("first frame 7.00 s, cold median"))
            .unwrap();
        assert!(
            first.contains("(min 6.00 s, max 8.00 s, spread 2.00 s)"),
            "{first}"
        );
        assert!(
            first.contains("warm median 2.50 s (min 2.00 s, max 3.00 s, spread 1.00 s)"),
            "{first}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("p95 19.00 ms (min 16.00 ms, max 21.00 ms, spread 5.00 ms)")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("TaskDuration cold 5.00 ms, warm 8.00 ms")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_software_adapter_is_not_judged() {
        let mut run = good_run(true, 30_000.0);
        run.adapter = Some(
            "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver) (cpu)"
                .into(),
        );
        let lines = summary(&[run], &three_d(), None);
        let judged: Vec<_> = lines
            .iter()
            .filter(|l| l.contains("first frame 30.00") && !l.starts_with("run "))
            .collect();
        assert_eq!(judged.len(), 1, "{lines:?}");
        assert!(
            judged[0].starts_with("software adapter: not judged:"),
            "{lines:?}"
        );
        assert!(!judged[0].contains("target"), "{lines:?}");
        assert!(!lines.iter().any(|l| l.starts_with("PAST")), "{lines:?}");
    }

    #[test]
    fn a_hidden_page_invalidates_the_run() {
        let mut run = good_run(true, 7_000.0);
        run.hidden = true;
        assert!(run_invalid(&run, Kind::ThreeD).unwrap().contains("hidden"));
        let lines = summary(&[run], &three_d(), None);
        assert!(lines[0].contains("invalid"), "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("not judged: first frame")),
            "{lines:?}"
        );
        let mut run = good_run(true, 7_000.0);
        run.unfocused = true;
        assert!(run_invalid(&run, Kind::ThreeD).unwrap().contains("focus"));
    }

    #[test]
    fn a_gl_backend_fails_a_3d_run() {
        let mut run = good_run(true, 7_000.0);
        run.backend = Some("gl".into());
        assert!(run_invalid(&run, Kind::ThreeD).unwrap().contains("WebGL2"));
        assert_eq!(run_invalid(&run, Kind::TwoD), None);
        let mut run = good_run(true, 7_000.0);
        run.first_frame_ms = None;
        assert!(run_invalid(&run, Kind::TwoD)
            .unwrap()
            .contains(FIRST_FRAME_MARK));
    }

    #[test]
    fn the_judged_values_are_the_cold_median_the_median_p95_and_the_worst_peak() {
        let mut runs = vec![
            good_run(true, 8_000.0),
            good_run(true, 6_000.0),
            good_run(true, 9_000.0),
            good_run(false, 2_000.0),
        ];
        runs[1].memory.peak.renderer = Some(1900 << 20);
        runs[2].intervals_ms = vec![20.0; 600];
        let judged = judge_runs(&runs, &three_d());
        assert_eq!(judged.first_frame_ms, Some(8_000.0));
        assert_eq!(judged.warm_first_frame_ms, Some(2_000.0));
        assert_eq!(judged.frame_p95_ms, Some(16.6));
        assert_eq!(judged.memory_bytes, Some(1900 << 20));
    }

    #[test]
    fn the_report_matches_its_schema() {
        let targets = three_d();
        let settings: BTreeMap<String, f64> = [(FPS_3D.to_string(), 60.0)].into();
        let args = Args {
            site: Some("site".into()),
            ..Args::default()
        };
        let report = report(
            json!({ "os": "linux" }),
            &args,
            &targets,
            &settings,
            Some(16.6),
            Some(vec![json!({ "path": "index.html", "bytes": 10 })]),
            &[good_run(true, 7_000.0), good_run(false, 2_000.0)],
        );
        assert_eq!(report["schema"], SCHEMA);
        for key in [
            "fingerprint",
            "display",
            "link",
            "parameters",
            "settings",
            "site_files",
            "runs",
            "judged",
            "summary",
        ] {
            assert!(!report[key].is_null(), "{key} missing");
        }
        assert_eq!(report["runs"].as_array().unwrap().len(), 2);
        let run = &report["runs"][0];
        for key in [
            "cold",
            "first_frame_ms",
            "frames",
            "callback",
            "memory",
            "bytes",
            "backend",
            "adapter",
            "canvas",
            "hidden",
            "unfocused",
        ] {
            assert!(run.get(key).is_some(), "run.{key} missing");
        }
        assert_eq!(run["frames"]["count"], 600);
        assert_eq!(report["link"]["mbit"], 50.0);
        assert_eq!(report["judged"]["first_frame_ms"], 7_000.0);
    }

    #[test]
    fn the_arguments_need_a_site_or_an_https_url() {
        let parse = |list: &[&str]| parse(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let a = parse(&[
            "site",
            "--targets",
            "2d",
            "--runs",
            "1",
            "--warm",
            "0",
            "--headless",
        ])
        .unwrap();
        assert_eq!(a.kind, Kind::TwoD);
        assert_eq!((a.runs, a.warm), (1, 0));
        assert!(a.headless && !a.allow_chromium);
        let d = parse(&["site"]).unwrap();
        assert_eq!((d.runs, d.warm, d.settle_s, d.window_s), (3, 3, 10, 60));
        assert!(!d.headless);
        assert!(parse(&["--url", "https://example.invalid/"]).is_ok());
        assert!(parse(&["--url", "http://example.invalid/"]).is_err());
        assert!(parse(&[]).is_err());
        assert!(parse(&["site", "--url", "https://x.invalid/"]).is_err());
        assert!(parse(&["site", "--runs", "0"]).is_err());
        assert!(parse(&["site", "--targets", "4d"]).is_err());
    }

    #[test]
    fn byte_kinds_follow_the_release_layout() {
        assert_eq!(byte_kind("http://h/", 200), "page and JS");
        assert_eq!(
            byte_kind("http://h/game.0123456789abcdef.js", 200),
            "page and JS"
        );
        assert_eq!(byte_kind("http://h/game_bg.wasm?x", 200), "wasm");
        assert_eq!(byte_kind("http://h/content.mpak", 200), "content start set");
        assert_eq!(byte_kind("http://h/content.mpak", 206), "range chunks");
        assert_eq!(byte_kind("http://h/notices.txt", 200), "other");
    }

    #[test]
    fn memory_keeps_each_figures_peak_and_end() {
        let samples = [
            MemorySample {
                wasm: Some(10),
                js_heap: Some(5),
                renderer: None,
                gpu: Some(3),
            },
            MemorySample {
                wasm: Some(30),
                js_heap: Some(4),
                renderer: Some(100),
                gpu: None,
            },
            MemorySample {
                wasm: Some(20),
                js_heap: None,
                renderer: Some(90),
                gpu: None,
            },
        ];
        let m = memory_figures(&samples);
        assert_eq!(m.peak.wasm, Some(30));
        assert_eq!(m.peak.renderer, Some(100));
        assert_eq!(m.end.wasm, Some(20));
        assert_eq!(m.end.js_heap, Some(4));
        assert_eq!(m.end.gpu, Some(3));
    }
}
