//! The kernel's side of diagnostics: a profiler for its job system, GPU spans on the same
//! timeline, and its latency markers as metrics.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use web_time::Instant;

use euc_kernel::{
    App, EnginePlugin, FramePhase, JobStats, LatencyMarkers, ProfilerHooks, TaskPriority,
    TickReport, LATENCY_SPANS,
};

use crate::{MetricDesc, Metrics};

struct TraceEvent {
    name: &'static str,
    /// `B` begin, `E` end, `i` an instant (a frame mark), `X` a whole GPU span.
    phase: &'static str,
    ts_us: u128,
    /// How long an `X` span lasted.
    dur_us: u128,
    tid: u32,
    /// The frame number of a frame mark or GPU span.
    frame: Option<u64>,
}

const TRACE_HEAD: &str = "{\"traceEvents\":[";
const TRACE_TAIL: &str = "]}";

/// A `trace.json` with no events.
pub(crate) fn empty_trace_json() -> String {
    format!("{TRACE_HEAD}{TRACE_TAIL}")
}

/// One event in `trace.json`'s form.
fn event_json(event: &TraceEvent) -> String {
    let scope = if event.phase == "i" {
        ",\"s\":\"g\""
    } else {
        ""
    };
    let dur = if event.phase == "X" {
        format!(",\"dur\":{}", event.dur_us)
    } else {
        String::new()
    };
    let args = event
        .frame
        .map(|frame| format!(",\"args\":{{\"frame\":{frame}}}"))
        .unwrap_or_default();
    format!(
        "{{\"name\":\"{}\",\"ph\":\"{}\",\"ts\":{}{dur},\"pid\":1,\"tid\":{}{scope}{args}}}",
        event.name, event.phase, event.ts_us, event.tid
    )
}

/// The `trace.json` thread that GPU spans are drawn on. CPU threads count up from 1.
pub const GPU_TRACE_TID: u32 = 0x4750_5500;

/// One timed GPU pass, on the profiler's clock ([`TracyProfiler::clock`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSpan {
    pub name: &'static str,
    pub begin_ns: u64,
    pub end_ns: u64,
    pub frame: u64,
}

/// The monotonic clock a [`TracyProfiler`] stamps events with: nanoseconds since it started.
/// Hand it to the RHI so GPU spans land on the same timeline as CPU zones.
#[derive(Clone, Copy, Debug)]
pub struct ProfilerClock {
    start: Instant,
}

impl ProfilerClock {
    pub fn now_ns(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

thread_local! {
    /// Open Tracy spans on this thread, innermost last. A job begins and ends on one thread.
    static SPANS: RefCell<Vec<tracy_client::Span>> = const { RefCell::new(Vec::new()) };
    static TID: Cell<u32> = const { Cell::new(0) };
}

/// A small number for this thread, the same for its life, for `trace.json`'s `tid`.
fn tid() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    TID.with(|tid| {
        if tid.get() == 0 {
            tid.set(NEXT.fetch_add(1, Ordering::Relaxed));
        }
        tid.get()
    })
}

/// The kernel's [`ProfilerHooks`] for Tracy and `trace.json`. Install it with
/// `JobSystem::set_profiler(Arc::new(TracyProfiler::new()))`: every job and wait becomes a Tracy
/// span and a begin and end event, worker parks become `euc.kernel.parked` spans, and each frame
/// mark is a Tracy frame and an instant event. [`TracyProfiler::record_gpu_spans`] adds GPU
/// passes as Tracy GPU zones and `trace.json` spans on a GPU thread. Tracy types stay inside
/// this crate. Tracy itself is on only with this crate's `tracy` feature. With it, Tracy's
/// client and its helper thread start here, on the first `new`, and on Linux the process's
/// `dlclose` does nothing. Without it every Tracy call is a no-op, and the events and
/// `trace.json` are the same.
pub struct TracyProfiler {
    client: tracy_client::Client,
    start: Instant,
    events: Mutex<Vec<TraceEvent>>,
    tracy_names: Mutex<Vec<&'static str>>,
    /// Made on the first GPU span, with the profiler's clock as its GPU clock.
    gpu: Mutex<Option<tracy_client::GpuContext>>,
}

impl TracyProfiler {
    pub fn new() -> Self {
        Self {
            client: tracy_client::Client::start(),
            start: Instant::now(),
            events: Mutex::new(Vec::new()),
            tracy_names: Mutex::new(Vec::new()),
            gpu: Mutex::new(None),
        }
    }

