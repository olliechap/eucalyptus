//! The kernel's side of diagnostics: a profiler for its job system, and its latency markers
//! as metrics.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use euc_kernel::{LatencyMarkers, ProfilerHooks, TaskPriority, LATENCY_SPANS};

use crate::{MetricDesc, Metrics};

struct TraceEvent {
    name: &'static str,
    /// `B` begin, `E` end, `i` an instant (a frame mark).
    phase: &'static str,
    ts_us: u128,
    tid: u32,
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
/// mark is a Tracy frame and an instant event. Tracy types stay inside this crate.
pub struct TracyProfiler {
    client: tracy_client::Client,
    start: Instant,
    events: Mutex<Vec<TraceEvent>>,
    tracy_names: Mutex<Vec<&'static str>>,
}

impl TracyProfiler {
    pub fn new() -> Self {
        Self {
            client: tracy_client::Client::start(),
            start: Instant::now(),
            events: Mutex::new(Vec::new()),
            tracy_names: Mutex::new(Vec::new()),
        }
    }

    fn push(&self, name: &'static str, phase: &'static str) {
        let event = TraceEvent {
            name,
            phase,
            ts_us: self.start.elapsed().as_micros(),
            tid: tid(),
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

    /// Every event so far as Chrome's `trace.json`, with monotonic timestamps in microseconds.
    pub fn trace_json(&self) -> String {
        let events = self.events.lock().unwrap_or_else(|p| p.into_inner());
        let mut body = String::from("{\"traceEvents\":[");
        for (index, event) in events.iter().enumerate() {
            if index > 0 {
                body.push(',');
            }
            let scope = if event.phase == "i" {
                ",\"s\":\"g\""
            } else {
                ""
            };
            body.push_str(&format!(
                "{{\"name\":\"{}\",\"ph\":\"{}\",\"ts\":{},\"pid\":1,\"tid\":{}{scope}}}",
                event.name, event.phase, event.ts_us, event.tid
            ));
        }
        body.push_str("]}");
        body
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

    fn frame_mark(&self, _frame: u64) {
        self.client.frame_mark();
        self.push("euc.kernel.frame", "i");
    }
}

/// The `euc.kernel.latency.*` gauges, one per [`LATENCY_SPANS`] entry, in microseconds.
pub const LATENCY_METRICS: [MetricDesc; 5] = [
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
];

/// Sets each latency gauge from `markers`. A span the frame missed keeps its last value.
pub fn publish_latency(metrics: &Metrics, markers: &LatencyMarkers) {
    for (name, us) in markers.metrics() {
        if let Some(us) = us {
            metrics.set_gauge(name, i64::try_from(us).unwrap_or(i64::MAX));
        }
    }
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
        assert_eq!(rows.len(), 5);
        assert_eq!(value("euc.kernel.latency.sim_us"), 1_000.0);
        assert_eq!(value("euc.kernel.latency.input_to_present_us"), 4_000.0);
    }
}
