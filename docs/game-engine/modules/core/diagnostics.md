# Diagnostics (`euc_diagnostics`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_diagnostics` (subscriber, metrics, budgets, debug draw, crash reports), `euc_diagnostics_macros` (`profile_scope!`, `euc_check!`, `euc_invariant!`), `euc_redact` (L0 leaf, no `euc_*` dependency: the one URL and DSN credential redaction, DIAG-16) |
| Depends on | [runtime-kernel](runtime-kernel.md) (implements `ProfilerHooks`), [memory](memory.md), [math](math.md). Requested peer edges: [platform](platform.md), [reflection](reflection.md) (see Integration points); `euc_redact` (DIAG-16), which [engine-mcp](../ai-tooling/engine-mcp.md)'s `euc_agent_surface` links too, under `host` |
| Used by | Every runtime crate for spans, metrics and budgets; [rhi](../rendering/rhi.md) (GPU spans, crash attachment); [renderer](../rendering/renderer.md) (draws `DebugDraw`); editor-shell (studio); [telemetry-liveops](../build-ops/telemetry-liveops.md); [engine-mcp](../ai-tooling/engine-mcp.md); [verification](../ai-tooling/verification.md) |
| Phase first needed | P1 (v1), GPU spans by P2, net metrics by P3, v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Tracing init, a log ring that drops Debug before Warn, counters, gauges, histograms, `profile_scope!`, `euc_check!` / `euc_invariant!` (the failure log keeps the latest 256), budget monitors including `assert_clean`, debug lines, the `CrashReport`, the one crash format: JSON with build id, session, kind (`Panic`, `Signal`, `Exception`, `Hang`, `DeviceLost`), message, thread, frames, log tail, time and optional attachments (`CrashAttachment`: a name and JSON text, such as the RHI's `rhi.gpu_crash`, added with `with_attachment` and read with `attachment`; reports without the field still read), written to `crashes/<session>/report.json` (`crash_dir`, `CrashReport::write`) and read with `CrashReport::read`, `find_crash_reports` and `by_session`; `write_crash_report` is a thin wrapper that writes a panic report, and nothing uploads here (`set_crash_identity` sets the release id and session, which default to `dev` and a number from the start time and process id; `set_release_id` sets the release id alone and `release_id` reads it: the game client sets the installed manifest's at start, and nothing is stamped at compile time, PKG-14), and a crash-tail copy with no allocation. `log_capture()` is a `tracing` layer that keeps the latest 20,000 records with level, target, message and fields, for the studio's output log. `TracyProfiler` implements the kernel's `ProfilerHooks`: installed with `JobSystem::set_profiler`, every job and wait is a Tracy span and a begin and end event, worker parks are `euc.kernel.parked` spans, kernel zones (`JobSystem::zone`) are spans of their own name, and each frame mark is a Tracy frame and an instant event. `trace_json` writes the events with monotonic timestamps and a thread id each; `job(name, work)` profiles a closure outside the job system. Tracy's C++ client is behind the crate's `tracy` feature, off by default, for profiling builds (`--features euc_diagnostics/tracy`). On Linux it makes `dlclose` a no-op in the whole process, so a host built with it never unmaps a plugin library. With it the client uses `manual-lifetime`: it and its helper thread start on the first `TracyProfiler::new`, never at load. Without it Tracy calls do nothing, and events and `trace.json` are the same (reviews/wthr09-dlclose-ruling-2026-12-19.md). Tracy types stay inside this crate. It depends on the kernel, never the other way: `publish_latency` sets the `euc.kernel.latency.*` gauges (`LATENCY_METRICS`, in microseconds) from a frame's `LatencyMarkers`. Memory's and math's adapters (item 17, DIAG-D10): `publish_memory` turns a `BudgetReport` into `euc.mem.*` gauges (totals, tags over budget, and each named tag's reserved bytes), `publish_alloc` does the same for the counting allocator, and `publish_math` sets `euc.math.strict` and `euc.math.fp_env_ok` (`MEM_METRICS`, `MATH_METRICS`). Every fixed memory tag has a gauge, and `euc.mem.hard_bytes` sums top-level tags, since a parent's budget holds its children's. In a browser build `publish_memory_system` also sets `euc.mem.linear_bytes`, the wasm module's linear memory (`publish_linear_memory`, MEM-18); elsewhere that row is not measured. `memory_config` reads memory's boot configuration from the `mem.*` settings and a game's budget profile files (`parse_budget_profile`, RON with an optional built-in `base`) for `MemorySystem::configure` (MEM-13). `apply_cvars` reads `mem.leak_sample_rate` and calls the memory setter it is given (`MemorySetters`, whose `process()` sets memory's `LeakTracker`), and `math.strict` turns strict mode on or off. `memory_report_json`, `top_tags_json` and `leak_diff_json` turn memory's budget report and leak diffs into the JSON the `mem_*` tools return (MEM-05). With the `tools` feature this crate has the `mem_*` agent surface itself (`MemorySurface`: `mem_report`, `mem_top_tags`, `mem_pressure`, `mem_leak_status`, `mem_leak_sampling`, `mem_leak_mark`, `mem_leak_diff`) over an optional edge to `euc_agent_surface`, and turns on memory's `leak-sampling`; `euc_engine_mcp` registers it. The `math.*` agent commands are not built.

**Done (phase 3 net metrics).** `MetricRegistry`, the metric catalogue: modules register `MetricDesc`s (static name, counter or gauge, unit, help); names must be `euc.<module>.<name>` in lower case, re-registering the same description is a no-op, a conflicting one is refused, and the catalogue holds at most 4,096. `snapshot(metrics, prefix)` joins the catalogue with the values in `Metrics`. Transport registers the fifteen `euc.net.transport.*` metrics (packets, bytes, losses, resends, malformed and rate-limited packets, refused handshakes, connections, mean RTT, jitter and loss, send and receive rates); this crate names none of them.

**Done (DIAG-04).** The registry has histogram metrics (`MetricDesc::histogram`) and interned keys: `MetricRegistry::key(name)` returns a `MetricKey`, its index in the catalogue. `Metrics::record(key, value)` adds a sample to the calling thread's own shard with relaxed atomics and no lock after that thread's first record; `Metrics::merge` sums every shard at frame end into the count, sum and five-bucket histogram that `Metrics::recorded(key)` and `snapshot` read.