    /// The clock every event is stamped with.
    pub fn clock(&self) -> ProfilerClock {
        ProfilerClock { start: self.start }
    }

    fn push(&self, name: &'static str, phase: &'static str) {
        self.push_frame(name, phase, None);
    }

    fn push_frame(&self, name: &'static str, phase: &'static str, frame: Option<u64>) {
        let event = TraceEvent {
            name,
            phase,
            ts_us: self.start.elapsed().as_micros(),
            dur_us: 0,
            tid: tid(),
            frame,
        };
        self.events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(event);
    }

    fn open(&self, name: &'static str, function: &'static str) {
        let span = self
            .client
            .clone()
            .span_alloc(Some(name), function, "euc_diagnostics", 0, 0);
        SPANS.with(|spans| spans.borrow_mut().push(span));
        self.tracy_names
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(name);
        self.push(name, "B");
    }

    fn close(&self, name: &'static str) {
        self.push(name, "E");
        SPANS.with(|spans| drop(spans.borrow_mut().pop()));
    }

    /// Runs `work` as one job named `name`, for code outside the job system.
    pub fn job(&self, name: &'static str, work: impl FnOnce()) {
        self.job_begin(name, TaskPriority::Normal);
        work();
        self.job_end(name);
    }

    /// Adds timed GPU passes, stamped on [`TracyProfiler::clock`], as Tracy GPU zones and as
    /// `trace.json` spans on the [`GPU_TRACE_TID`] thread. A span that ends before it begins is
    /// dropped.
    pub fn record_gpu_spans(&self, spans: &[GpuSpan]) {
        if spans.is_empty() {
            return;
        }
        let mut events = self.events.lock().unwrap_or_else(|p| p.into_inner());
        let mut gpu = self.gpu.lock().unwrap_or_else(|p| p.into_inner());
        if gpu.is_none() {
            let now = i64::try_from(self.clock().now_ns()).unwrap_or(i64::MAX);
            *gpu = self
                .client
                .clone()
                .new_gpu_context(
                    Some("euc.gpu"),
                    tracy_client::GpuContextType::Invalid,
                    now,
                    1.0,
                )
                .ok();
        }
        for span in spans.iter().filter(|span| span.end_ns >= span.begin_ns) {
            if let Some(context) = gpu.as_ref()
                && let Ok(mut zone) =
                    context.span_alloc(span.name, "gpu_pass", "euc_diagnostics", 0)
            {
                zone.end_zone();
                zone.upload_timestamp_start(i64::try_from(span.begin_ns).unwrap_or(i64::MAX));
                zone.upload_timestamp_end(i64::try_from(span.end_ns).unwrap_or(i64::MAX));
            }
            events.push(TraceEvent {
                name: span.name,
                phase: "X",
                ts_us: u128::from(span.begin_ns / 1_000),
                dur_us: u128::from((span.end_ns - span.begin_ns) / 1_000),
                tid: GPU_TRACE_TID,
                frame: Some(span.frame),
            });
        }
    }

    /// Every event so far as Chrome's `trace.json`, with monotonic timestamps in microseconds.
    pub fn trace_json(&self) -> String {
        let events = self.events.lock().unwrap_or_else(|p| p.into_inner());
        let mut body = String::from(TRACE_HEAD);
        for (index, event) in events.iter().enumerate() {
            if index > 0 {
                body.push(',');
            }
            body.push_str(&event_json(event));
        }
        body.push_str(TRACE_TAIL);
        body
    }

