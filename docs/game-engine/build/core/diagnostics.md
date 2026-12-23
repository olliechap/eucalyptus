# Diagnostics build spec (`euc_diagnostics`)

| | |
|---|---|
| Module spec | [core/diagnostics.md](../../modules/core/diagnostics.md) |
| Crates | `euc_diagnostics` (L0); `euc_diagnostics_macros` is specified, not built |
| Level now | v1 partial plus the phase 3 net metrics registry |
| Next level | v1 complete with kernel hooks, crash reports and GPU spans (M1), overlay pages (P3a), capture sessions (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (621 lines): tracing init, `LogRing`, `log_capture()` for the studio's output log,
  `Metrics` (counters, gauges, histograms), `profile_scope!`, `euc_check!`/`euc_invariant!`,
  `BudgetMonitor`, `DebugDraw`/`DebugLine`, `write_crash_report` (a local text file), crash tail.
- `src/registry.rs`: `MetricRegistry` with `euc.<module>.<name>` names, histogram metrics and
  interned `MetricKey`s; transport registers 15. `src/metrics.rs`: `Metrics`, with keyed samples on
  per-thread shards merged by `Metrics::merge` (DIAG-04).
- `src/kernel.rs`: `TracyProfiler::record_gpu_spans` puts `GpuSpan`s on the CPU timeline as Tracy GPU
  zones and `trace.json` spans with frame numbers; the RHI calls in (DIAG-05, done).
- `src/capture.rs`: `ProfilerHooks` **struct** wrapping Tracy spans and a `trace.json` writer.
- `src/session.rs`: capture sessions, their folders, listing and retention (DIAG-07, review).
- **Missing:** the kernel's `ProfilerHooks` trait (KERN-02) and its implementation here, the
  `CrashReport` schema and folder (telemetry duplicates crash writing), `math.*`/`mem.*` adapters,
  overlay pages, capture sessions.
  Settings: 8 keys, none live.

## Work packages

### DIAG-01 Implement the kernel's `ProfilerHooks`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | KERN-02 | done |

**Goal.** Installing diagnostics' profiler on a `JobSystem` shows every job, wait and frame in Tracy
and in `trace.json`.

**Change.** `src/capture.rs`: rename the struct to `TracyProfiler` and `impl euc_kernel::ProfilerHooks`;
add `euc_kernel` to `Cargo.toml` and `("euc_diagnostics", "euc_kernel")` to `PEERS` (both specs name
the edge).

**Tests.** `trace_json_lists_jobs_from_kernel` (run 3 named jobs with the hooks installed; the JSON
has 3 begin/end pairs).

**Done when.** `cargo test -p euc_diagnostics`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Tracy types stay inside this crate.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A9 (doubled sample, passed); record `reviews/done-sweep/DIAG-01.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### DIAG-02 `CrashReport` schema and folder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** One crash report format (JSON) in one folder per session, written by diagnostics and read by
telemetry and the studio, replacing the text file and telemetry's own writer.

**API.**

```rust
pub struct CrashReport { pub build_id: String, pub session: String, pub kind: CrashKind, pub message: String,
    pub thread: String, pub frames: Vec<String>, pub tail: Vec<LogRecord>, pub time_unix_ms: u64 }
pub enum CrashKind { Panic, Signal(i32), Exception(u32), Hang }
pub fn crash_dir(base: &std::path::Path) -> std::path::PathBuf; // <base>/crashes/<session>/
impl CrashReport { pub fn write(&self, dir: &std::path::Path) -> std::io::Result<std::path::PathBuf>; pub fn read(path: &std::path::Path) -> std::io::Result<Self>; }
pub fn by_session(dir: &std::path::Path) -> std::io::Result<Vec<(String, Vec<CrashReport>)>>;
```

**Tests.** `crash_report_round_trip`, `by_session_groups_reports`.

**Done when.** `cargo test -p euc_diagnostics -p euc_telemetry` (TELE-01 switches telemetry over);
`cargo run -p xtask -- ci`.

**Review.** `write_crash_report` becomes a thin wrapper; nothing else writes crash files.

Note from the done sweep (not blocking, `reviews/done-sweep/batch2-ruling-a.md` A4):
`euc_diagnostics/src/crash.rs`:3 ("Nothing else writes or parses crash files") went stale when
PLAT-02 added the async-signal-safe writer in `euc_platform/src/crash.rs`; correct it in the next
change to that file.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A4; record `reviews/done-sweep/DIAG-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### DIAG-03 `math.*` and `mem.*` adapters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Diagnostics exposes memory reports and math strict mode as metrics and cvars, so agents and
the overlay read them.

**Tests.** `mem_report_becomes_gauges`, `setting_mem_leak_sample_rate_calls_setter` (with a fake
setter until MEM-05 lands).

**Done when.** `cargo test -p euc_diagnostics`; `cargo run -p xtask -- ci`.

**Review.** Names follow `euc.mem.*` and `euc.math.*`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B3, with the architect's sign-off (delegated) for the `("euc_diagnostics", "euc_reflect")` peer edge; record `reviews/done-sweep/DIAG-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### DIAG-04 Registry histograms, shards and interned keys

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Metrics recorded from many jobs at once go to per-thread shards merged at frame end, with
interned `MetricKey`s and histogram metrics in the catalogue.

**API.** `pub struct MetricKey(u32); impl MetricRegistry { pub fn key(&self, name: &'static str) -> Option<MetricKey>; }`
and `Metrics::record(key, value)` on a thread-local shard.

**Tests.** A property test: N threads record random values; the merged totals equal a locked model.

**Done when.** `cargo test -p euc_diagnostics`; `cargo run -p xtask -- ci`.

**Review.** No lock on the record path.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B6 (sample, passed); record `reviews/done-sweep/DIAG-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### DIAG-05 GPU spans on the shared timeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | DIAG-01, RHI-02 | done |

**Goal.** GPU timings from the RHI's timed passes appear in `trace.json` and Tracy on the same
timeline as CPU zones.

**API.** `pub struct GpuSpan { pub name: &'static str, pub begin_ns: u64, pub end_ns: u64, pub frame: u64 }`;
`pub fn record_gpu_spans(spans: &[GpuSpan])`.

**Tests.** `gpu_span_lands_on_same_frame_as_cpu_zone` (fake spans; module spec step 10 gate).

**Done when.** `cargo test -p euc_diagnostics -p euc_rhi`; `cargo run -p xtask -- ci`.

Fix (the done sweep's code read, `reviews/done-sweep/batch2-ruling-b.md` B2; review): this WP's
RHI test, `timed_passes_become_gpu_spans_on_the_profiler_timeline` (`euc_rhi/tests/gpu.rs`), slept
in its poll loop. The sleep is gone: it waits for the GPU to go idle, for at most eight rounds,
and a failure names the bound.

Fix (`reviews/done-sweep/batch11-ruling-a.md` A6.1): `gpu_span_lands_on_same_frame_as_cpu_zone`
slept three times and asserted a duration of at least 1 ms, which only the sleeps made. The sleeps
are gone, and it asserts the span's exact `ts` and `dur` from the fake span's nanoseconds; the
containment asserts hold on the monotonic profiler clock. The module spec gives DIAG-05's work its
own "(DIAG-05, review)" fragment and lists the sketch's `GpuSpan::record` and the per-pass
`euc.gpu.<pass>` histogram under Still to do.

**Review.** Diagnostics does not depend on `euc_rhi`; the RHI calls in.

Still open:
- Person check: a Tracy GUI capture of the GPU zones; carried to VER-23 (Decision Maker, 2026-11-28, reviews/done-sweep/batch30-ruling.md P1 and Q6).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 10, with the architect's `euc_rhi` sign-off cited from `reviews/done-sweep/batch11-ruling-a.md`:262 and the hold fix approved in `reviews/b11-fixes-pr539-review.md`:10; carry: the Tracy GUI check to VER-23 (P1); record `reviews/done-sweep/DIAG-05.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.


### DIAG-06 Overlay pages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | DIAG-04 | done |

**Goal.** An in-game overlay (toggled by a key) shows frame, memory, jobs and net pages from metrics,
drawn with `euc_ui` by the client.

**Read first.** Module spec task slicing step 8.

**Change.** Page models live here (data only); `euc_client` draws them with `euc_ui`.

**Tests.** `frame_page_model_from_metrics`, `pages_cycle`.

**Settings.** The overlay toggle key and default page become live.

**Done when.** `cargo test -p euc_diagnostics -p euc_client`; manual check in a game; `cargo run -p xtask -- ci`.

**Review.** Diagnostics stays at L0: no UI dependency.

**Notes (implementer).** The client draws the overlay into the game's own UI tree (`Client::update_ui` or `Client::overlay_ui`), since the client has no font of its own; a game with no UI tree shows none. `ClientDesc::new` starts it hidden so screenshot goldens do not change, and the key works from the start. The manual check in a windowed game has not been done here (the cloud session has no display); `overlay_draws_frame_page_rows` checks the panel's rows, glyphs and sparklines on the CPU, and a CPU render of the frame page is on the dashboard.

Still open:
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-20): the manual check from Done when, in a windowed game that has a UI tree, on a machine with a display. With `diag.overlay` at `off`, the overlay key (`diag.overlay_key`, F3 by default) cycles frame, memory, jobs, net and off. Each page draws its rows and sparklines over the game, and the frame page's fps and frame time change as the game runs. `diag.overlay` set to `frame` shows the frame page at start, and another key set in `diag.overlay_key` takes over. Record the game and the OS here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B9, with the display check carried to VER-23; record `reviews/done-sweep/DIAG-06.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### DIAG-07 Capture sessions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | DIAG-06 | done |

**Goal.** A developer, a test or an agent starts a capture, plays or runs a stretch of frames,
and stops it; the engine writes one folder holding the stretch's `trace.json`, a metrics CSV
(one row per frame), the log tail and the budget breaches, with a manifest that says what is in
it. The folders are listed newest first by a call the studio and tools share, the number kept
is bounded by a setting, and a gate run through `euc_verify` keeps the captures its gates write
inside its run folder, so a failing perf gate's finding points at them. With no capture running,
nothing is sampled, kept or written.

**Read first.** Module spec: What to build items 3, 15 and 18, "Data formats and schemas"
(Chrome trace, capture directory, log export), the cvar table, "Performance budgets"
(diagnostics memory with capture), "Risks" (PII in logs), Task slicing step 8 and Evolution
path v2. `euc_diagnostics/src/kernel.rs` (`TracyProfiler`, its events and `trace_json`),
`src/capture.rs` (`LogCapture`, `log_capture`), `src/registry.rs` (`MetricRegistry::list`,
`snapshot`), `src/metrics.rs`, `src/crash.rs` (the crash folder, `set_crash_identity`), `src/lib.rs`
(`BudgetMonitor`). `euc_client/src/client.rs` (`begin_frame`, the overlay's metrics). The
verification spec's gate runner and `euc_verify/src/runner.rs` (`RUNS_DIR`, `run_gate`,
`judge_perf`, the run folder layout) and `src/quarantine.rs` (`prune_runs`).

**Change.** `euc_diagnostics`: new `src/session.rs` (settings, session, folder writer, listing
and pruning) with its tests; `TracyProfiler::trace_mark` and the windowed trace writer in
`src/kernel.rs` (`trace_json` keeps its output); the exports in `src/lib.rs`. `euc_client`:
`start_capture`, `stop_capture` and `is_capturing` on `Client`, sampled in `begin_frame`.
`euc_verify`: the runner sets `EUC_DIAG_CAPTURE_DIR` for each gate and names a perf gate's
captures as evidence on its findings. `diagnostics.settings.ron`: four `diag.capture_*` keys.
No crate gains a dependency, so `layers.ron` does not change.

**The folder.** `<root>/<started unix ms>-<label>/`, where `<root>` is the caller's folder
(`capture_root(base)`: `EUC_DIAG_CAPTURE_DIR` when set, else `<base>/captures`):

- `capture.json`, the manifest (`CaptureInfo`, schema 1): `schema`, `id` (the folder's name),
  `label`, `build_id`, `session` (the crash identity's), `started_unix_ms`, `stopped_unix_ms`,
  `first_frame`, `last_frame`, `frames` (sampled), and per file its name, bytes and what was
  cut: `trace_events` and `trace_dropped`, `metric_columns`, `metric_rows` and `rows_dropped`,
  `log_lines` and `log_dropped`, `breaches` and `breaches_dropped`. It names files by their
  name only: no path in it.
- `trace.json`: the Chrome trace of the profiler's events from the start to the stop, in the
  format `trace_json` writes; with no profiler attached, an empty `traceEvents`.
- `metrics.csv`: a header `frame,<metric>…` (every registered metric, sorted by name; one that
  registers mid-capture gets a column with empty cells before it), one row per sampled frame.
  A counter's cell is its count, a gauge's its value (empty when it is not measured), a
  histogram's its sample count, each as `MetricRegistry::snapshot` reads it.
- `log.txt`: the log records written during the capture, newest kept, one per line in the
  spec's log export form, `time_ms level target message {name=value …}`.
- `breaches.json`: `[{frame, name, value, limit}]`, the budget monitors that were over.

A capture is written into `<root>/.partial-<id>/` and renamed into place when complete, so a
listing never sees half of one; a stale `.partial-*` folder is removed by the next prune.

**Bounds.** Memory and disk are bounded by settings, and the newest data is kept in each:
`diag.capture_max_frames` rows held (older rows are dropped and counted); `diag.capture_log_lines`
log lines; at most `MAX_CAPTURE_BREACHES` (1,024) breaches; `diag.capture_max_mb` bytes on disk
for one capture, filled in order by the manifest, breaches, log, CSV (oldest rows dropped past
half the budget) and the trace (newest events that fit the rest); and `diag.capture_keep`
captures in a root, the oldest removed after each stop. A root's disk use is therefore at most
`keep × max_mb`. A run folder's captures follow the run's own retention (`prune_runs`).

**What is never written.** No path but file names in the manifest; the label is cut to 64
characters of `a-z 0-9 - _` (others become `-`). Trace events and metric columns are the
engine's static names. The log tail holds what the log already holds, with two cuts: the value
of a field whose name says it is a secret or personal (`token`, `secret`, `password`, `passwd`,
`credential`, `auth`, `cookie`, `key` as a whole word or a `_key` suffix, `email`, `ip`,
`account`, `user`) is written as `<redacted>`, and the user's home folder in a message or value
is written as `~`.

**Cost when off.** No session, no work: the client checks one `Option` per frame, the profiler
and log ring are not touched, and `capture_active()` (one relaxed load) lets hot code check the
process-wide flag. One capture runs at a time per process: a second `start` is refused
(`CaptureError::Busy`), as the spec's `CaptureBusy`.

**API.**

```rust
pub const CAPTURE_DIR_ENV: &str = "EUC_DIAG_CAPTURE_DIR";
pub const CAPTURE_SCHEMA: u32 = 1;
pub const CAPTURE_MANIFEST: &str = "capture.json";
pub const CAPTURE_TRACE: &str = "trace.json";
pub const CAPTURE_METRICS: &str = "metrics.csv";
pub const CAPTURE_LOG: &str = "log.txt";
pub const CAPTURE_BREACHES: &str = "breaches.json";
pub const MAX_CAPTURE_BREACHES: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureSettings { pub keep: u32, pub max_frames: u32, pub max_bytes: u64, pub log_lines: u32 }
impl Default for CaptureSettings { /* 20, 3600, 64 MiB, 2000 */ }
impl CaptureSettings { pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self; }

pub fn capture_root(base: &Path) -> PathBuf;
pub fn capture_active() -> bool;

pub struct CaptureSession { /* … */ }
impl CaptureSession {
    pub fn start(root: &Path, label: &str, settings: CaptureSettings) -> Result<Self, CaptureError>;
    pub fn with_profiler(self, profiler: Arc<TracyProfiler>) -> Self;
    pub fn with_log(self, log: &'static LogCapture) -> Self;
    pub fn sample(&mut self, frame: u64, registry: &MetricRegistry, metrics: &Metrics);
    pub fn breach(&mut self, frame: u64, monitor: &BudgetMonitor);
    pub fn frames(&self) -> u64;
    pub fn stop(self) -> Result<CaptureInfo, CaptureError>;
}
impl Drop for CaptureSession { /* clears the flag; writes nothing */ }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptureInfo { /* the manifest's fields */ #[serde(skip)] pub dir: PathBuf }
impl CaptureInfo { pub fn read(dir: &Path) -> io::Result<Self>; }
pub fn list_captures(root: &Path) -> io::Result<Vec<CaptureInfo>>;   // newest first
pub fn prune_captures(root: &Path, keep: u32) -> io::Result<Vec<String>>;

pub enum CaptureError { Busy, Io(String) }

impl TracyProfiler { pub fn trace_mark(&self) -> usize; }

// euc_client
impl Client {
    pub fn start_capture(&mut self, root: &Path, label: &str, settings: CaptureSettings)
        -> Result<(), CaptureError>;
    pub fn stop_capture(&mut self) -> Option<Result<CaptureInfo, CaptureError>>;
    pub fn is_capturing(&self) -> bool;
}
```

**Steps.**
1. `TracyProfiler::trace_mark` (the number of events so far) and a crate-private writer that
   writes the events after a mark as `trace.json` within a byte budget, newest kept;
   `trace_json` shares the event formatting and keeps its bytes.
2. `CaptureSettings` and its lookup of the four keys; out-of-range values clamp to the
   setting's range, missing or malformed keep the default.
3. The session: the flag, the start marks (trace, log seq, the wall clock for the manifest),
   per-frame sampling into a ring of rows whose columns follow the registry (re-read only when
   it grows), breaches.
4. `stop`: build the files within the budget, write them and the manifest into the partial
   folder, rename it, prune the root to `keep`. The label and the log tail are cleaned as
   above.
5. `list_captures`, `CaptureInfo::read`, `prune_captures`.
6. The client: an `Option<CaptureSession>` sampled after the frame's metrics are published in
   `begin_frame`; the three methods.
7. The gate runner: `EUC_DIAG_CAPTURE_DIR=<run>/<gate>.captures` in each gate's environment;
   a perf gate's findings name that folder as evidence when it holds a capture.

**Tests.** `euc_diagnostics` (`src/session.rs`): `a_capture_writes_the_folder_and_its_manifest`
(the five files, the manifest's counts, the trace holds only events after the start, the CSV
header and rows), `a_second_capture_is_busy_until_the_first_stops`,
`captures_cost_nothing_when_off` (no session: the flag is clear and the root is never made),
`the_newest_rows_and_lines_are_kept_within_the_bounds`, `the_trace_is_cut_to_the_byte_budget`,
`the_root_keeps_the_newest_captures` (and removes a stale partial folder),
`secrets_and_the_home_folder_are_not_written`, `the_label_is_cleaned`,
`list_captures_skips_what_is_not_a_capture`, `settings_read_and_clamp`,
`a_late_metric_gets_a_column`. `euc_client`: `a_capture_samples_each_frame` (offscreen client,
three frames, three rows). `euc_verify`: `a_gate_writes_its_captures_into_the_run` (unix: a gate
that writes into `$EUC_DIAG_CAPTURE_DIR`).

**Settings.** `diag.capture_keep` (1 to 1,000, default 20), `diag.capture_max_frames` (1 to
216,000, default 3,600), `diag.capture_max_mb` (1 to 4,096, default 64),
`diag.capture_log_lines` (0 to 20,000, default 2,000), all live through
`CaptureSettings::from_lookup`. `diag.capture` (capture at boot) stays not live.

**Done when.** `cargo test -p euc_diagnostics -p euc_client -p euc_verify`; `cargo run -p xtask
-- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Diagnostics stays at L0 and gains no dependency; the runner names the variable
itself, as it does the harness's. Nothing is sampled with no session. No path but file names in
the manifest; the log cuts. Disk bounded by `keep × max_mb`.

**Built (review).** `euc_diagnostics/src/session.rs`: `CaptureSession` (`start`, `with_profiler`,
`with_log`, `sample`, `breach`, `frames`, `stop`), `CaptureSettings::from_lookup`, `CaptureInfo`
(`read`, `path`), `list_captures`, `prune_captures`, `capture_root`, `capture_active`,
`CaptureError`, and the file-name constants; `TracyProfiler::trace_mark` and a windowed,
byte-bounded trace writer that shares `trace_json`'s event form. `euc_client`: `start_capture`,
`stop_capture`, `is_capturing`, sampled in `begin_frame` after the frame's gauges are published.
`euc_verify`: `EUC_DIAG_CAPTURE_DIR` for each gate (`captures_dir`), named on a failed gate's
findings when it holds a capture. Four live settings. Tests as listed (11 in `session.rs`,
`a_capture_samples_each_frame`, `a_gate_writes_its_captures_into_the_run`).

Provisional on: none (DIAG-06 is `done`).

Choices:
- An owned `CaptureSession`, not the sketch's static `Capture::start(dir) -> CaptureId`: the
  caller already owns the metrics and registry it samples, and an owned value cannot be
  stopped twice. One capture per process is still enforced (`Busy`), as the sketch's
  `CaptureBusy` says.
- The manifest in each folder is the index: no shared `index.json` to go stale or race between
  processes; a folder is complete when its manifest is there, since it is renamed in whole.
- The newest data is kept in every bound, as the log ring and the crash tail do: a capture
  stopped after a hitch holds the hitch.
- The log tail adds `log.txt` to the spec's three files; the spec's log export line form is
  used, with `time_ms` (the ring's stamp) in place of `time_ns`.
- Field redaction is by name, the same list the spec's PII lint names plus secret-like names;
  text inside a message is kept as the log has it, except the home folder.
- The gate runner does not link diagnostics (it names the variable, as it does the harness's),
  so `layers.ron` does not change; captures follow the run's retention.

Still open:
- The studio lists captures through `list_captures` (or the manifests); the studio lives in its
  own repository, so its list is a follow-up there.
- The `diag.capture_start` and `diag.capture_stop` agent commands: DIAG-11.
- The boot capture `diag.capture` stays not live; no client installs a `TracyProfiler`, so a
  client capture's `trace.json` is empty until one does (DIAG-05's still open).
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-A.md P13; the wider redaction list is DIAG-12. The `diag.capture_*` defaults (20 captures of at most 64 MB, 3,600 rows,
  2,000 log lines) and the redacted field names.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #784 retro-reviewed (`reviews/done-sweep/retro-DIAG-07.md`, no B; S1 filed as DIAG-12); person check met (P13); record `reviews/done-sweep/DIAG-07.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### DIAG-08 Rolling capture ring

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | DIAG-07 | todo |

**Scope.** A 10-minute rolling capture for flagship soaks, budget-breach diffs an agent can act on.

**Spec.** [Evolution path](../../modules/core/diagnostics.md#evolution-path) v3.

### DIAG-09 Frame-end aggregate and the metric benches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | DIAG-04 | done |

**Goal.** The `euc.diagnostics.aggregate` job, or the kernel's frame end, calls `Metrics::merge`;
today nothing on main outside the crate's tests calls `Metrics::record` or `Metrics::merge`. Add
`bench_counter_inc` (keyed `record`; since DIAG-10 a `MetricRecorder::record`, with the keyed path
in `bench_record_keyed`), `bench_histogram` and `bench_aggregate`, recording samples for
the existing baseline rows in `verify/baselines/reference/euc_diagnostics.json` (the budgets at
`diagnostics.md`:421 to 423: counter increment ≤ 8 ns, histogram record ≤ 40 ns, aggregate
≤ 0.08 ms). Off the P3b → P4 gate. Filed by the DIAG-04 done ruling
(`reviews/done-sweep/batch3-ruling-b.md` B6).

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (metrics; Still to do).

**Built (review).** `MetricsAggregatePlugin::new(Arc<Metrics>)` (plugin `euc.diagnostics`) adds
the `euc.diagnostics.aggregate` phase callback, last in `Present`, which calls `Metrics::merge`;
`euc_client`'s `begin_frame` merges its overlay metrics, the end of the frame before. It is a
callback, the WP's "kernel's frame end", not a pool job, since a phase callback cannot reach the
app's `JobSystem`. Benches in `euc_diagnostics/tests/bench.rs` (`cargo test --release -p
euc_diagnostics --test bench -- --ignored bench_`): `bench_counter_inc` and `bench_histogram` record
nanoseconds per `record` over 200,000-call batches, `bench_aggregate` times `merge` over 14
threads x 1,024 keys; `the_bench_fixtures_record_what_they_say` runs the fixture in `cargo test`. Test:
`the_aggregate_plugin_merges_at_frame_end`. The samples for
`verify/baselines/reference/euc_diagnostics.json` come from a person's reference-machine run; this
container measured about 31 ns for both record benches (over the 20 ns hard limit, under other
builds' load) and 0.054 ms for the aggregate. `bench_aggregate#2` (crash-tail refresh) has no
tail to time yet.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-28): DIAG-09: the reference samples of `bench_counter_inc`, `bench_histogram` and `bench_aggregate`, taken after DIAG-10 lands (already listed in VER-20). The 31 ns against 20 ns miss on a cloud host is DIAG-10's.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #9, with a carry (C1): the record bench's 31 ns against the 20 ns limit is DIAG-10's, and the reference samples go to VER-20 after DIAG-10; record `reviews/done-sweep/DIAG-09.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.


### DIAG-10 `Metrics::record` within its budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | DIAG-09 | review |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-a.md` N7). DIAG-09's `bench_counter_inc` and `bench_histogram` measured about 31 ns in a container, against a counter increment target of 8 ns and a 20 ns hard limit. `Metrics::record` clones an `Arc` and searches its keys linearly on every call. Give callers a registered handle (or an index) so a record is a lookup-free atomic or local write, keeping the keyed `record` for tools.

**Tests.** The two benches within budget on the reference machine (a VER-20 person check); recorded values unchanged.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (metrics).

**Built (review).** Plan `plans/p4m-b15-plan.md` PR A as amended by `reviews/p4m-b15-plan-ruling.md` D1 to D5 and Q1. `Metrics::recorder(&self) -> MetricRecorder` returns a handle on this thread's shard for that `Metrics`, the same thread-local entry the keyed `record` uses (D2), made and registered on first use; if the thread-locals are gone (thread teardown) it gets a fresh shard registered only in the `Metrics`, which only it writes. `MetricRecorder::record(key, value)` is the slot's index arithmetic, one `OnceLock::get` and the writes. The handle holds `PhantomData<*const ()>`, so it is neither `Send` nor `Sync` (D1; two `compile_fail` doctests, sending it and sharing it by reference), and holds its shard, so one that outlives its `Metrics` is safe and records into a shard no one reads. `Slot::add` is single-writer: relaxed loads and stores, the count and bucket by `wrapping_add` as `fetch_add` did, and the sum the same expression as before, so totals are bit-identical (D3); the single-writer invariant is stated on `Slot`, `MetricRecorder` and the module docs in place of the `try_update` comment, with what a merge during recording may see. The keyed `record` works on the borrowed shard inside `try_with`, with no `Arc` clone, and keeps its first-call registration. The recorder is scoped, one per job, batch or frame update; it cannot live in a world system or a resource, which need `Send + Sync` (D4). No engine code calls `Metrics::record` today, so no caller changes. Tests: the existing `metrics` tests unchanged; `a_recorder_records_what_the_keyed_record_does` (six threads over three rounds record the same samples keyed, through a recorder, and half and half on one shard: equal `Recorded`s, sums bit for bit, one shard per thread per `Metrics`), `a_recorder_shares_the_thread_shard_and_may_outlive_its_metrics`, `a_slot_count_wraps`; `the_bench_fixtures_record_what_they_say` records through a recorder too. Miri ran the metrics tests (D5). Benches (Q1): `bench_counter_inc` and `bench_histogram` keep their names and now record through a `MetricRecorder`, so `verify/baselines/reference/euc_diagnostics.json` and `budgets-sync --check` are untouched; `bench_record_keyed` times the keyed `record` and has no Performance budgets row. In a shared cloud container, release build (`ci-logs/p4m/diag10-bench.log`): `bench_counter_inc` 24.2 ns before, 2.6 ns after; `bench_histogram` 24.6 ns before, 6.2 ns after; `bench_record_keyed` 4.6 ns; `bench_aggregate` (unchanged code) 0.041 and 0.074 ms, host noise.
- Person check: DIAG-10: the reference-machine samples of `bench_counter_inc` and `bench_histogram` are VER-20's (its DIAG-09 check, taken after DIAG-10 lands); DIAG-10 stays at `review` until then. Held (Decision Maker, 2026-12-02, `reviews/done-sweep/batch-m5-ruling.md`): the reference sample is the acceptance judgment, so DIAG-10 is marked when VER-20 records it; the code read, the Miri step and the sign-offs are otherwise complete.

### DIAG-11 Capture agent commands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | DIAG-07 | done |

**Goal.** Filed by DIAG-07. The spec's agent surface has `diag.capture_start` (`{label}` to
`{capture_id}`) and `diag.capture_stop` (`{capture_id}` to the file paths), behind the `capture`
permission and audited. Add them, and a read-only `diag.captures` listing, to this crate's
`tools` agent surface over `CaptureSession` and `list_captures`, for a headless session's
metrics and profiler; `euc_engine_mcp` registers them as it does `MemorySurface`.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (Agent surface; What to build
item 18).

**Built (review).** `CaptureSurface` (the `tools` feature, namespace `diag`) over
`CaptureSession`, `list_captures` and `prune_captures`: `diag_capture_start` (`{label}` to
`{capture_id}`, `capture-<n>`; refused while one runs), `diag_capture_stop` (`{capture_id}` to the
folder, each file's name, path and bytes, the frames, and the captures pruned past
the default keep (20; DIAG-14 makes it the project's `diag.capture_keep`); an id that is not running is refused at `/capture_id`), both under
`Permission::Capture`, and the read-only `diag_captures` (`WorldRead`: the kept captures newest
first and the running id). The registry's audit log records every call. The surface is `Clone`
over shared state, so a host keeps a clone and calls `CaptureSurface::sample` once a frame;
`euc_engine_mcp` registers it over `capture_root(<root>/.eucalyptus)` with the default bounds.
The engine tools' headless sessions have no metric registry or frame loop that samples, so a
capture there holds the log tail and the manifest with no metric rows: sampling a headless
session's metrics waits for a session registry. `catalogue.json` is regenerated. Test:
`a_capture_starts_samples_stops_and_is_listed` (start, a second start refused, three frames
sampled from the host's clone, a wrong id refused, stop writes the folder and frees the process's
capture flag, the list names it). Still open:
- Sampling a headless session's metrics, once sessions have a metric registry.
- DIAG-14 carries the post-merge security read's L1 and L2 (`reviews/p4-pr930-postmerge-sec.md`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-a.md` (MARK); security read `reviews/p4-pr930-postmerge-sec.md`, its asks carried by DIAG-14; record `reviews/done-sweep/DIAG-11.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, tree dc689693; `a_capture_starts_samples_stops_and_is_listed` L2598). Every dependency is `done`.

### DIAG-12 The capture log redacts more private field names

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | DIAG-07 | done |

**Goal.** Filed by the DIAG-07 done ruling (`reviews/done-sweep/batch27-ruling-A.md` P13; `reviews/done-sweep/retro-DIAG-07.md` S1). `is_private_field`
misses `username`, `useremail` and `ipaddr` (its words match only whole), and `session_id`,
`ticket`, `addr`, `address`, `phone`, `private_key_path` and `signature` (on neither list). Match
`email`, `user`, `account` and `address` anywhere in the name; add `session`, `ticket`, `addr`,
`phone`, `private`, `signature` and platform id prefixes as a list a game can extend.

**Tests.** Each new name is redacted in a capture's log tail; an ordinary name is not.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (capture sessions), DIAG-07.

**Built (review).** `is_private_field` reads three public lists.
- `PRIVATE_FIELD_PARTS` match anywhere in the name, case aside. The DIAG-07 seven are joined by `jwt`, `bearer`, `ipv4`, `ipv6`, `email`, `user`, `account`, `addr`, `session`, `ticket`, `phone`, `private` and `signature`. So `username`, `useremail`, `ipaddr`, `address`, `session_id`, `private_key_path` and `clientIPv4` match.
- `PRIVATE_FIELD_WORDS` (`key`, `ip`) match only as a whole word, so `keyframes`, `keyframeIndex`, `ship` and `shipId` are kept. Words split at every character that is not a letter or digit, and at camelCase boundaries (`name_words`), so `clientIp`, `peerIP`, `accessKey` and `keyId` match.
- `PRIVATE_FIELD_PREFIXES` match at the start of any word. They are platform ids: `steam`, `epic`, `psn`, `xbl`, `xbox`, `xuid`, `gog`, `nintendo`, `discord` and `oculus`. So `player_steam_id`, `owner_xuid` and `ownerXuid` match.

A field's whole value is redacted when it names a private member (`value_names_private`): an identifier or quoted string followed by `:` or `=`, not `::` or `==`. That is the shape of a Debug struct, a map or `key=value` text. A game extends the list with `CaptureSession::with_private_fields(parts)`, parts matched anywhere, and an empty part is ignored.

Tests:
- `the_wider_private_names_are_redacted`: 21 private names, among them every name the S1 review lists, and 10 ordinary ones. A game's part applies only when given.
- `camel_case_words_ip_versions_and_inner_platform_prefixes_are_redacted`: the #896 review's C1, with 18 private names and 9 ordinary ones such as `keyframeIndex`, `shipId`, `tileX`, `stepCount` and `HTTPStatus`.
- `a_value_that_names_a_private_member_is_redacted`: C2, with seven values redacted and eight kept, such as `Frame { index: 4 }`, `12:30`, `a::b`, `a == b` and a quoted `"user: none"`.
- `a_capture_log_redacts_the_wider_names_and_a_games_own`: a capture's `log.txt` through a real session.

The #896 review's second round (D1, D2):
- The scan also reads inside quoted strings, so `body: "{\"token\":…}"` and `"token=abc"` are caught.
- A digit suffix is still the word (`ip2`, `key2`), and a tab may come before the separator.
- `euc_transport`'s layout-mismatch debug line names its client address `peer_addr`, so the name rule catches it.
- Shape-based detection of IP and email values is DIAG-13.

The module spec now says that message text is not redacted (`retro-DIAG-07.md` N1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-security.md` (MARK WITH FILING): #896's D1 to D3 are met on main; the `euc_transport` log field approved; filing: F-D1 into DIAG-13; record `reviews/done-sweep/DIAG-12.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### DIAG-13 The capture log redacts private values by their shape

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | DIAG-12 | done |

**Goal.** Filed by the #896 review (`reviews/p4m-b19-pr896-review.md`, D2). DIAG-12 redacts a field by its name and by private member names inside its value. A value that is itself an IP address or an email address passes when nothing names it: `%from` under an ordinary name, or an address formatted into a value's text. Detect those values by their shape, in a capture's log tail: IPv4 and IPv6 addresses (with or without a port) and email addresses, replaced in place as `<redacted>`, without redacting version strings (`1.2.3`), times (`12:30:05`) or `a::b` paths. Also audit the engine's own `tracing` fields for addresses and ids logged under ordinary names, as D2 did for `euc_transport`'s `peer_addr`.

Also (F-D1, reviews/done-sweep/batch35-ruling-security.md): since #896's D1 fix, `value_names_private` starts a scan to the next unescaped quote at every `"`, an escaped `\"` included, so a value of n escaped quotes costs O(n²) and, with no length cap on field values, a 1 MB value can stall `CaptureSession::stop` for minutes. In the scan's `else` branch, step over `\` and the next byte so an escaped quote never opens a scan (the `\"token\":` case still matches through the identifier branch and the separator's quote skip), or cap the scanned length per value (for example 64 KiB) and redact past it.

**Tests.** Addresses and emails in values are redacted in a capture's log tail; versions, times, paths and hashes are not. A value of 64 KiB of `\"` is scanned in linear time.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (capture sessions), DIAG-12.

**Built.** `euc_diagnostics/src/session.rs`: `log_line` writes a field that is not
private by name or by a member's name through `redact_shapes`, which replaces each address found
in the value with `<redacted>` and keeps the rest. Three passes run in order, IPv6, IPv4, email.
- IPv6: a run of hex digits, `:` and `.` with no letter, digit or `_` touching it, trailing `.`
  and `:` trimmed (not a closing `::`), that `std::net::Ipv6Addr` parses, holds a digit and is
  not followed by a letter, digit or `_`; a `%zone` after it goes too, and in brackets a
  `:port`. When a word byte touches the run's start (`src:2001:db8::1`,
  `Peer{addr:2001:db8::1}`), the pass retries from just after each `:` in the run whose next
  byte is a hex digit, with the same parse, digit and word-after checks (review M1). A
  candidate longer than 45 bytes, the longest IPv6 text, is refused before it is parsed, so
  the retries stay linear. So `::1`, `fe80::1%eth0`, `[2001:db8::1]:443`, `::ffff:10.0.0.1`
  and `peer:fe80::1%eth0` go; `12:30:05` (too few groups), `a::b` and `::` (no digit),
  `euc_net::Peer`, `f32::EPSILON` and `std::fmt::Debug` (nothing after a `:` parses) and
  hashes (no `:`) stay.
- IPv4: four dotted numbers of one to three digits, each 255 or less, not touching a letter,
  digit, `_` or `.` before, nor a letter, digit, `_` or `.digit` after, with an optional
  `:port` of up to five digits. `1.2.3`, `1.2.3.4.5`, `v1.2.3.4` and `256.1.1.1` stay.
- Email (review M2): a local part of RFC 5322 atext (letters, digits and
  ``!#$%&'*+/=?^_`{|}~.-``) and any byte of 0x80 or above, an `@`, and a domain of letters,
  digits, `.`, `-` and bytes of 0x80 or above that holds a dot, starts with neither, has no
  `..` and ends in a label of two letters or more, an `xn--` label, or a label holding
  non-ASCII. `local@[address literal]` (an address the IP passes already redacted, or hex,
  digits, `.` and `:`, after an optional `IPv6:` tag) is redacted whole, local part included.
  Every scan stops at an ASCII byte or an end, so no span cuts a character. `user@localhost`,
  `a@b.c`, `a@[derive]` and `@handle` stay.

Provisional on: DIAG-12 (done).

Tests: `addresses_and_emails_are_redacted_by_their_shape` (27 values redacted in place, 27
kept: versions, times, an ISO timestamp, paths, a SHA-256 hash with and without a `sha256:`
prefix, a MAC address, a hex pair and email-like text that is not an address; then non-ASCII
next to each delimiter, which must not panic). The review's inputs are among them:
`src:2001:db8::1`, `peer:fe80::1%eth0` and `Peer{addr:2001:db8::1}` (M1); `jöe@example.com`,
`o'brien@example.com`, `a&b@example.com`, `jo@[192.0.2.1]`, `jo@exämple.test` and
`jo@example.xn--zckzah`, each to a bare `<redacted>` (M2). Test emails use reserved names only
(`example.com`, `b.example`, `b.test`, `exämple.test`, and IANA's reserved IDN test TLDs
`xn--zckzah` and `испытание`; M3, M3b).
`a_capture_log_redacts_addresses_and_emails_in_values` (a real capture's `log.txt`: `from`,
`to`, `reply` and a Debug `link` lose their addresses in place; `version`, `at`, `system` and a
hash are written as they are).

Audit of the engine's own `tracing` fields (every `trace!`, `debug!`, `info!`, `warn!` and
`error!` call in `engine/` outside `tests/` folders, 147 sites). No address, email or player id is logged under an
ordinary name. `euc_transport`'s layout-mismatch line already names its client address
`peer_addr` (DIAG-12, D2), which the name rule catches and this rule would now catch under any
name. The online services' audit lines log an account as `account`, caught by name. The other
ids are engine-internal and not personal: `connection`, `client` and `owner` (connection
indices), `entity`, `net`, `field`, `weapon`, `mission`, `class`, a fleet server's `name`, and
the TLS certificate's public `sha256` fingerprint. The `%err` fields print error enums whose
text quotes no address (`FleetError` and the accept and TLS-file errors). One message text
formatted an address: `euc_online_svc`'s `dev sign-in is on` warning printed the gRPC
listener's address in its text. It now logs it as the field `local = %local` (review M4),
which this rule redacts in a capture; no other message text formats an address.

**Still open.**
- A four-part version whose parts are all 255 or less (`1.0.0.0`) is redacted as an IPv4
  address; telling the two apart needs a name, which the shape rule does not have.
- A bare compressed IPv6 address made only of hex letters and colons (`fe::ab`) is kept, and a
  path whose segments are short hex with digits (`a1::b2`) is redacted; both are rare.
- (Delegated, Decision Maker, 2026-12-08: decided, not now; the spec's rule that secrets go in fields stands, batch45-ruling-a A7.) Message text is still not scanned (the spec's rule that secrets go in fields); an address
  formatted into a message prints. Whether to scan messages too is for a person to decide.
- The email pass keeps a quoted local part (`"jo doe"@example.com`) and an address written
  with "at" and "dot" (`jo at example dot com`).
- (Filed as DIAG-15, batch45-ruling-a F1; built by DIAG-15, done.) URL userinfo (`https://user:pw@host`) is not a shape this WP names; its email pass hides
  `pw@host` only when the host has a dot and a letter label.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A7, #928 (`01d3b665`): merged tree 33ad5e41 = the final head 31e2b4e3, full ci `ci-logs/p4m/batch4-31e2b4e3-ci.log`; security review's M1 to M4 and M3b met; DIAG-15 filed; record `reviews/done-sweep/DIAG-13.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### DIAG-14 Capture tools need write permission and honour the project's capture settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | DIAG-11 | done |

**Goal.** Filed by the #930 post-merge security read (`reviews/p4-pr930-postmerge-sec.md`, L1
and L2). `diag_capture_start` and `diag_capture_stop` sit under `Permission::Capture`, which
`Permission::is_read` counts as read, so a `--read-only` agent (`Grants::read_only()`) can write a
capture of up to `diag.capture_max_mb` into `.eucalyptus/captures`, and its stop prunes capture
folders past `keep`, a person's included; MCP sends `readOnlyHint: true` for both. And
`euc_engine_mcp` registers `CaptureSurface` with the default `CaptureSettings`, so a project's
`diag.capture_keep` and `diag.capture_max_mb` are ignored. Give start and stop a write-class
permission (a new `DiagWrite`, or one `changes_project` counts), so `--read-only` refuses them and
their hint is not read-only; register the surface with the project's resolved `diag.capture_*`
settings (`CaptureSettings::from_lookup`); and charge a stopped capture's bytes on disk to the
token's capture quota (`mcp.quota_capture_mb`).

**Tests.** `Grants::read_only()` refuses `diag_capture_start` and `diag_capture_stop`; a stop
prunes to the project's `diag.capture_keep`, not 20; a capture's bytes count toward the quota and
a capture past it is refused; a hostile label (`../x`) stays inside the capture root.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (Agent surface).

**Built.** One commit in the group A PR. A new `Permission::DiagWrite` (`diag.write`, the last
token bit, so earlier tokens keep theirs), counted by `changes_project`, so `Grants::read_only()`
drops it and MCP's `readOnlyHint` is false; start and stop take it. `ToolOutput::written_bytes`
(new) carries what a call wrote to disk, and the token ledger adds it to the capture bytes; the
capture quota check covers `DiagWrite` as well as `Capture`, so a start past the quota is refused.
A stop reports its files' bytes. `euc_engine_mcp` registers the surface with
`capture_settings(root, catalogue)`: the project's saved `config/` values through
`CaptureSettings::from_lookup`. Tests: `captures_write_keep_the_project_s_count_and_stay_in_their_root`
(read-only refuses both, keep 2 prunes to 2, the stop charges its bytes, `../x`, `../../escape` and
`a/../../b` stay inside the root), `a_capture_s_bytes_count_toward_the_capture_quota`
(`euc_agent_surface` `tests/token.rs`), `the_capture_tools_take_the_project_s_capture_settings`
(`euc_engine_mcp`). Docs: the permission tables in `docs/agents.md` and the engine MCP spec.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 5: MARK; built in #963 (`22d5082cb`); security review of the `diag.write` scope (engine-mcp Human review required) given in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### DIAG-15 The capture log redacts URL credentials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | DIAG-13 | done |

**Goal.** Filed by the DIAG-13 done ruling (`reviews/done-sweep/batch45-ruling-a.md` A7, F1), from
DIAG-13's Still open. The capture log redacts IP and email addresses in field values by their
shape, but a URL's userinfo (`scheme://user:secret@host`) is not a shape it names: the email pass
hides `secret@host` only when the host has a dotted, letter-labelled name, so a credential in a
URL logged as a field can reach the capture file. engine-mcp already redacts URL userinfo in its
audit (MCP-25). After this WP every `scheme://userinfo@host` in a field value is written with the
userinfo replaced, before the address passes, and the same in a value that is not a URL is left
alone.

**Read first.** DIAG-13 (its Built paragraph, the shape rules and Still open); MCP-25's userinfo
rule in engine-mcp (`url_userinfo_is_redacted_wherever_it_is`: the userinfo up to its last `@`,
ending at whitespace); `euc_diagnostics/src/session.rs` `log_line`.

**Change.** `euc_diagnostics` `session.rs`: a userinfo pass in the field redaction, the same rule
as MCP-25's, implemented in `euc_diagnostics` (it sits below engine-mcp). Test data uses reserved
names only (`.test`, `example.*`), as DIAG-13's M3 requires.

**Tests.** A field holding a URL with `user:pw@` and with `user@` writes neither; a URL with no
userinfo, an `@` in a path or query, and an email address keep DIAG-13's behaviour; the existing
redaction tests pass unchanged; the cost per field stays linear (no backtracking).

**Done when.** `cargo test -p euc_diagnostics`; `cargo run -p xtask -- ci`.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (capture log, redaction).

**Built.** `euc_diagnostics/src/session.rs`: `redact_url_userinfo` runs first in
`redact_shapes`, before the IPv6, IPv4 and email passes, so every field value the capture log
writes, and every `redact_text` (a crash upload's message, PLAT-30), has the userinfo of each
`scheme://userinfo@host` replaced by `<redacted>`. The rule is MCP-25's, implemented here
because `euc_diagnostics` sits below engine-mcp: a scheme is a letter, then letters, digits,
`+`, `-` or `.`, right before `://`, in any case; the authority runs to the first `/`, `?`, `#`
or whitespace, and the userinfo to its last `@`. The host is kept unless it is an address the
address passes take (`http://<redacted>@<redacted>/` for `http://u:p@10.0.0.1:80/`). A URL with
no userinfo, an `@` in a path, query or fragment, and text with no scheme (`user@host:path`) are
left to DIAG-13's passes unchanged. Each `://` looks back only to the text already copied and to
the `:` before it, and forward only to the next `/`, so the pass is linear.

**Tests.** In `session.rs`:
- `url_userinfo_is_redacted_before_the_address_passes`: `user:pw@` and `user@`, any scheme
  case, a dotless host (DIAG-13's gap), several `@`, several URLs in one value, an IP or IPv6
  host, quoted, and non-ASCII userinfo. Eleven values with no userinfo are left alone by the
  pass and give DIAG-13's result.
- `the_userinfo_pass_is_linear`: five shapes of 1 MiB repeats (many `://`, long schemes, an
  authority with no end, `@` at the end of long authorities) run in the test's time.
- `a_capture_log_writes_no_url_credentials`: a capture's `log.txt` holds neither `admin:…@` nor
  `user@`, keeps a path `@` and the host, and redacts an email as before.
- DIAG-13's `addresses_and_emails_are_redacted_by_their_shape` and every other redaction test
  pass unchanged.

**Still open** (security review of #966, `reviews/p4m-pr966-review-sec.md`, C1; none is a
regression, and DIAG-16 widens the rule once for both copies; built by DIAG-16, done). On a dotless host, where the email
pass does not help, these are still written as they are:
- R1: a scheme run glued to a `-`, `.`, `+` or digit (`-https://u:p@db`), which is skipped
  whole instead of trimmed to its first letter (MCP-25 does the same).
- R2: a password holding a raw `/`, `?` or `#` (`postgres://app:Xy/9+k=@db:5432/app`, base64
  secrets), which ends the RFC authority before its `@`.
- R3: Unicode whitespace inside a password (U+00A0, U+3000).
- R4: scheme-less `user:secret@host` shapes (`app:pw@tcp(127.0.0.1:3306)/db`, `user:pw@db`),
  outside the URL rule.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 8: MARK; record `reviews/done-sweep/DIAG-15.md`; built in #966 (ce5f302d); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### DIAG-16 One userinfo redaction for the capture log, crash messages and the MCP audit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | DIAG-15 | done |

**Goal.** Filed by the security review of #966 (`reviews/p4m-pr966-review-sec.md`). DIAG-15 and
MCP-25 each implement RFC 3986's userinfo rule, and both miss credentials a log or crash message
really holds: a password with a raw `/`, `?` or `#` (base64 secrets; `postgres://app:Xy/9+k=@db`),
a scheme run glued to a `-`, `.`, `+` or digit (`-https://u:p@db`), and scheme-less
`user:secret@host` shapes (`app:pw@tcp(127.0.0.1:3306)/db`). On a dotless host the email pass
does not rescue them, and crash messages leave the device (PLAT-30, TELE-14).

**Scope.** A new L0 leaf crate (no `euc_*` dependency) holding one `redact_url_userinfo`, linked by
`euc_diagnostics` and `euc_agent_surface` (two peer edges in `engine/layers.ron`, protected: the
architect approves), replacing both copies. The rule, still linear: trim the scheme run to its
first letter; within the `://` token (to whitespace), when the RFC authority holds no `@` but the
token does, and the text after the first `:` up to the next `/` is not a port (digits only),
treat everything up to that `@` as userinfo; a scheme-less token `x:y@host` (no whitespace, a
non-empty `y`) has `x:y` redacted. Keep `http://h:8080/a@b`, `https://x.test/@me` and
`user@host:path` as they are. Tests: every probe in the review, both callers, 8 MiB linearity.

**Done when.** `cargo test` for the new crate, `-p euc_diagnostics` and `-p euc_agent_surface`;
`cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Security (credentials leaving the device). `engine/layers.ron`: the architect.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (capture log, redaction); the
engine-mcp audit (MCP-25).

**Built.** `euc_redact` (`engine/crates/core/euc_redact`, L0, no `euc_*` dependency,
`side = "shared"`) holds the one `redact_url_userinfo(text, marker) -> Cow<str>`, borrowed when
nothing is found. `euc_diagnostics` (`redact_shapes`, so the capture log and `redact_text`'s crash
messages) and `euc_agent_surface`'s audit (`redact_urls`, under `host`) call it with their own
markers (`<redacted>`, `REDACTED`); both copies are gone. Two peer edges in `engine/layers.ron`,
`(euc_diagnostics, euc_redact)` and `(euc_agent_surface, euc_redact)`, the second optional under
`host`; the crate is in the pre-merge wasm32 clippy step beside `euc_diagnostics`. The rule:
(1) the scheme run before `://` is trimmed to its first letter (R1); (2) when the RFC authority
holds no `@`, its text after the first `:` (after a bracketed host's `]`) is not a port, and the
token past it (to ASCII whitespace, a control character, `"`, `<`, `>`, `` ` `` or the next `://`)
holds an `@`, the userinfo runs to that token's last `@` (R2, and R3, since Unicode whitespace
does not end a token); (3) a token with no `://` before its first `@` whose first `:` comes
before that `@`, with text between, has everything up to its last `@` redacted (R4), except
`mailto:`, which the email pass keeps taking as before; a `://` after the first `@` is later text,
so `app:pw@db?next=https://h` still loses its password (the #1033 review's C2). `http://h:8080/a@b`, `http://[::1]/a@b`, `https://x.test/@me` and
`user@host:path` are kept. Linear: every scan is bounded by the authority, the token or the next
`://`. Tests: `euc_redact`'s `rfc_userinfo_is_redacted_as_before`,
`a_scheme_glued_to_other_bytes_is_trimmed_to_its_first_letter`,
`a_password_that_cuts_the_authority_short_is_redacted`, `a_schemeless_user_and_password_is_redacted`,
`a_url_after_a_schemeless_password_does_not_keep_it` (C2's `app:pw@db?next=https://h`,
`u:p@h,https://x` and `DSN=app:pw@db;CB=https://cb.test/x`; it fails with the old any-`://` skip),
`nothing_found_borrows_the_text` and `the_pass_is_linear` (13 shapes of about 8 MiB, the review's
`x://u@` among them); in diagnostics, `url_userinfo_is_redacted_before_the_address_passes` (R1 to
R4 through every address pass), `a_capture_log_writes_no_url_credentials` (a base64 DSN and a
scheme-less one in a written capture), `a_crash_message_writes_no_dsn_credentials` and
`the_userinfo_pass_is_linear` (with N1's `x://u@` shape); in the audit,
`url_userinfo_is_redacted_wherever_it_is` (the same shapes, and a scheme-less one in an audit
entry's arguments). `1http://x@y`, kept before, is now redacted, so both callers' expectations
changed for it.

**Still open.** The `engine/layers.ron` edges need the architect's approval (protected). Kept by
the rule: a password that is all digits before a raw `/` (`https://u:12/34@db` reads as a port);
a password holding both a raw `/`, `?` or `#` and a raw `@` past the token's end; a quoted or
whitespace-split DSN. Over-hidden, on the safe side: an `x:y@` token whose `@` is not a
credential's (`npm:pkg@1.2.3`), a drive-letter path's `@2x` asset (`D:\game\ui\button@2x.png`),
a `key=` prefix's name (`key=user:pw@host`), an image digest (`nginx:1.25@sha256:…`), and a broken
URL's last `@` in later text of the same token; DIAG-18 narrows rule 3 (the #1033 review's N3). Log
messages are still not shape-redacted (DIAG-13's design, N2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-e-1033-ruling.md` row 1: MARK WITH FILING (DIAG-18, a Scope line: C2's crash-message assertion in euc_diagnostics); built in #1033 (`fd4d204c1`), reviewed in `reviews/p4m-pr1033-review.md` (C1 to C4: C2 met in `euc_redact`, its diagnostics assertion filed; C4 the base below); the `engine/layers.ron` edges approved there (architect); N3 is DIAG-18; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### DIAG-17 A plugin library starts no second profiler and can be unmapped

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | SCRIPT-32a | todo |

**Scope.** Filed by the review of SCRIPT-32a (`reviews/p4m-pr968-review.md` (c)).
`euc_diagnostics` links Tracy's C++ client on every native target. Its static TLS keeps a
plugin library mapped after `dlclose`, so on Linux a real game plugin is never unmapped. Each
reload leaks an image and static TLS, and a second Tracy client runs in the process with a
thread in the plugin's code.
1. **Measure,** with a fixture build that links `euc_diagnostics`, per platform: whether an
   unload unmaps (`DynLib::is_loaded`); how many reloads succeed before static TLS runs out;
   whether a swap that reopens the same path runs the new build's code.
2. **Fix: one profiler per process, the host's.** A plugin's copy of `euc_diagnostics` starts
   no Tracy client and no profiler thread. Its span and frame calls reach the host's profiler
   through a link made at plugin load, as `code_pin::link` does. That crate's linked statics
   then come into scope under the SCRIPT-32 ruling's R3 and get rows in
   `ci/code-pins/allow.ron`. Fallback if the link is too large: a `tracy` feature, off in
   plugin builds and on in host and shipping builds. Leaving plugins mapped forever is not an
   option.
3. **The host notices.** After an unload, if `DynLib::is_loaded` says the image is still
   mapped, the unload result says so by name, never silently. The hot-reload driver loads each
   build from a path of its own, so a still-mapped image is never handed back for a new build.
4. **The spec's R3 assumption gains threads.** A plugin's copy of an engine crate may keep
   statics the host never reads, but no thread it started may run after the unmap: the unload
   joins it or refuses.

**Note (Decision Maker, 2026-12-19, reviews/wthr09-dlclose-ruling-2026-12-19.md).** The measured
causes differ from the ones above. Without `manual-lifetime`, a plugin's own Tracy copy
registered thread-local destructors at load. And a host that links Tracy's client has
`dlclose` as a no-op on Linux. WTHR-09 put Tracy behind diagnostics' `tracy` feature, off by
default, with `manual-lifetime`, so a fixture that links `euc_diagnostics` unloads. Items 2 to
4 still stand for a build with `tracy` on.

**Test.** A fixture that links `euc_diagnostics` unloads and is no longer mapped (Linux). 50
reloads succeed. After a swap, the new build's code runs. `plugin_reload` keeps passing.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (profiler);
[scripting.md](../../modules/gameplay/scripting.md) (native plugins).

### DIAG-18 The scheme-less userinfo rule keeps paths, key names and digests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | DIAG-16 | done |

**Goal.** Filed by the #1033 review's N3 (`reviews/p4m-pr1033-review.md`). DIAG-16's rule 3
redacts an `x:y@` token up to its last `@`, which hides text crash reports need:
`open D:\game\ui\button@2x.png failed` becomes `open <redacted>@2x.png failed`,
`key=user:pw@host` loses its key name, and `nginx:1.25@sha256:…` is hidden.

**Scope.** In `euc_redact`'s rule 3: the userinfo starts after the last `=`, `;`, `,` or `(`
before the token's first `:`, so the key name stays; a token that starts with a drive letter and
`:\` or `:/` (`X:\`, `X:/`) is not userinfo. Rules 1 and 2, the markers and linearity are
unchanged; every shape DIAG-16's tests redact stays redacted (`DSN=app:pw@db;…` keeps `DSN=`).
Image digests (`name:tag@sha256:`) stay redacted unless the rule can tell them from a password
without a list of registries; say which in the Built text. Also add one of the #1033 review's C2 shapes (`app:pw@db?next=https://h`) to `euc_diagnostics`' `a_crash_message_writes_no_dsn_credentials`, which C2 asked for and #1033 left out (`reviews/done-sweep/sweep2-e-1033-ruling.md` row 1).

**Done when.** `euc_redact` tests for the three shapes above, for each DIAG-16 probe still
redacted, and for `u:/pw@db`: a one-letter user whose password starts with `/` or `\` matches the
drive-letter exception, DIAG-16's raw-`/` class, and the Built text says which way it goes (for
the security review); `cargo test -p euc_diagnostics` and `-p euc_agent_surface --features host`;
`cargo run -p xtask -- ci`.

**Review.** Security (credentials leaving the device).

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (capture log, redaction).

**Built.** In `euc_redact`'s rule 3 (`schemeless_userinfo`), the userinfo now starts after the
last `=`, `;`, `,` or `(` before the token's first `:`, so `key=user:pw@host` is written
`key=<redacted>@host` and `DSN=app:pw@db;…` keeps `DSN=`. **Windows paths are kept, narrowly**
(the #1090 review's ruling (a)): a userinfo that starts with an ASCII letter, `:` and `\` or `/`
is a path only when that `:` is the token's one `:` before its last `@` (C1) and another `\` or
`/` follows the drive's before that `@` (C2). So `open D:\game\ui\button@2x.png failed`,
`C:/game/ui/button@2x.png` and `node_modules\@types` are untouched, while `u:/pw@db`,
`u:\pw@db`, `a:/secret@host`, `x:\pass@h` and `path=E:\x@y` (one separator) go. **The
residual case: `u:/p/w@db` is kept**, a one-letter user whose password holds a second separator,
indistinguishable from a drive path without a list of hosts. **`mailto:` is kept under the same
`:` guard** (ruling (c)): it is checked on the part after the key name, so `href=mailto:jo@x` is
kept, and only when its `:` is the token's one `:` before the last `@`, so `mailto:u:pw@x`, which
main kept, now goes. Because both exceptions need the token's only `:`, a credential later in a
token that holds a path or a `mailto:` is still found (`path=C:\x\y.log,dsn=app:secret@db` is
`path=<redacted>@db`; the review's six shapes are each test rows). **Image digests are kept, by
their form** (ruling (b)): when the token's last `@` is followed by `sha256:` and exactly 64 hex
digits, or `sha512:` and 128, then the token's end or a byte that is not alphanumeric, that `@`
is the reference's digest and rule 3 reads the token without it, so `nginx:1.25@sha256:…` is
kept and `u:pw@registry.test/nginx@sha256:…` still loses `u:pw`. No list of registries is
needed; the price is that a password-bearing `u:pw@sha256:<64 hex>`, whose "host" would be
`sha256` with a 64-hex-digit port, is kept. Rules 1 and 2 are unchanged, and **a URL is theirs,
not this rule's: `postgres://user:/pw@h` leaks on main and here**, because rule 2 reads the
authority `user:` as a host with an empty port; that, and two shapes rule 3 has kept since
DIAG-16 (`user@host,u:pw@h`, whose first `@` comes before its first `:`, and `user:@host,u:pw@db`,
whose first `:` has no password), are filed as DIAG-19. Markers and the single scan are
unchanged; `without_digest` adds one backward scan to the token's last `@` and the `:` guard one
forward count to it, so the pass stays linear. Tests (`euc_redact`):
`a_schemeless_rule_keeps_paths_key_names_and_digests` (the three shapes, the review's C1 to C3
rows with no `secret` or `pw` left, the residual `u:/p/w@db`, a digest after credentials, and six
digest near-misses that still go), `every_diag16_shape_is_still_redacted` (each rule 3 probe, none
showing `pw`), the C2 test's `DSN=` row now keeping its key, and three more linear-pass shapes.
`euc_diagnostics`' `a_crash_message_writes_no_dsn_credentials` gains `app:pw3@db?next=https://h`,
written `<redacted>@db?next=https://h`.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1090, with its review's ruling applied. The shapes still kept are DIAG-19. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### DIAG-19 Userinfo shapes the redaction still keeps: an empty port, an early `@`, an empty password

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | DIAG-18 | todo |

**Goal.** Filed by the #1090 review (`reviews/p4m-pr1090-review.md`, C5). Three shapes keep a
password on main and after DIAG-18, each checked by running `redact_url_userinfo`:
`postgres://user:/pw@h` (rule 2 reads the authority `user:` as a host with an empty port, so
its `@` past the `/` is taken for a path's), `user@host,u:pw@h` (rule 3 sees the first `@`
before the first `:` and reads `user@host:path`), and `user:@host,u:pw@db` (rule 3 sees an empty
password at the first `:` and keeps the whole token).

**Scope.** In rule 2, an empty port (`host:` followed by `/`, `?` or `#`) is a port only when no
`@` follows in the token; otherwise the userinfo runs to the token's last `@`, as for a broken
URL. In rule 3, the `user@host:path` and `user:@host` exceptions keep only their own part of the
token, so a later `x:y@` in the same token is still found, as DIAG-18 made the drive-path and
`mailto:` exceptions do. Every shape DIAG-16 and DIAG-18 keep or redact stays as it is
(`http://h:/a@b` is the open question: say which way it goes).

**Done when.** `euc_redact` tests for the three shapes and for each DIAG-16 and DIAG-18 row;
the linear-pass test; `cargo test -p euc_diagnostics` and `-p euc_agent_surface --features
host`; `cargo run -p xtask -- ci`.

**Review.** Security (credentials leaving the device).

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (capture log, redaction).

## Module rules for implementers

1. Diagnostics never allocates in a crash path.
2. Metric names are `euc.<module>.<name>`, lower case; modules register their own.
3. Tracy and `tracing` types do not appear in other crates' public APIs.
4. Disabled scopes cost one branch.