**GPU spans (DIAG-05, done).** GPU spans share the CPU timeline: `TracyProfiler::record_gpu_spans(&[GpuSpan])` adds each pass as a Tracy GPU zone (a GPU context whose clock is the profiler's) and as a `trace.json` complete event on the `GPU_TRACE_TID` thread with its frame number, and frame marks carry their frame number too. `TracyProfiler::clock` is the `ProfilerClock` the events are stamped with; the RHI takes it (`Device::use_profiler_clock`) and hands its resolved passes over with `Device::record_gpu_spans`, so diagnostics does not depend on the RHI.

**Done (DIAG-06).** Overlay page models (`overlay.rs`, data only): `OverlayPages` keeps the frame, memory, jobs, net and streaming pages (`OverlayPageId`), each the registry's rows under its prefixes (`euc.frame.` and `euc.kernel.latency.`, `euc.mem.`, `euc.kernel.jobs.`, `euc.net.transport.`, `euc.io.`) with a 120-sample sparkline ring per row. `sample` reads each value once a frame and re-reads the registry's rows only when it grows, so sampling allocates nothing; `view_into` fills a `PageView` (a title and at most 16 `OverlayRow`s), and an empty page says "No data", or "No session" for net. `publish_frame` sets `euc.frame.time_us` and `euc.frame.fps` (`FRAME_METRICS`), `publish_jobs` the `euc.kernel.jobs.*` gauges from a `JobStats` (`JOB_METRICS`), and `publish_memory_system` the memory gauges from the process's `MemorySystem`. `OverlaySettings::from_lookup` reads `diag.overlay` (the page at start, `off` hides it; pages not built yet show the frame page) and `diag.overlay_key` (F1 to F12, F3 by default). `OverlayPageId::next` cycles frame, memory, jobs, net, streaming, off. The streaming page (IO-13) shows the `euc.io.` rows, which `euc_client` publishes from its content's IO service while the page shows. The game client draws the pages with `euc_ui` (see the runtime-kernel spec's game client); this crate has no UI dependency.

**Done (GPU frame time, KERN-17, done).** `FRAME_METRICS` has `euc.frame.gpu_us` (gauge, µs, like `euc.frame.time_us`) after the frame time and the frame rate. `publish_gpu_frame` sets it from the sum of a frame's pass timings, or removes it when passes are not timed (`Metrics::remove_gauge`, `has_gauge`). A gauge with no value is not measured: its overlay row keeps its place and shows `—` with no sparkline (`OverlayRow::measured`), and `MetricRegistry::snapshot` says so (`MetricRow::measured`), so nothing shows a GPU time that was never measured. The game client publishes it each frame from `Renderer::pass_timings`.

**Done (modules and symbols, TELE-06, done).** `CrashReport` gains `modules` (`serde(default)`, so older reports read): for each loaded image the platform's hook could read, its file name without a folder, its GNU build-id, its load bias and the range of its executable segments. `euc_diagnostics::symbols` holds what a writer and a reader of symbols share, with no ELF code and no compression: `ModuleId`, the versioned `SymbolTable` (encode, decode that refuses anything else without a panic, `lookup`, and `resolve`, which looks a return address up at `offset - 1`), the store paths, `rebase` (a report's frames to `m<index>+0x<offset>`, which is what leaves a device) and `symbolicate`. **Done (file and line, TELE-20).** `symbols` gains `SourceLocation`, `display_source_path` (the remap's `/build/` and a Cargo source folder dropped, as Cargo's `trim-paths` gives them) and `symbolicate_located`, which `symbolicate` calls with no locations. A new `debuginfo` module behind the `debuginfo` feature (`gimli`, `read` only) reads a stored unstripped ELF file: its build-id must be the module's, and every DWARF line program in `.debug_line` gives the file and line of each asked offset (`LineTables::locate`, and `locate_return_addresses` at `offset - 1`), never panicking on any bytes. No shipping build turns the feature on.

**Done (server tick metrics, KERN-24, done).** `SERVER_METRICS` are the `euc.kernel.server.*` metrics of the kernel's server tick loop: `ticks`, `dropped_ticks`, `overruns` and `over_budget` counters, and `tick`, `busy_us` (thread CPU time where the platform has a thread clock), `wall_us` and `late_us` gauges of the last tick. `publish_server_tick(metrics, report)` sets them from a `TickReport`.

**Resolution (delegated review, 2026-11-13).** A build has two ids with a fixed mapping, because no single id can do both jobs. Code identity is the binary's GNU build-id: symbols are keyed by it and by nothing else, and a crash report names it for each module. Release identity is packaging's `BuildId(u128)`: the manifest records its binary's GNU id, and the symbol store's `builds/<release id>.json` lists a release's binaries. `EUC_BUILD_ID` and telemetry's `BuildId(u64)` stay as they are, and symbolication does not depend on them. PKG-14 brings the run-time id to the release id (reviews/tele06-plan-review.md, R12). A person may revisit this.

**Done (frame-end aggregate and metric benches, DIAG-09, done).** `MetricsAggregatePlugin` (plugin `euc.diagnostics`) adds an `euc.diagnostics.aggregate` callback, last in the kernel's `Present` phase, that calls `Metrics::merge`, so an app on the kernel's frame loop merges every thread's shards at each frame end; the game client merges its overlay metrics at the start of each frame, where the last one ended. The merge runs on the frame loop's thread, not as a pool job: a phase callback has no handle on the app's pool. `tests/bench.rs` holds `bench_counter_inc` (a keyed `record`; since DIAG-10 a `MetricRecorder::record`), `bench_histogram` (32 histograms, values over every bucket) and `bench_aggregate` (`merge` over 14 threads' shards of 1,024 keys), recording through `euc_verify_harness::bench` for the baseline rows; the reference-machine samples are a person's run. The crash-tail half of `bench_aggregate#2` waits for the crash tail.

**Built (a metric record within its budget, DIAG-10, review).** `Metrics::recorder()` returns a `MetricRecorder` on the calling thread's shard for that `Metrics`, the one the keyed `record` writes there; `MetricRecorder::record(key, value)` is index arithmetic, one `OnceLock::get` and plain relaxed stores, with no thread-local lookup. A slot has one writer, the thread that owns its shard, so `Slot::add` loads and stores instead of read-modify-writes, wrapping as `fetch_add` did and summing by the same expression, so totals are bit-identical. The recorder is neither `Send` nor `Sync` (`compile_fail` doctests for both), which keeps that invariant, and is scoped: one per job, batch or frame update, never in a world system or a resource. Breaking the invariant could only lose updates: every field is an `AtomicU64`, so a merge on another thread never reads a torn value; one that runs during recording may see one field of a sample and not the next, and the next merge is exact. The keyed `record` stays for tools, without its per-call `Arc` clone. `bench_counter_inc` and `bench_histogram` record through a recorder; `bench_record_keyed`, with no budget row, times the keyed path. In a shared container, release: 2.6 ns and 6.2 ns (24.2 and 24.6 ns before), keyed 4.6 ns; the reference-machine samples are VER-20's. Miri runs the metrics tests.