    /// The number of events recorded so far: a capture's start (DIAG-07). The events after it
    /// are the capture's trace.
    pub fn trace_mark(&self) -> usize {
        self.events.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// The events after `mark` as `trace.json` in at most `max_bytes` (never less than the empty
    /// trace): the newest that fit, in order. Returns the text, the events written and the
    /// events after `mark` that were left out.
    pub(crate) fn trace_json_since(&self, mark: usize, max_bytes: u64) -> (String, u64, u64) {
        let events = self.events.lock().unwrap_or_else(|p| p.into_inner());
        let window = events.get(mark..).unwrap_or(&[]);
        let frame = (TRACE_HEAD.len() + TRACE_TAIL.len()) as u64;
        let mut budget = max_bytes.saturating_sub(frame);
        let mut kept: Vec<String> = Vec::new();
        for event in window.iter().rev() {
            let text = event_json(event);
            let cost = text.len() as u64 + u64::from(!kept.is_empty());
            if cost > budget {
                break;
            }
            budget -= cost;
            kept.push(text);
        }
        let written = kept.len() as u64;
        let dropped = window.len() as u64 - written;
        kept.reverse();
        let mut body = String::from(TRACE_HEAD);
        body.push_str(&kept.join(","));
        body.push_str(TRACE_TAIL);
        (body, written, dropped)
    }

    /// Names passed to the Tracy client, one per line.
    pub fn tracy_capture(&self) -> String {
        self.tracy_names
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .join("\n")
    }

    pub fn client_running(&self) -> bool {
        tracy_client::Client::is_running()
    }
}

impl Default for TracyProfiler {
    fn default() -> Self {
        Self::new()
    }
}

impl ProfilerHooks for TracyProfiler {
    fn job_begin(&self, name: &'static str, _priority: TaskPriority) {
        self.open(name, "kernel_job");
    }

    fn job_end(&self, name: &'static str) {
        self.close(name);
    }

    fn wait_begin(&self) {
        self.open("euc.kernel.wait", "kernel_wait");
    }

    fn wait_end(&self) {
        self.close("euc.kernel.wait");
    }

    fn park(&self) {
        self.open("euc.kernel.parked", "kernel_park");
    }

    fn unpark(&self) {
        self.close("euc.kernel.parked");
    }

    fn zone_begin(&self, name: &'static str) {
        self.open(name, "zone");
    }

    fn zone_end(&self, name: &'static str) {
        self.close(name);
    }

    fn frame_mark(&self, frame: u64) {
        self.client.frame_mark();
        self.push_frame("euc.kernel.frame", "i", Some(frame));
    }
}

/// The `euc.kernel.latency.*` gauges, one per [`LATENCY_SPANS`] entry, in microseconds.
pub const LATENCY_METRICS: [MetricDesc; 7] = [
    MetricDesc::gauge(
        LATENCY_SPANS[0].0,
        "us",
        "Input sample to sim start, last frame",
    ),
    MetricDesc::gauge(LATENCY_SPANS[1].0, "us", "Sim start to sim end, last frame"),
    MetricDesc::gauge(
        LATENCY_SPANS[2].0,
        "us",
        "Sim end to render submit, last frame",
    ),
    MetricDesc::gauge(
        LATENCY_SPANS[3].0,
        "us",
        "Render submit to present, last frame",
    ),
    MetricDesc::gauge(
        LATENCY_SPANS[4].0,
        "us",
        "Input sample to present, last frame",
    ),
    MetricDesc::gauge(
        LATENCY_SPANS[5].0,
        "us",
        "Input sample to the late latch of look input, last frame",
    ),
    MetricDesc::gauge(
        LATENCY_SPANS[6].0,
        "us",
        "Render submit to the GPU finishing the frame, last frame",
    ),
];

/// The `euc.kernel.jobs.*` gauges: the job system's counts since it started.
pub const JOB_METRICS: [MetricDesc; 3] = [
    MetricDesc::gauge("euc.kernel.jobs.submitted", "count", "Jobs submitted"),
    MetricDesc::gauge("euc.kernel.jobs.completed", "count", "Jobs completed"),
    MetricDesc::gauge("euc.kernel.jobs.panicked", "count", "Jobs that panicked"),
];

/// Sets the job gauges from the kernel's [`JobStats`].
pub fn publish_jobs(metrics: &Metrics, stats: &JobStats) {
    let gauge = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    metrics.set_gauge(JOB_METRICS[0].name, gauge(stats.submitted));
    metrics.set_gauge(JOB_METRICS[1].name, gauge(stats.completed));
    metrics.set_gauge(JOB_METRICS[2].name, gauge(stats.panicked));
}

/// Sets each latency gauge from `markers`. A span the frame missed keeps its last value.
pub fn publish_latency(metrics: &Metrics, markers: &LatencyMarkers) {
    for (name, us) in markers.metrics() {
        if let Some(us) = us {
            metrics.set_gauge(name, i64::try_from(us).unwrap_or(i64::MAX));
        }
    }
}

/// The name of the frame-end step that merges every thread's metric shards (DIAG-09).
pub const AGGREGATE: &str = "euc.diagnostics.aggregate";
/// The [`MetricsAggregatePlugin`]'s name in the kernel.
pub const DIAGNOSTICS_PLUGIN: &str = "euc.diagnostics";

/// Merges `metrics`' per-thread shards at the end of every frame (DIAG-09): a
/// [`AGGREGATE`] callback, last in the kernel's last phase (`Present`), calls
/// [`Metrics::merge`], so [`Metrics::recorded`] reads what every thread recorded up to that
/// frame. An app that runs the kernel's frame loop adds it; the game client merges at the
/// start of each of its frames itself.
pub struct MetricsAggregatePlugin {
    metrics: Arc<Metrics>,
}

impl MetricsAggregatePlugin {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self { metrics }
    }
}

impl EnginePlugin for MetricsAggregatePlugin {
    fn name(&self) -> &'static str {
        DIAGNOSTICS_PLUGIN
    }

