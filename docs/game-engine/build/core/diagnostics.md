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
  zones and `trace.json` spans with frame numbers; the RHI calls in (DIAG-05, review).
- `src/capture.rs`: `ProfilerHooks` **struct** wrapping Tracy spans and a `trace.json` writer.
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
| M1 | M | DIAG-01, RHI-02 | review |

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
| P4 | M | DIAG-06 | todo |

**Scope.** A capture writes a folder with `trace.json`, a metrics CSV and the log tail; verification
keeps capture folders from local gate runs (there is no hosted CI) and the studio lists them.

**Spec.** Task slicing step 8; [Evolution path](../../modules/core/diagnostics.md#evolution-path) v2.

### DIAG-08 Rolling capture ring

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | DIAG-07 | todo |

**Scope.** A 10-minute rolling capture for flagship soaks, budget-breach diffs an agent can act on.

**Spec.** [Evolution path](../../modules/core/diagnostics.md#evolution-path) v3.

### DIAG-09 Frame-end aggregate and the metric benches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | DIAG-04 | review |

**Goal.** The `euc.diagnostics.aggregate` job, or the kernel's frame end, calls `Metrics::merge`;
today nothing on main outside the crate's tests calls `Metrics::record` or `Metrics::merge`. Add
`bench_counter_inc` (keyed `record`), `bench_histogram` and `bench_aggregate`, recording samples for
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

### DIAG-10 `Metrics::record` within its budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | DIAG-09 | todo |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-a.md` N7). DIAG-09's `bench_counter_inc` and `bench_histogram` measured about 31 ns in a container, against a counter increment target of 8 ns and a 20 ns hard limit. `Metrics::record` clones an `Arc` and searches its keys linearly on every call. Give callers a registered handle (or an index) so a record is a lookup-free atomic or local write, keeping the keyed `record` for tools.

**Tests.** The two benches within budget on the reference machine (a VER-20 person check); recorded values unchanged.

**Spec.** [diagnostics.md](../../modules/core/diagnostics.md) (metrics).

## Module rules for implementers

1. Diagnostics never allocates in a crash path.
2. Metric names are `euc.<module>.<name>`, lower case; modules register their own.
3. Tracy and `tracing` types do not appear in other crates' public APIs.
4. Disabled scopes cost one branch.