**Capture sessions (DIAG-07, done).** `CaptureSession::start(root, label, settings)` marks where a capture begins in the log (and, `with_profiler`, in a `TracyProfiler`'s events, `trace_mark`); `sample(frame, registry, metrics)` adds one row of every registered metric a frame; `breach` notes a `BudgetMonitor` over its limit; `stop` writes `<root>/<started unix ms>-<label>/` with `trace.json` (the profiler's events since the start), `metrics.csv` (`frame` and one column per metric, sorted by name), `log.txt` (the log records since the start in the log export form) and `breaches.json`, and the `capture.json` manifest (`CaptureInfo`, schema 1: label, build id and session, times, frames, each file's bytes and what was cut), all written into a partial folder and renamed into place. `list_captures(root)` reads the manifests newest first; `prune_captures` keeps the newest `diag.capture_keep`. Bounds, the newest kept in each: `diag.capture_max_frames` rows, `diag.capture_log_lines` lines, 1,024 breaches and `diag.capture_max_mb` per capture (`CaptureSettings::from_lookup`). The manifest names files only, the label is cut to `a-z 0-9 - _`, and the log tail writes `<redacted>` for fields named as secrets or personal data and `~` for the home folder. The names (DIAG-12, done) come in three lists. `PRIVATE_FIELD_PARTS` match anywhere in the name: `token`, `secret`, `passw`, `credential`, `auth`, `cookie`, `apikey`, `jwt`, `bearer`, `ipv4`, `ipv6`, `email`, `user`, `account`, `addr`, `session`, `ticket`, `phone`, `private` and `signature`. `PRIVATE_FIELD_WORDS` (`key` and `ip`) match as a whole word, with words split at punctuation and at camelCase boundaries, so `clientIp`, `peerIP` and `keyId` match while `keyframes` and `shipId` do not. `PRIVATE_FIELD_PREFIXES` match at the start of any word: a platform id such as `steam`, `epic`, `psn`, `xbl` or `xuid`, so `player_steam_id` matches. A game adds its own parts with `CaptureSession::with_private_fields`. A field's whole value is redacted too when it names a private member: an identifier or quoted string followed by `:` or `=`, as in a Debug-formatted struct (`?request` holding a `token`), a map, or `key=value` text. The scan reads inside quoted strings too. Redacting the whole value is the safe side: it also hides an error or input dump that names such a member, which costs debug detail. Every other field's value first has the credentials of each URL and DSN in it replaced by `<redacted>` (DIAG-15, done; widened by DIAG-16, done: `euc_redact::redact_url_userinfo`, the one rule the engine tools' audit uses too). A URL's scheme is the run before `://` trimmed to its first letter (so `-https://u:p@db` is a URL); its authority runs to the first `/`, `?`, `#` or whitespace and the userinfo to its last `@`, so `postgres://admin:pw@db/app` is written `postgres://<redacted>@db/app`. When the authority holds no `@` but the token does (to ASCII whitespace, a control character, `"`, `<`, `>`, `` ` `` or the next `://`) and the authority's text after its first `:` is not a port, the userinfo runs to the token's last `@`, so a password holding a raw `/`, `?`, `#` or Unicode whitespace goes (`postgres://app:Xy/9+k=@db` is `postgres://<redacted>@db`) while `http://h:8080/a@b` is kept. A token with no `://` whose first `:` comes before its first `@`, with text between, is a scheme-less `user:pw@host` and goes up to its last `@` (`app:pw@tcp(127.0.0.1:3306)/db`), except `mailto:`; `user@host:path` is kept. Its userinfo starts after the last `=`, `;`, `,` or `(` before that `:`, so a key name stays (`key=<redacted>@host`); a drive letter with `:\` or `:/` there, with another separator before the last `@` and no other `:` before it, is a Windows path, not a user (`D:\ui\button@2x.png` is kept, `u:/pw@db` goes, and the look-alike `u:/p/w@db` is kept); `mailto:` is kept only under the same one-`:` guard, so a credential later in such a token still goes; and an image digest at the token's last `@` (`@sha256:` and 64 hex digits, `@sha512:` and 128) is not a userinfo's, so `nginx:1.25@sha256:…` is kept (DIAG-18, review). A URL with an empty port before its password (`postgres://user:/pw@h`), and `user@host,u:pw@h` and `user:@host,u:pw@db`, still keep their password: DIAG-19. The pass errs toward hiding, so a broken URL's last `@` in later text hides that text too. The value is then scanned for IP and email addresses by their shape (DIAG-13, done), and each one found is replaced in place by `<redacted>`, the rest of the value kept: an IPv4 address (four dotted numbers of 0 to 255, alone, with an optional `:port`), an IPv6 address (a run std parses as one, holding a digit and standing alone, with an optional `%zone`, or bracketed with an optional `:port`; when a word touches the run, as in `src:2001:db8::1` or `Peer{addr:fe80::1}`, the address may start after any `:` in it), and an email (`local@domain`, a local part of RFC 5322 atext or non-ASCII, the domain holding a dot and ending in two letters or more, an `xn--` label or a non-ASCII one; `local@[address literal]` goes whole). So `%from` holding `10.0.0.1:7777` is caught under any name, while a version (`1.2.3`), a time (`12:30:05`), a path (`a::b`, `euc_net::Peer`, `f32::EPSILON`) and a hash are kept. Known gaps: a four-part version whose parts are all 255 or less (`1.0.0.0`) reads as an IPv4 address and goes, and an IPv4 address touching a letter or `_` (`id_10.0.0.1`) is kept; a bare IPv6 address of hex letters only (`fe::ab`) is kept, a path of short hex segments with digits (`a1::b2`) goes, `addr:::1` is kept, and when a word touches an address's first group (`x2001:db8::1`) that group is left; an email with a quoted local part (`"jo doe"@example.com`) or written with "at" and "dot" (`jo at example dot com`) is kept. Message text is not redacted: secrets and personal data go in fields, and a credential formatted into a message reaches the capture file. One capture runs at a time per process (`CaptureError::Busy`, `capture_active`); with none, nothing is sampled. `capture_root(base)` is `EUC_DIAG_CAPTURE_DIR` or `<base>/captures`; the gate runner sets the variable to `<run>/<gate>.captures/` and names that folder on the gate's findings. The game client has `start_capture`, `stop_capture` and `is_capturing`. The agent commands (DIAG-11, done) are `CaptureSurface`, with the `tools` feature: `diag_capture_start` (`{label}` to `{capture_id}`) and `diag_capture_stop` (`{capture_id}` to the folder and each file's path and bytes, pruning past `diag.capture_keep`), both under the `diag.write` permission (DIAG-14, done; they were under `capture`, which `--read-only` grants), which `--read-only` refuses and whose MCP hint is not read-only, and in the audit log as every call is, and the read-only `diag_captures`; a stop's files count toward the token's `mcp.quota_capture_mb` beside images (`ToolOutput::written_bytes`), and a start past the quota is refused; `euc_engine_mcp` registers it over `capture_root(<root>/.eucalyptus)` with the project's saved `diag.capture_*` values (`CaptureSettings::from_lookup` over `config/`), so a stop prunes to the project's `diag.capture_keep`, not 20. A capture samples metrics only when its host calls `CaptureSurface::sample` once a frame from a clone it kept; the engine tools' headless sessions have no metric registry, so their captures hold the log tail and the manifest with no metric rows. Not built: the studio's list and the boot capture `diag.capture`. The sketch's `Capture::start`/`stop` with a `CaptureId` is built as the owned `CaptureSession`.

**Done (free text redaction, PLAT-30, done).** `redact_text(value, home)` writes the home folder as `~` (whole folder names) and then replaces URL userinfo (DIAG-15) and IP and email addresses by their shape as the capture log does; `home_dir` is public. Telemetry redacts a crash upload's message with it; since DIAG-16 (done) that includes a password cut short by a raw `/`, `?` or `#`, a glued scheme and a scheme-less `user:pw@host`. Since PLAT-35 (done) `redact_text(value, homes)` and the capture log use platform's one rule: `home_dirs` (re-exported) and `home_to_tilde`, which on Windows read both `USERPROFILE` and `HOME` in both spellings.

**Still to do.** The sketch's `GpuSpan::record(name, GpuQueueLabel, …)` is built as the method `TracyProfiler::record_gpu_spans(&[GpuSpan])`, with no queue label; and item 5's per-pass `euc.gpu.<pass>` histogram is not built (DIAG-05). The `CrashReport`'s `tail.txt`, `write_nonfatal` (the RHI writes its device-lost report with `CrashReport::write` itself), and lookup by session for the engine tools, the `math.*` agent commands, and naming the return addresses in leak diffs. A Tracy GUI capture needs a connected profiler. The 0.08 ms shipping tax is not measured here. Render features time their passes through their own timestamp pools, so they do not show as GPU spans until they move to `Device::timed_pass`, and no client installs the profiler yet. The budgets, tick and slowest-spans pages, and the shipping build's single page, are still to do (v2, P4). Transport and the job system do not publish into the client's `Metrics` themselves: a game calls `publish_jobs` with its pool's stats, and the net page shows "No session" until the session's transport metrics reach the client's registry.


## Purpose and scope

`euc_diagnostics` is how the engine proves it is inside its budgets. It owns structured logging,
CPU and GPU profiles on one timeline, the metrics registry, budget monitors, the debug-draw
command buffer, overlay page data, assertion macros, and the `CrashReport` document. Every other
module emits `tracing` spans named `euc.<module>.<system>` and registers the budgets from its own
doc here. Agents and CI read the same numbers the overlay shows.

The crate sits under almost everything, so its hot path has to be cheaper than the work it
measures. A disabled scope is one predicted load. A counter increment is a thread-local add.
Nothing on a per-entity or per-draw path takes a lock or allocates.

**In scope**

- A `tracing` subscriber, a fixed log ring, and level filtering per module.
- `profile_scope!` and the `ProfilerHooks` implementation that turns kernel jobs into profiler zones.
- Ingestion of CPU-calibrated GPU spans. This crate never talks to a device; [rhi](../rendering/rhi.md) pushes intervals.
- `Metrics`, `MetricKey`, counters, gauges and histograms.
- `BudgetMonitor`: target, hard limit, window, and a `BudgetAlert` when the hard limit holds.
- `DebugDraw`: lines, shapes and text, recorded in world space and consumed by the renderer.
- `OverlayPage` data (rows and sparklines). Widgets belong to the editor and UI.
- `euc_check!` (content and network input: log, count, continue) and `euc_invariant!` (broken engine invariants: panic).
- The local `CrashReport`: preformatted crash tail, schema, the report file written next to platform's dump, non-fatal reports, lookup by session id. Platform writes the dump; [telemetry-liveops](../build-ops/telemetry-liveops.md) uploads the report (from P3).
- Capture sessions (trace + metric window) for agents and perf gates.
- Tools-only symbolication of leak stacks from [memory](memory.md), and the mirror cvars plus `mem.*` adapter that memory cannot register itself.
- The `math.*` agent adapter, which [math](math.md) cannot register itself (same pattern as `mem.*`).

**Out of scope (owned elsewhere)**

- Upload, consent, dashboards, the symbol server, hitch heatmaps: [telemetry-liveops](../build-ops/telemetry-liveops.md) reads `CrashReport` and `BudgetReport`. It does not write a local crash report.
- OS crash handlers, the out-of-process minidump writer, the annotation buffer: [platform](platform.md) (`CrashHook`, `euc_platform_crash`).
- GPU timestamp queries, breadcrumb buffers, vendor dumps: [rhi](../rendering/rhi.md) (`GpuTimestamp`); the dump is an attachment we store.
- Drawing the debug primitives and the on-screen HUD: [renderer](../rendering/renderer.md) and editor-shell (studio) / [ui-runtime](../gameplay/ui-runtime.md).
- Deciding a module's numbers: each module doc owns its table; this crate only stores and evaluates it.
- The `AgentSurface` trait: [engine-mcp](../ai-tooling/engine-mcp.md). We implement it, and we host memory's and math's adapters.

## What to build

1. **Subscriber**: one process-wide `tracing` subscriber installed at boot, before plugins. Spans and events accept structured fields (`tick`, `entity`, `cell`). Format strings are stored, not rendered, on the hot path.
2. **Log ring**: fixed records (dev 8 MB, shipping 1 MB) in a lossy MPSC ring. Overflow drops `TRACE`/`DEBUG` first and counts the drops. The editor output log and the crash tail read this ring.
3. **`profile_scope!`**: enters a `tracing` span named `euc.<module>.<system>` and, when a capture is active, a matching profiler zone. Disabled, it is a single relaxed load of the capture flag.
4. **`ProfilerHooks`**: `job_begin`/`job_end`/`wait_*`/`thread_park`/`thread_unpark`/`frame_mark` from [runtime-kernel](runtime-kernel.md) become zones and frame boundaries on the same timeline. Hooks are a no-op function table until capture starts.
5. **GPU spans**: `record_gpu_span(name, queue, begin_ns, end_ns)` where the nanoseconds are already on `EngineTime`. [rhi](../rendering/rhi.md) calibrates `GpuTimestamp`. We histogram `euc.gpu.<pass>` every frame and forward zones only while capturing.
6. **`Metrics` registry**: counters (monotonic), gauges (last value), histograms. Registration is startup-only and sealed with the memory tag table. Per-thread shards, summed once per frame by `euc.diagnostics.aggregate`.
7. **`MetricKey`**: interned `u32` for a static name `euc.<module>.<metric>`, cap 4,096 keys. Dynamic names are rejected (cardinality is a bug, not a feature).
8. **Histograms**: HdrHistogram, 3 significant figures, range 1 ns–60 s, for frame time, tick time, input-to-photon and queue latency. A gauge or counter is the wrong tool for those.
9. **`BudgetMonitor`**: binds a `MetricKey` to a target, a hard limit, a window (frames or samples) and a consecutive-breach count (default 3). Breach emits `BudgetAlert` and increments `euc.diagnostics.budget_breaches`.
10. **`DebugDraw`**: lines, AABB, sphere, capsule, arrow, axes, world text and screen text. Channels (`Physics`, `Nav`, `Audio`, `Net`, `World`, `Gameplay`, `Custom(u16)`) with a cvar mask. Capacity 64k commands per frame; overflow drops the lowest channel and counts it.
11. **Coordinates**: positions are `WorldPos` or a camera-relative `Vec3` plus an explicit space enum. No `f32` world positions, so `OriginShift` does not rewrite the buffer. The renderer converts at extract.
12. **`OverlayPage`**: named pages of `{label, value, unit, sparkline[120]}`. Built-ins: frame, tick, memory (from `BudgetReport`), top breached budgets, top 10 spans. Shipping builds keep a single FPS/budget page; the rest are `editor`/`tools`.
13. **Assertions**: `euc_check!` for content, network and asset input (log at `ERROR`, increment a counter, continue). `euc_invariant!` for broken internal invariants (panic with the span name). Matches the workspace rule: no panics on user input.
14. **`CrashReport`**: schema and writer. Each frame the aggregate job refreshes a 32 KB preformatted tail (last 64 log lines, frame, tick, pressure, top 8 breaches, build id, session id) that the platform `CrashHook` copies with no allocation and no locks. Non-fatal path (`write_nonfatal`) for GPU device-lost. Lookup by session id for [engine-mcp](../ai-tooling/engine-mcp.md).
15. **Capture sessions**: `Capture::start/stop` writes a Chrome trace, a metric CSV and a budget-breach list into a directory. Agents attach the directory to a failing perf gate.
16. **Leak symbolication** (`tools` only): resolve [memory](memory.md) leak-diff instruction pointers to `function + offset` using local debug info. No network. Shipping builds store the raw pointers.
17. **Memory mirrors and adapters**: register the `mem.*` cvars from [memory](memory.md) and call its setters. Host the `mem.*` agent commands, and the `math.*` commands from [math](math.md), through `euc_agent_surface` under the `tools` feature, because neither crate depends on it.
18. **Headless queries**: the agent commands in Agent surface, all read-only except capture start/stop and cvar sets.

## How it works

### One timeline

```mermaid
flowchart LR
    subgraph producers [Producers, any thread]
        SYS["systems: profile_scope / metrics"]
        JOB["kernel ProfilerHooks"]
        GPU["rhi: record_gpu_span"]
        DRAW["DebugDraw::line / text"]
    end
    SYS --> RING[Per-thread shards and log ring]
    JOB --> RING
    GPU --> RING
    DRAW --> DBUF[Debug-draw write buffer]
    RING --> AGG["job euc.diagnostics.aggregate<br/>once per frame"]
    AGG --> MET[Sealed metric snapshot]
    AGG --> BUD[BudgetMonitor]
    AGG --> TAIL[32 KB crash tail]
    AGG --> PAGE[OverlayPage]
    MET --> READ[Editor, telemetry, agents, tests]
    BUD --> READ
    DBUF --> SWAP[Swap at frame boundary]
    SWAP --> RND[renderer DebugDraw feature]
    TAIL --> HOOK[platform CrashHook, signal-safe copy]
```

### Threads and memory

This crate spawns no OS threads. Aggregation is one kernel job at the end of the frame
(`TaskPriority::Normal`, name `euc.diagnostics.aggregate`), after gameplay and after GPU timestamp
readback has been submitted for the previous frame. The Tracy client library, in a build with
the `tracy` feature, starts its own helper thread when a `TracyProfiler` is made, inside that
dependency; we do not. See Risks for the thread-policy note.

| Store | Where | Budget |
|---|---|---|
| Log ring | one MPSC of fixed 128 B records | 8 MB dev / 1 MB shipping |
| Metric shards | one array per worker, 4,096 slots | ≤ 1 MB |
| Histogram state | process-wide, ~2 KB each, ≤ 64 histograms | ≤ 256 KB |
| Debug draw | double buffer, 64k commands × 32 B | ≤ 4 MB |
| Crash tail | preallocated, refreshed every frame | 32 KB |
| Sparkline history | 120 frames × overlay rows | ≤ 256 KB |

All of it is charged to `MemTag::Diagnostics`. Dev hard limit 32 MB, shipping hard limit 8 MB.
The aggregate job allocates nothing; it writes into these buffers.

### Hot path

`profile_scope!("euc.physics.step")` expands to a scope guard. If the capture flag is clear and
the span level is off, the only work is the flag load. Field values are written only when the
span is actually recorded. `Metrics::counter(key).inc()` is `fetch_add` on the calling thread's
shard (the kernel's worker id, or a small external-thread table for the audio and IO threads).
As built (DIAG-10), a hot path records through a `MetricRecorder` that holds its thread's shard,
and a slot's one writer stores instead of `fetch_add`.

Histograms record on the calling thread into a thread-local HdrHistogram and merge at aggregate
time (HdrHistogram addition is exact). There is no shared histogram lock.

### Budgets

A monitor stores `(key, stat, target, hard, window, breach_frames)`. `stat` is `Mean`, `P99`,
`Max` or `Last`. Each aggregate:

1. Fold shards into the sealed snapshot for frame N.
2. For each monitor, reduce the window and compare with `hard`.
3. On the `breach_frames`-th consecutive failure, push a `BudgetAlert` (ring of 256, drop oldest)
   and count it. Clearing below `target` resets the streak, so a value between target and hard
   warns without paging.
4. Tests call `BudgetMonitor::assert_clean(last_n_frames)`, which fails if any alert fired.

Monitors are data, registered from each module's plugin `build`, not hard-coded here. A module
that ships a budget table in its doc without a matching registration fails a reflection-style
lint test (`diag.budgets_covered`).

### Debug draw

Commands are POD records: op, channel, colour (`Vec4`), two `WorldPos` or a `Vec3` plus
`Space::{World, Camera, Screen}`, and a short inline text (48 B, longer text is dropped and
counted). Threads record into a thread-local chunk and append the chunk at the first safe point
(end of the job, via a hook in `ProfilerHooks::job_end` when the chunk is non-empty). The
renderer takes the read buffer during `Extract` and the indices swap at the frame boundary the
kernel already defines. Persistent commands (`lifetime_frames`) are rewritten into the next write
buffer by the aggregate job, not stored separately.

### Crash path

The only code that runs inside a signal handler is `CrashHook::write`, registered at boot: it
`memcpy`s the 32 KB tail into the platform annotation buffer and returns. The tail was formatted
on the previous frame by the aggregate job, so the handler does not format, allocate or lock.
The out-of-process handler writes that buffer next to the minidump. `CrashReport::load` parses
it back. Non-fatal reports (GPU device lost, hang dump while the process still lives) go through
`write_nonfatal`, which may allocate and which embeds the rhi JSON attachment unchanged.

`session_id` is the [engine-mcp](../ai-tooling/engine-mcp.md) session id when a headless session
is active, otherwise a boot id. `diag.crash_get` returns the latest report for that id.

## Public API sketch

Signatures only. Names here are the ones other crates call. Bodies omitted.

```rust
// ---------- Boot ----------
pub struct DiagnosticsDesc {
    pub shipping: bool,                 // shrinks rings and disables TRACE
    pub capture_on_boot: bool,          // tools/CI
    pub log_dir: PathBuf,
}

pub struct Diagnostics;
impl Diagnostics {
    /// Before plugins. Installs the tracing subscriber and the empty ProfilerHooks table.
    pub fn init(desc: DiagnosticsDesc) -> Result<(), DiagError>;
    /// Called by the kernel once the JobSystem exists. Registers euc.diagnostics.aggregate.
    pub fn attach_kernel(jobs: &JobSystem);
    /// Implements euc_kernel::ProfilerHooks. Installed via JobSystem::set_profiler_hooks.
    pub fn profiler_hooks() -> &'static dyn ProfilerHooks;
}

// ---------- Spans ----------
/// `profile_scope!("euc.physics.step")` or `profile_scope!("euc.physics.step", tick = tick)`.
#[macro_export]
macro_rules! profile_scope { ($name:literal $(, $($field:tt)*)?) => { /* scope guard */ } }

#[macro_export]
macro_rules! euc_check { ($cond:expr, $($arg:tt)*) => { /* log ERROR, inc counter, do not panic */ } }
#[macro_export]
macro_rules! euc_invariant { ($cond:expr, $($arg:tt)*) => { /* panic if false */ } }

// ---------- Metrics ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct MetricKey(u16);

pub struct Metrics;
impl Metrics {
    pub fn key(name: &'static str) -> Result<MetricKey, DiagError>; // euc.<module>.<name>, ≤ 4096
    pub fn counter(key: MetricKey) -> Counter;
    pub fn gauge(key: MetricKey) -> Gauge;
    pub fn histogram(key: MetricKey) -> Histogram;                  // HdrHistogram, 3 sig figs
    pub fn snapshot() -> MetricSnapshot;                            // sealed frame, cheap clone of headers
}

pub struct Counter;
impl Counter { pub fn inc(&self); pub fn add(&self, n: u64); }
pub struct Gauge;
impl Gauge { pub fn set(&self, v: f64); }
pub struct Histogram;
impl Histogram { pub fn record_ns(&self, ns: u64); }

#[derive(Clone, Debug)]
pub struct MetricSnapshot { pub frame: u64, pub rows: Vec<MetricRow> }
pub struct MetricRow { pub key: MetricKey, pub name: &'static str, pub kind: MetricKind, pub value: f64, pub p99: Option<f64> }
pub enum MetricKind { Counter, Gauge, Histogram }

// ---------- Budgets ----------
pub struct BudgetMonitor;
impl BudgetMonitor {
    pub fn register(desc: BudgetDesc) -> Result<BudgetId, DiagError>;
    /// Test and agent helper: error if any alert fired in the last `frames` frames.
    pub fn assert_clean(frames: u32) -> Result<(), DiagError>;
    pub fn alerts() -> Vec<BudgetAlert>;
}

pub struct BudgetDesc {
    pub key: MetricKey,
    pub stat: BudgetStat,               // Last, Mean, P99, Max
    pub target: f64,
    pub hard: f64,
    pub window: u16,                    // frames
    pub breach_frames: u16,             // default 3
    pub unit: &'static str,             // "ms", "MB", "count", "B/s"
}
pub enum BudgetStat { Last, Mean, P99, Max }
pub struct BudgetAlert { pub id: BudgetId, pub frame: u64, pub value: f64, pub hard: f64 }

// ---------- GPU spans (called by euc_rhi, never queries the device) ----------
pub struct GpuSpan;
impl GpuSpan {
    pub fn record(name: &'static str, queue: GpuQueueLabel, begin_ns: u64, end_ns: u64);
}
#[derive(Clone, Copy, Debug)]
pub enum GpuQueueLabel { Graphics, Compute, Transfer }

// ---------- Debug draw ----------
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DebugChannel { Physics, Nav, Audio, Net, World, Gameplay, Custom(u16) }
#[derive(Clone, Copy, Debug)]
pub enum DrawSpace { World, Camera, Screen }

pub struct DebugDraw;
impl DebugDraw {
    pub fn line(channel: DebugChannel, a: WorldPos, b: WorldPos, color: Vec4);
    pub fn aabb(channel: DebugChannel, bounds: DAabb, color: Vec4);
    pub fn sphere(channel: DebugChannel, centre: WorldPos, radius_m: f32, color: Vec4);
    pub fn text(channel: DebugChannel, at: WorldPos, text: &str, color: Vec4);
    pub fn screen_text(channel: DebugChannel, px: Vec2, text: &str, color: Vec4);
    pub fn persist(frames: u16, f: impl FnOnce());   // commands inside live N frames
    /// Renderer takes this during Extract. Valid until the next swap.
    pub fn read_buffer() -> &'static [DebugCommand];
}

#[derive(Clone, Copy, Debug)]
pub struct DebugCommand { /* op, channel, color, space, positions, inline text */ }

// ---------- Overlay ----------
pub enum OverlayPageId { Frame, Memory, Jobs, Net }   // budgets, tick, spans arrive at v2
pub struct OverlayPages;
impl OverlayPages {
    pub fn sample(&mut self, registry: &MetricRegistry, metrics: &Metrics);
    pub fn view_into(&self, id: OverlayPageId, out: &mut PageView);
}
pub struct PageView { pub title: &'static str, pub rows: Vec<OverlayRow> }
pub struct OverlayRow { pub label: &'static str, pub value: f64, pub unit: &'static str, pub spark: [f32; 120] }

// ---------- Crash ----------
#[derive(Clone, Debug)]
pub struct CrashReport {
    pub session_id: u128,
    pub boot_id: u128,
    pub frame: u64,
    pub tick: u64,
    pub build: BuildId,
    pub reason: CrashReason,             // Fatal, Hang, GpuDeviceLost, Assert
    pub log_tail: String,                // already plain text, ≤ 32 KB
    pub budgets: Vec<BudgetAlert>,
    pub memory: Option<BudgetReport>,    // last successful report; absent if memory was the crash
    pub attachments: Vec<CrashAttachment>,
}
pub struct CrashAttachment { pub name: &'static str, pub json: String } // rhi GPU crash JSON, verbatim

impl CrashReport {
    pub fn latest() -> Option<CrashReport>;
    pub fn by_session(session_id: u128) -> Option<CrashReport>;
    pub fn write_nonfatal(reason: CrashReason, attachment: Option<CrashAttachment>) -> Result<PathBuf, DiagError>;
    /// Signal-safe hook body. Registered with platform; copies the preformatted tail.
    pub fn crash_hook() -> CrashHook;
}

// ---------- Capture ----------
pub struct Capture;
impl Capture {
    pub fn start(dir: &Path) -> Result<CaptureId, DiagError>;
    pub fn stop(id: CaptureId) -> Result<CapturePaths, DiagError>; // trace.json, metrics.csv, breaches.json
}

#[derive(thiserror::Error, Debug)]
pub enum DiagError {
    #[error("metric name {0} is not euc.<module>.<name> or the registry is full")]
    BadMetric(&'static str),
    #[error("budget {0} already registered")]
    DuplicateBudget(String),
    #[error("budget breach: {name} {value} > {hard} {unit}")]
    Breach { name: String, value: f64, hard: f64, unit: String },
    #[error("capture already active")]
    CaptureBusy,
    #[error("io: {0}")]
    Io(String),
}
```

`DAabb` and `WorldPos` come from [math](math.md). `BudgetReport` comes from [memory](memory.md).
`CrashHook` and `ProfilerHooks` are the platform and kernel types; we implement them, we do not
redefine them. `BuildId` is a content hash of the running binary, filled in by the build system.

## Data formats and schemas

- **Log record** (in the ring, 128 B fixed): `{level u8, target_id u16, frame u32, tick_lo u32, field_count u8, msg_id u16, payload[96]}`. `target_id` and `msg_id` index into a startup string table so the ring never stores heap strings. Text rendering happens on read.
- **Log export** (editor and `diag.log_tail`): line-oriented text, one event per line, `time_ns level target message {fields}`. Not a second source of truth.
- **Metric snapshot** (JSON, agent and telemetry): `{frame, rows: [{name, kind, value, p99?}]}`. Names are the static `euc.*` strings. No high-cardinality labels.
- **Budget table** (`budgets.ron`, merged from each crate's registration in tests): `{name, stat, target, hard, window, unit}`. The golden file is the union of every module's budget table. A missing row fails CI.
- **Chrome trace** (`trace.json`): Trace Event Format, phases `B`/`E`/`X`, process per OS thread, GPU queues as separate process ids. Frame marks are `I` events named `frame`. This is the interchange format; Tracy's own binary capture is an optional sidecar when the Tracy server is attached.
- **Crash report directory** `crashes/<session_id_hex>/`: `report.json` (`CrashReport` via reflection), `tail.txt` (the 32 KB buffer verbatim), `attachments/<name>.json` (rhi GPU crash JSON and any other caller attachment, unmodified). The minidump next to it is written by [platform](platform.md), not by us.
- **Capture directory** `<root>/<started unix ms>-<label>/`: `trace.json`, `metrics.csv` (`frame` then one column per key, sorted by name, one row per frame), `log.txt` (log export lines), `breaches.json`, and the manifest `capture.json` (DIAG-07).
- **Leak diff** (tools): memory's JSON plus a `symbol` string per site (`crate::fn+0xoffset`). Unresolved sites keep the raw pointer and a `resolved: false` flag.

**CVars owned** (prefix `diag.`). Memory's mirrors are registered here but owned by [memory](memory.md); they are not listed again.

| CVar | Default | Notes |
|---|---|---|
| `diag.log_level` | `info` (shipping `warn`) | `error`, `warn`, `info`, `debug`, `trace` |
| `diag.log_level.<module>` | unset | Overrides one module |
| `diag.capture` | false | Boot-time Tracy/Chrome capture |
| `diag.capture_keep` | 20 | Captures kept in a capture root |
| `diag.capture_max_frames` | 3600 | Metric rows one capture holds, the newest |
| `diag.capture_max_mb` | 64 | One capture's bytes on disk |
| `diag.capture_log_lines` | 2000 | Log lines one capture keeps, the newest |
| `diag.debug_draw` | true in dev, false in shipping | Master switch |
| `diag.debug_draw_mask` | all channels in dev | Bitmask of `DebugChannel` |
| `diag.overlay` | `frame` | Page name or `off`; the overlay key cycles the pages |
| `diag.overlay_key` | `f3` | `f1` to `f12` |
| `diag.budget_breach_frames` | 3 | Default for monitors that do not override |
| `diag.crash_tail_lines` | 64 | Refresh cost is part of the aggregate budget |

## Integration points

| Module | Diagnostics consumes | Diagnostics provides |
|---|---|---|
| [runtime-kernel](runtime-kernel.md) | `JobSystem`, `ProfilerHooks` install point, `FramePhase` for the aggregate job, `LatencyMarker` timestamps | `ProfilerHooks` implementation, frame/job zones, latency histograms |
| [memory](memory.md) | `BudgetReport`, `MemTag::Diagnostics`, leak-diff instruction pointers | Symbolication in tools builds; `mem.*` cvar mirrors; `BudgetMonitor` rows for each tag's hard bytes |
| [math](math.md) | `WorldPos`, `Vec3`, `Vec4`, `DAabb`; the pure functions behind `math.*` | `math.*` adapter on math's behalf (`tools` only) |
| [platform](platform.md) | `CrashHook` registration, `now_ns` timeline (via the kernel clock) | `CrashReport::crash_hook`, the 32 KB tail |
| [reflection](reflection.md) | `CVar<T>`, `Reflect` for `CrashReport` and `BudgetAlert` | Metric and budget catalogues as reflected tables |
| [ecs](ecs.md) | System names for span labels | Per-system timing histograms the ECS doc already expects |
| [rhi](../rendering/rhi.md) | CPU-calibrated GPU intervals, GPU crash attachment JSON | `GpuSpan::record`, `CrashAttachment` slot, `CrashReport::write_nonfatal` |
| [renderer](../rendering/renderer.md) | — | `DebugDraw::read_buffer` for the debug-draw render feature |
| editor-shell (studio) | — | Log tail, `OverlayPage`, `BudgetAlert` list for the output log and problems panel |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — | `CrashReport` files and metric snapshots. Upload is theirs |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` (via `euc_agent_surface`, `tools` only) | `diag.*` commands; `mem.*` and `math.*` adapters on memory's and math's behalf; `CrashReport::by_session` |
| [verification](../ai-tooling/verification.md) | — | `BudgetMonitor::assert_clean`, capture directories, perf baselines |

**Interface requests**

- **Diagnostics → platform (peer L0)**: writing the crash tail into `CrashHook` needs `euc_diagnostics` → `euc_platform`. Platform lists this edge and does not depend on diagnostics (it only stores opaque annotation bytes), so there is no cycle. Under README §7.1 both specs list it; `PEERS` records it once code uses it.
- **Diagnostics → reflection (peer L0)**: `CVar` and `Reflect` live in `euc_reflect`. Memory requires this crate to register `mem.*` mirrors, which means we call `CVar`. Reflection does not depend on diagnostics. Needs the edge listed in reflection's spec too (README §7.1).
- **`mem.*` and `math.*` agent adapters**: [memory](memory.md) asks us to host `mem.*`, and [math](math.md) asks us to host `math.*`. Accepted for both. We do that only against `euc_agent_surface` under `tools`, which is the layering exception [engine-mcp](../ai-tooling/engine-mcp.md) already requested. We do not depend on `euc_engine_mcp`.
- **Crash lookup**: [engine-mcp](../ai-tooling/engine-mcp.md) asks for `CrashReport` by session id. `CrashReport::by_session` and `diag.crash_get` are that API.
- **Unsafe allowlist**: this crate is `#![forbid(unsafe_code)]`. Tracy FFI stays inside the `tracing-tracy` dependency. If v3 replaces that client with in-house code, add `euc_diagnostics` to README §7.3 before any `unsafe` lands.

## Performance budgets

Measured on the console-baseline reference (README §2.1) unless noted. Benches live in
`euc_diagnostics/benches` and are CI gates. The README frame is 16.6 ms at 60 fps and 8.3 ms at
120 fps; diagnostics must stay under 1% of the competitive frame.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Disabled `profile_scope!` | ≤ 2 ns | 5 ns | `bench_scope_disabled` |
| Enabled scope, capture off (tracing level off) | ≤ 15 ns | 40 ns | `bench_scope_enabled_idle` |
| Counter increment | ≤ 8 ns | 20 ns | `bench_counter_inc` |
| Histogram record | ≤ 40 ns | 80 ns | `bench_histogram` |
| Aggregate job, 14 workers, 1,024 keys, 32 histograms | ≤ 0.08 ms | 0.15 ms | `bench_aggregate` |
| Debug-draw record, one line | ≤ 20 ns | 50 ns | `bench_draw_line` |
| Debug-draw merge, 64k commands | ≤ 0.10 ms | 0.20 ms | `bench_draw_merge` |
| Crash-tail refresh | ≤ 0.02 ms | 0.05 ms | included in `bench_aggregate` |
| `CrashHook` copy of the 32 KB tail | ≤ 0.05 ms | 0.1 ms | `bench_hook_copy` (not in a real signal) |
| Diagnostics memory, shipping | ≤ 4 MB | 8 MB | `MemTag::Diagnostics` peak |
| Diagnostics memory, dev with capture | ≤ 16 MB | 32 MB | same |
| Frame-time tax, capture off, shipping | ≤ 0.05 ms | 0.08 ms | trace of an empty frame |
| Frame-time tax, dev overlay on | ≤ 0.15 ms | 0.25 ms | trace of a gameplay frame |

Engine context: input-to-photon ≤ 25 ms competitive (README §2.3) is not a diagnostics budget.
We only record it (`euc.kernel.input_to_photon` histogram) from kernel `LatencyMarker`s. A
diagnostics regression that pushes the empty-frame tax over 0.08 ms blocks merge.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `tracing` | 0.1.x (verify at implementation time) | 0 | Spans and events, the `profile_scope!` backend | Subscriber dispatch can allocate if a layer is careless | Keep. Our subscriber writes the fixed ring only. No `fmt` layer on the hot path |
| `tracing-subscriber` | 0.3.x | 0 | Env-filter and the dev `fmt` layer, off unless a cvar asks | `fmt` is slow and allocates | Dev-only layer. Shipping builds do not link the `fmt` feature |
| `tracing-tracy` / `tracy-client` | latest 0.1x / Tracy 0.11.x line | 1 | CPU and GPU zones, frame marks, plots, while a capture is active | Helper thread inside the client; protocol is Tracy's; GPU zones need our calibration | Wrap so no Tracy type appears in the public API. v2 pins the client to one core and gates every call on `diag.capture`. v3 may replace the client if the helper thread shows up in profiles. Why: one timeline for CPU jobs and GPU passes is the point of the tool, and writing our own from day one delays P1 |
| Tracy profiler (the GUI) | 0.11.x, BSD-3-Clause | 0 | Human capture UI | Not shipped in the game | External tool. Chrome trace remains the agent-readable format |
| `hdrhistogram` | 7.x | 0 | Latency histograms with exact merge | ~2 KB per histogram, fine at our cap of 64 | Keep |
| `thiserror` | 1.x or 2.x | 0 | `DiagError` | — | Keep |

Licences: MIT or Apache-2.0, except Tracy itself (BSD-3-Clause), which is allowed. No GPL.
There is no suitable in-tree metrics crate we should adopt: `metrics` pulls a global recorder
and label maps, which is the cardinality trap this design refuses. The registry above is small
enough to write in P1.

## Everything needed to be fully operational

- **Kernel**: `ProfilerHooks` installed before the first job; one aggregate job in the frame schedule; worker ids stable for metric shards.
- **Platform**: `CrashHook` slot and the out-of-process writer that copies our tail next to the minidump. Device-change and input are irrelevant here.
- **Memory**: `BudgetReport` every frame; leak-diff pointers in tools builds; `MemTag::Diagnostics` budget row.
- **Reflection**: `CVar` registration and `Reflect` on `CrashReport`, `BudgetAlert`, `MetricSnapshot`.
- **RHI**: calls `GpuSpan::record` after timestamp readback; on device lost, calls `write_nonfatal` with the GPU crash JSON from the rhi doc.
- **Renderer**: a debug-draw feature that consumes `read_buffer()` in `Extract` and submits lines after the main scene (dev and `editor` only).
- **Editor**: output log (ring tail), problems list (`BudgetAlert`), overlay page host. Panels live in editor-shell (studio).
- **Build**: `BuildId` injected at compile time; debug-info paths for the symbolizer in `tools` builds only.
- **CI**: benches on a fixed runner class; golden `budgets.ron`; capture of one empty frame checked for tax.
- **Docs**: rustdoc on every public item; `AGENT.md` in the crate with the invariants below.

### Definition of done (v1, P1)

- [ ] Subscriber, log ring, `profile_scope!`, counters/gauges/histograms, `BudgetMonitor`, `CrashReport` tail and `euc_check!` / `euc_invariant!` work headless on Linux CI.
- [ ] `ProfilerHooks` shows named kernel jobs in a Tracy capture and in `trace.json`.
- [ ] `BudgetMonitor::assert_clean` fails a test that deliberately overruns a toy budget.
- [ ] Crash hook copies the tail with no allocation (test uses a fake signal context).
- [ ] Shipping frame-time tax ≤ 0.08 ms; dev overlay ≤ 0.25 ms.
- [ ] `#![forbid(unsafe_code)]` on both crates.
- [ ] No Tracy type, `tracing` subscriber type, or `hdrhistogram` type in the public API.
- [ ] The P1 game's build runs with the overlay page and writes a local crash report when a test hook fires.

v2 (P4) adds GPU spans from the native RHI, the full overlay pages, capture sessions as a CI artifact, and memory-tag budget rows. v3 (P7) adds the one-hour soak capture ring and automatic breach diffs for agents.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Ring overflow drops DEBUG before WARN; metric seal is exact across threads; budget streak resets below target; crash tail is ≤ 32 KB | 100% of those cases |
| Property | Random inc/set/record sequences on 4 threads match a locked reference model at each seal | 10k cases per CI run |
| Concurrency | `loom` on the MPSC log ring and the shard publish protocol | All interleavings of the small model |
| Signal-safety | Hook body compiled with a lint that forbids `alloc` and `std::sync` calls; memcpy test | Lint clean; copy matches the last published tail |
| Golden | `trace.json` of a 3-job synthetic frame (names, nesting, no durations) | Structure matches; durations are not golden |
| Golden | `budgets.ron` union | Matches the checked-in union; new budgets require a review of the row |
| Perf | Table above | Hard limits block merge; > 5% regression vs baseline blocks merge |
| Soak | 1 hour, capture off, gameplay frame | Diagnostics memory flat after warm-up (±1%); zero unexplained `BudgetAlert`s |
| Fuzz | `report.json` parser | 1 CPU-hour per night, zero crashes |
| Negative | `euc_check!` on bad content does not unwind; `euc_invariant!` does | Both asserted |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: public types from this doc as stubs, `forbid(unsafe_code)`, compile. Context: this doc's API sketch.
2. **Log ring and subscriber**: fixed records, level filter, tail export. Gate: overflow unit tests.
3. **Metrics and histograms**: shards, seal, HdrHistogram wrapper. Gate: property test vs the locked model.
4. **`profile_scope!` and `ProfilerHooks`**: wire to a synthetic job system first, then the real kernel. Gate: `trace.json` golden and `bench_scope_disabled`.
5. **`BudgetMonitor`**: registration, streaks, `assert_clean`. Gate: deliberate-breach test.
6. **Crash tail and `CrashReport`**: preformatted buffer, hook body, JSON writer, `by_session`. Gate: signal-safety lint and round-trip.
7. **Debug draw buffer**: POD commands, channel mask, double buffer. Gate: merge bench. Renderer consumption is a separate renderer task.
8. **Overlay pages and capture sessions**. Gate: capture directory contains the three files.
9. **Memory mirrors and `mem.*` adapter** (`tools`). Context: memory's cvar table. Gate: setting `mem.leak_sample_rate` calls the memory setter.
10. **GPU span ingestion** (P2, with rhi). Gate: a fake `record` shows up on the same frame as a CPU zone in `trace.json`.

### Context to give agents

This doc, the kernel `ProfilerHooks` signatures, the memory `BudgetReport` struct, and the crate
`AGENT.md`. For the crash task, also the platform `CrashHook` contract (no alloc, no locks).

### Invariants to put in every prompt

1. Disabled scopes and counter increments do not allocate and do not lock.
2. The crash hook body only copies the preformatted tail.
3. Metric names are static `euc.<module>.<name>`. No dynamic labels.
4. `euc_check!` does not panic. `euc_invariant!` panics only for broken engine invariants.
5. No Tracy, `tracing` subscriber, or `hdrhistogram` type in the public API.
6. `#![forbid(unsafe_code)]` stays on.
7. Debug-draw positions that are in the world use `WorldPos`.

### Known traps for agents

- Putting a `fmt` subscriber on by default and then "fixing" the tax bench by special-casing it.
- Adding labels (`player_id`, `entity`) onto metrics. That explodes the 4,096 cap and the snapshot.
- Allocating inside `ProfilerHooks` (the kernel calls them on the job hot path).
- Formatting strings in the crash hook.
- Storing debug draw as `Vec3` world positions, which drift after `OriginShift`.

### Human review required

The crash hook, any change to the public metric or budget semantics, the unsafe-policy
exception if it is ever requested, and any relaxation of the frame-time tax.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `diag.`. Reads need
`world.read`. Capture start and stop need `capture`; cvar writes need `world.write`. Both are audited.
`mem.*` and `math.*` are registered by this crate on memory's and math's behalf; their scopes and
command lists stay in the [memory](memory.md) and [math](math.md) docs.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `diag.metrics` | `{prefix?}` | `{frame, rows: [{name, kind, value, p99?}]}` | None |
| `diag.budgets` | — | `{rows: [{name, value, target, hard, unit, streak}]}` | None |
| `diag.alerts` | `{last_frames?}` | `{alerts: BudgetAlert[]}` | None |
| `diag.log_tail` | `{lines, min_level?}` | `{lines: [string]}` | None |
| `diag.overlay` | `{page}` | `PageView` JSON | None |
| `diag.capture_start` | `{label}` | `{capture_id}` | Starts a capture session |
| `diag.capture_stop` | `{capture_id}` | `{dir, files: [{name, path, bytes}], frames, removed}` | Stops and writes the capture; prunes past `diag.capture_keep` |
| `diag.captures` | — | `{running, captures: [{id, label, dir, frames, files}]}` | None |
| `diag.crash_get` | `{session_id?}` | `CrashReport` JSON or empty | None |
| `diag.set_cvar` | `{name, value}` | `{ok}` | Sets a `diag.*` cvar |

Invariants exposed as `diag.invariants`: the seven items in Implementing with AI.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1 | Subscriber, ring, metrics, budgets, CPU capture, crash tail, checks. Tracy behind our API | P2 needs GPU spans on the same timeline; the empty-frame tax is over budget |
| v1.x | P2–P3 | `GpuSpan::record` fed by rhi; standard net metrics (`euc.net.*`) registered by transport, not invented here | World-scale dev builds need overlay pages and capture artifacts in CI |
| v2 | P4 | Overlay pages, capture sessions as CI artifacts, per-tag memory budget rows, symbolicated leak diffs | One-hour flagship soak needs a rolling capture that does not fill the disk |
| v3 | P5–P7 | Rolling 10-minute capture ring, breach diffs an agent can apply without a human opening Tracy, shipping overlay limited to the frame page | — (10-year target) |

Roadmap alignment: [roadmap](../../archive/roadmap/README.md) §4 marks v1 at P1, GPU profiling at P2,
net metrics at P3, v2 at P4, v3 at P7. Net metrics are names and monitors registered by the
networking crates; this crate only supplies the registry.

## Risks and open questions

- **Tracy's helper thread.** The dependency starts a thread we do not own. Mitigation: it runs only while `diag.capture` is set; v2 pins it off the worker set. If that is not enough, v3 replaces the client.
- **Tracy's `dlclose`.** Tracy's client (tracy-client-sys 0.30/0.31) defines `dlclose` as a no-op on Linux, process-wide. Mitigation: the `tracy` feature is off by default and no engine crate turns it on. A profiling build that turns it on gives up plugin unmapping, and each reload leaks its image.
- **Peer edges (README §7.1).** Diagnostics → platform and diagnostics → reflection are required by the crash hook and by memory's cvar request. Flagged as interface requests until both specs list them.
- **Measuring the measurer.** A slow aggregate job shows up inside the frame it is timing. Mitigation: the tax benches use an empty frame and the aggregate job's own span is excluded from gameplay budgets.
- **Cardinality.** Agents will try to put entity ids in metric names. Mitigation: `Metrics::key` accepts only `&'static str` matching `euc.<module>.<name>`, and the cap is 4,096.
- **PII in logs.** Mitigation: a lint rejects `info!`/`warn!` field names in `{user, email, ip, account}`; telemetry is still responsible for the upload filter.
- **Debug draw at flagship scale.** 64k commands is a lot of lines if a system draws every collider. Mitigation: channel mask default off for `Physics` in shipping, and the overflow counter is itself a budget (`euc.diagnostics.draw_dropped`, hard limit 0 in tests, unbounded in free-fly dev).
- **Open question**: should the aggregate job run before or after GPU readback? Current lean: CPU metrics seal at frame end; GPU spans for frame N arrive at the start of frame N+2 and are stamped with the original frame id so the trace stays honest.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| DIAG-D1 | Fixed log records and a lossy ring | Crash tail and the hot path cannot allocate | `tracing-appender` files on the hot path |
| DIAG-D2 | Static metric names, no labels, 4,096 cap | Flagship telemetry stays aggregatable; agents cannot explode cardinality | Prometheus-style labels |
| DIAG-D3 | HdrHistogram for latency, gauges for levels | Percentiles are the budget language in the README | Welford-only (no p99), full sample buffers |
| DIAG-D4 | Budgets are registered data, not code in this crate | Each module owns its numbers; we only evaluate | A central table edited in this doc for every module |
| DIAG-D5 | `WorldPos` in debug draw | Origin shifts must not rebuild the buffer | Camera-relative `f32` stored at record time |
| DIAG-D6 | Crash hook copies a preformatted tail | Signal-safe and still useful | Formatting inside the handler |
| DIAG-D7 | Tracy behind our API, Chrome trace as the agent format | Humans already know Tracy; agents need a text format with a stable schema | Tracy binary as the only capture; in-house profiler in P1 |
| DIAG-D8 | `#![forbid(unsafe_code)]`; FFI stays in the Tracy dependency | Matches README §7.3, which does not list this crate | An allowlist entry on day one |
| DIAG-D9 | `euc_check!` continues, `euc_invariant!` panics | Content bugs must not take down a 150-participant server; broken invariants must | One macro that always panics |
| DIAG-D10 | This crate hosts memory's cvar mirrors and the `mem.*` and `math.*` adapters | Memory is the bottom of the graph and cannot depend on reflection or `euc_agent_surface` | Making memory depend on reflection (cycle) |