    fn build(&self, app: &mut App) {
        let metrics = Arc::clone(&self.metrics);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Present,
            i32::MAX,
            AGGREGATE,
            move |_| metrics.merge(),
        );
    }
}

/// The `euc.kernel.server.*` metrics of the server tick loop (KERN-24), set from each
/// [`TickReport`] by [`publish_server_tick`]: the counters add up over the run, the gauges hold
/// the last tick.
pub const SERVER_METRICS: [MetricDesc; 8] = [
    MetricDesc::counter("euc.kernel.server.ticks", "count", "Server ticks run"),
    MetricDesc::counter(
        "euc.kernel.server.dropped_ticks",
        "count",
        "Tick deadlines dropped to keep catch-up within kernel.max_catchup_ticks",
    ),
    MetricDesc::counter(
        "euc.kernel.server.overruns",
        "count",
        "Ticks whose wall time ran past one period",
    ),
    MetricDesc::counter(
        "euc.kernel.server.over_budget",
        "count",
        "Ticks busy longer than kernel.server_tick_budget_ms",
    ),
    MetricDesc::gauge("euc.kernel.server.tick", "count", "The last server tick"),
    MetricDesc::gauge(
        "euc.kernel.server.busy_us",
        "us",
        "The last tick's busy time: thread CPU time where the platform has a thread clock",
    ),
    MetricDesc::gauge(
        "euc.kernel.server.wall_us",
        "us",
        "The last tick's wall time, network receive to agent sync",
    ),
    MetricDesc::gauge(
        "euc.kernel.server.late_us",
        "us",
        "How late the last tick started after its deadline",
    ),
];

/// Publishes one server tick to the [`SERVER_METRICS`]. A server passes it to
/// `App::run_server`'s `on_tick`.
pub fn publish_server_tick(metrics: &Metrics, report: &TickReport) {
    let gauge = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    metrics.inc(SERVER_METRICS[0].name, 1);
    metrics.inc(SERVER_METRICS[1].name, report.dropped);
    metrics.inc(SERVER_METRICS[2].name, u64::from(report.overran));
    metrics.inc(SERVER_METRICS[3].name, u64::from(report.over_budget));
    metrics.set_gauge(SERVER_METRICS[4].name, gauge(report.tick.0));
    metrics.set_gauge(SERVER_METRICS[5].name, gauge(report.busy_ns / 1_000));
    metrics.set_gauge(SERVER_METRICS[6].name, gauge(report.wall_ns / 1_000));
    metrics.set_gauge(SERVER_METRICS[7].name, gauge(report.late_ns / 1_000));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MetricRegistry;
    use euc_kernel::{JobDesc, JobSystem, LatencyLog, LatencyPoint};
    use euc_memory::MemTag;
    use std::sync::Arc;

    #[test]
    fn trace_json_lists_jobs_from_kernel() {
        let profiler = Arc::new(TracyProfiler::new());
        let jobs = JobSystem::new(2);
        jobs.set_profiler(profiler.clone());
        let names = ["euc.test.one", "euc.test.two", "euc.test.three"];
        let handles: Vec<_> = names
            .iter()
            .map(|&name| {
                let desc = JobDesc {
                    name,
                    priority: TaskPriority::Normal,
                    tag: MemTag::Kernel,
                };
                jobs.spawn(desc, || {})
            })
            .collect();
        handles.iter().for_each(|handle| handle.wait());
        jobs.frame_mark(1);
        drop(jobs);
        let json = profiler.trace_json();
        for name in names {
            let count = |ph: &str| {
                json.matches(&format!("\"name\":\"{name}\",\"ph\":\"{ph}\""))
                    .count()
            };
            assert_eq!((count("B"), count("E")), (1, 1), "{name}: {json}");
        }
        assert!(json.contains("\"name\":\"euc.kernel.frame\",\"ph\":\"i\""));
        assert!(profiler.tracy_capture().contains("euc.test.two"));
    }

    #[test]
    fn gpu_span_lands_on_same_frame_as_cpu_zone() {
        let profiler = TracyProfiler::new();
        let clock = profiler.clock();
        profiler.frame_mark(0);
        let mut gpu = (0, 0);
        // No sleeps (rule 11): the profiler clock is monotonic, so reads inside the zone fall
        // between its begin and end however little time passes.
        profiler.job("euc.test.render", || {
            let begin = clock.now_ns();
            gpu = (begin, clock.now_ns());
        });
        profiler.frame_mark(1);
        // Fake spans, as the RHI hands them over once a frame's timestamps resolve.
        profiler.record_gpu_spans(&[
            GpuSpan {
                name: "euc.gpu.opaque",
                begin_ns: gpu.0,
                end_ns: gpu.1,
                frame: 1,
            },
            GpuSpan {
                name: "euc.gpu.backwards",
                begin_ns: 10,
                end_ns: 5,
                frame: 1,
            },
        ]);
        let trace: serde_json::Value = serde_json::from_str(&profiler.trace_json()).unwrap();
        let events = trace["traceEvents"].as_array().unwrap();
        let find = |name: &str, ph: &str| {
            events
                .iter()
                .find(|e| e["name"] == name && e["ph"] == ph)
                .unwrap_or_else(|| panic!("{name} {ph} in {trace}"))
        };
        let ts = |e: &serde_json::Value| e["ts"].as_u64().unwrap();
        let marks: Vec<_> = events
            .iter()
            .filter(|e| e["name"] == "euc.kernel.frame")
            .collect();
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[1]["args"]["frame"], 1);
        let span = find("euc.gpu.opaque", "X");
        assert_eq!(span["tid"], GPU_TRACE_TID);
        assert_eq!(span["args"]["frame"], 1);
        // Exactly the span's own times, in microseconds on the profiler's epoch.
        assert_eq!(ts(span), gpu.0 / 1_000, "{span}");
        assert_eq!(
            span["dur"].as_u64().unwrap(),
            (gpu.1 - gpu.0) / 1_000,
            "{span}"
        );
        let (begin, end) = (ts(span), ts(span) + span["dur"].as_u64().unwrap());
        // Inside the CPU zone that recorded it, and inside frame 1.
        assert!(ts(find("euc.test.render", "B")) <= begin, "{trace}");
        assert!(end <= ts(find("euc.test.render", "E")), "{trace}");
        assert!(ts(marks[0]) <= begin && end <= ts(marks[1]), "{trace}");
        assert!(!events.iter().any(|e| e["name"] == "euc.gpu.backwards"));
        assert!(profiler.tracy_capture().contains("euc.test.render"));
    }

    #[test]
    fn latency_markers_publish_as_registered_gauges() {
        let registry = MetricRegistry::new();
        registry.register_all(&LATENCY_METRICS).unwrap();
        let mut log = LatencyLog::new();
        for (i, point) in LatencyPoint::ALL.into_iter().enumerate() {
            log.mark(point, 1_000_000 * i as u64);
        }
        let metrics = Metrics::new();
        publish_latency(&metrics, log.last());
        let rows = registry.snapshot(&metrics, "euc.kernel.latency.");
        let value = |name: &str| rows.iter().find(|row| row.name == name).unwrap().value;
        assert_eq!(rows.len(), 7);
        assert_eq!(value("euc.kernel.latency.sim_us"), 1_000.0);
        assert_eq!(value("euc.kernel.latency.input_to_present_us"), 5_000.0);
        assert_eq!(value("euc.kernel.latency.input_to_latch_us"), 3_000.0);
    }

    /// KERN-24: a headless server app run for N ticks on a `ManualLoopClock` with a thread
    /// clock publishes every `euc.kernel.server.*` metric from its tick reports.
    #[test]
    fn server_ticks_publish_as_registered_metrics() {
        use euc_kernel::{App, AppDesc, AppMode, FramePhase, ManualLoopClock, Tick};
        let registry = MetricRegistry::new();
        registry.register_all(&SERVER_METRICS).unwrap();
        let mut app = App::new(AppDesc {
            mode: AppMode::Headless,
            tick_rate: 100,
            ..AppDesc::default()
        })
        .unwrap();
        let mut clock = ManualLoopClock::new(0).with_thread_clock();
        let (wall, cpu) = (clock.handle(), clock.thread_handle().unwrap());
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "test.work", move |ctx| {
                cpu.advance(400_000);
                wall.advance(if ctx.tick == Tick(3) {
                    25_000_000
                } else {
                    500_000
                });
            });
        let metrics = Metrics::new();
        let summary = app
            .run_server(
                &mut clock,
                || metrics.get("euc.kernel.server.ticks") >= 6,
                |report| publish_server_tick(&metrics, report),
            )
            .unwrap();
        assert_eq!(summary.ticks, 6);
        let rows = registry.snapshot(&metrics, "euc.kernel.server.");
        let value = |name: &str| rows.iter().find(|row| row.name == name).unwrap().value;
        assert_eq!(rows.len(), SERVER_METRICS.len());
        assert_eq!(value("euc.kernel.server.ticks"), 6.0);
        assert_eq!(value("euc.kernel.server.tick"), 6.0);
        assert_eq!(value("euc.kernel.server.busy_us"), 400.0);
        assert_eq!(value("euc.kernel.server.wall_us"), 500.0);
        // Tick 3's 25 ms ran past the 10 ms period; tick 4 started late and caught up.
        assert_eq!(value("euc.kernel.server.overruns"), 1.0);
        assert_eq!(value("euc.kernel.server.over_budget"), 0.0);
        assert_eq!(
            value("euc.kernel.server.dropped_ticks"),
            summary.dropped as f64
        );
    }

    /// DIAG-09: an app with the aggregate plugin merges what every thread recorded at the end
    /// of each frame, without the caller merging.
    #[test]
    fn the_aggregate_plugin_merges_at_frame_end() {
        use euc_kernel::AppDesc;
        let registry = MetricRegistry::new();
        registry
            .register(MetricDesc::histogram("euc.test.samples", "us", "Samples"))
            .unwrap();
        let key = registry.key("euc.test.samples").unwrap();
        let metrics = Arc::new(Metrics::new());
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&MetricsAggregatePlugin::new(Arc::clone(&metrics)))
            .unwrap();
        let recorder = Arc::clone(&metrics);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::Tick, 0, "test.record", move |_| {
                recorder.record(key, 2.0);
                let other = Arc::clone(&recorder);
                std::thread::spawn(move || other.record(key, 3.0))
                    .join()
                    .unwrap();
            });
        app.step_ticks(1);
        app.step_frames(1, 1.0 / 120.0);
        let recorded = metrics.recorded(key);
        assert_eq!(recorded.count, 4, "two ticks, two threads each");
        assert_eq!(recorded.sum, 10.0);
        assert!(app.last_step_log().contains(&AGGREGATE));
    }
}
