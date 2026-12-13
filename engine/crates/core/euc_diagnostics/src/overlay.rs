//! Overlay pages (DIAG-06): the data an in-game overlay draws, read from metrics. Pages hold
//! rows of a label, a value, a unit and a 120-sample sparkline; a client draws them with its
//! UI. Nothing here draws.
//!
//! [`OverlayPages`] keeps each page's rows and sparkline rings. It reads the registry's rows
//! for a page again only when the registry grows, so sampling a frame allocates nothing.

use euc_reflect::settings::SettingValue;

use crate::{MetricDesc, MetricKind, MetricRegistry, Metrics};

/// The setting that picks the page shown at start (`off` hides the overlay).
pub const OVERLAY_KEY: &str = "diag.overlay";
/// The setting that names the key cycling through the pages.
pub const OVERLAY_TOGGLE_KEY: &str = "diag.overlay_key";
/// Samples in a row's sparkline.
pub const SPARK_LEN: usize = 120;
/// Most rows a page shows.
pub const MAX_PAGE_ROWS: usize = 16;

/// The client's frame gauges.
pub const FRAME_METRICS: [MetricDesc; 3] = [
    MetricDesc::gauge("euc.frame.time_us", "us", "Frame time, last frame"),
    MetricDesc::gauge(
        "euc.frame.fps",
        "fps",
        "Frames per second at the last frame's time",
    ),
    MetricDesc::gauge(
        "euc.frame.gpu_us",
        "us",
        "GPU frame time: the passes of the last frame whose timings came back, while timed",
    ),
];

/// Sets the frame gauges from the last frame's time in seconds.
pub fn publish_frame(metrics: &Metrics, dt_s: f64) {
    let us = (dt_s.max(0.0) * 1e6).round();
    metrics.set_gauge(FRAME_METRICS[0].name, us as i64);
    let fps = if dt_s > 0.0 {
        (1.0 / dt_s).round()
    } else {
        0.0
    };
    metrics.set_gauge(FRAME_METRICS[1].name, fps as i64);
}

/// Sets the GPU frame gauge from the sum of a frame's pass timings in milliseconds, or removes
/// it when passes are not timed, so a frame page never shows a stale or made-up GPU time.
pub fn publish_gpu_frame(metrics: &Metrics, gpu_ms: Option<f64>) {
    match gpu_ms {
        Some(ms) => metrics.set_gauge(FRAME_METRICS[2].name, (ms.max(0.0) * 1e3).round() as i64),
        None => metrics.remove_gauge(FRAME_METRICS[2].name),
    }
}

/// A page of the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayPageId {
    Frame,
    Memory,
    Jobs,
    Net,
    /// The IO service's residency, queue and misses (IO-13).
    Streaming,
}

impl OverlayPageId {
    pub const ALL: [OverlayPageId; 5] = [
        OverlayPageId::Frame,
        OverlayPageId::Memory,
        OverlayPageId::Jobs,
        OverlayPageId::Net,
        OverlayPageId::Streaming,
    ];

    /// The value `diag.overlay` names it by.
    pub fn name(self) -> &'static str {
        match self {
            OverlayPageId::Frame => "frame",
            OverlayPageId::Memory => "memory",
            OverlayPageId::Jobs => "jobs",
            OverlayPageId::Net => "net",
            OverlayPageId::Streaming => "streaming",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            OverlayPageId::Frame => "Frame",
            OverlayPageId::Memory => "Memory",
            OverlayPageId::Jobs => "Jobs",
            OverlayPageId::Net => "Net",
            OverlayPageId::Streaming => "Streaming",
        }
    }

    /// The metric prefixes the page shows, in order.
    pub fn prefixes(self) -> &'static [&'static str] {
        match self {
            OverlayPageId::Frame => &["euc.frame.", "euc.kernel.latency."],
            OverlayPageId::Memory => &["euc.mem."],
            OverlayPageId::Jobs => &["euc.kernel.jobs."],
            OverlayPageId::Net => &["euc.net.transport."],
            OverlayPageId::Streaming => &["euc.io."],
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    /// The page a `diag.overlay` value names: `None` for `off`. Pages not built yet
    /// (`budgets`, `tick`, `spans`) and unknown values show the frame page.
    pub fn from_setting(value: &str) -> Option<Self> {
        match value {
            "off" => None,
            "memory" => Some(OverlayPageId::Memory),
            "jobs" => Some(OverlayPageId::Jobs),
            "net" => Some(OverlayPageId::Net),
            "streaming" => Some(OverlayPageId::Streaming),
            _ => Some(OverlayPageId::Frame),
        }
    }

    /// The page after `page` when the overlay key is pressed: off, frame, memory, jobs, net,
    /// streaming, then off again.
    pub fn next(page: Option<Self>) -> Option<Self> {
        match page {
            None => Some(OverlayPageId::Frame),
            Some(OverlayPageId::Frame) => Some(OverlayPageId::Memory),
            Some(OverlayPageId::Memory) => Some(OverlayPageId::Jobs),
            Some(OverlayPageId::Jobs) => Some(OverlayPageId::Net),
            Some(OverlayPageId::Net) => Some(OverlayPageId::Streaming),
            Some(OverlayPageId::Streaming) => None,
        }
    }
}

/// The overlay's settings: the page shown at start and the key that cycles the pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlaySettings {
    /// `None` starts with the overlay hidden.
    pub page: Option<OverlayPageId>,
    /// The key's name as the platform's key codes spell it, such as `F3`.
    pub key: String,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            page: Some(OverlayPageId::Frame),
            key: "F3".into(),
        }
    }
}

impl OverlaySettings {
    /// Reads [`OVERLAY_KEY`] and [`OVERLAY_TOGGLE_KEY`] through `lookup`; missing or malformed
    /// values keep the default.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let mut out = Self::default();
        if let Some(page) = lookup(OVERLAY_KEY).as_ref().and_then(SettingValue::as_str) {
            out.page = OverlayPageId::from_setting(page);
        }
        if let Some(key) = lookup(OVERLAY_TOGGLE_KEY)
            .as_ref()
            .and_then(SettingValue::as_str)
            .filter(|k| !k.is_empty())
        {
            out.key = key.to_ascii_uppercase();
        }
        out
    }
}

/// One row of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayRow {
    /// The metric's name, or a note such as "No data".
    pub label: &'static str,
    pub value: f64,
    /// False for a gauge with no value right now (the GPU frame time while passes are not
    /// timed): the row keeps its place, and shows as not measured, with no sparkline.
    pub measured: bool,
    pub unit: &'static str,
    /// The last [`SPARK_LEN`] values, oldest first; zeros before the first sample.
    pub spark: [f32; SPARK_LEN],
}

/// A page as a client draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct PageView {
    pub title: &'static str,
    pub rows: Vec<OverlayRow>,
}

impl PageView {
    pub fn new() -> Self {
        Self {
            title: "",
            rows: Vec::with_capacity(MAX_PAGE_ROWS),
        }
    }
}

impl Default for PageView {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
struct Row {
    name: &'static str,
    unit: &'static str,
    kind: MetricKind,
    value: f64,
    measured: bool,
}

struct Page {
    rows: Vec<Row>,
    /// One ring of [`SPARK_LEN`] samples per row.
    spark: Vec<[f32; SPARK_LEN]>,
}

/// Every page's rows and sparkline history, sampled once a frame.
pub struct OverlayPages {
    pages: [Page; 5],
    /// The registry's size when the rows were read.
    registered: usize,
    /// The next ring slot.
    head: usize,
}

impl Default for OverlayPages {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayPages {
    /// Room for [`MAX_PAGE_ROWS`] rows a page, allocated once.
    pub fn new() -> Self {
        let page = || Page {
            rows: Vec::with_capacity(MAX_PAGE_ROWS),
            spark: Vec::with_capacity(MAX_PAGE_ROWS),
        };
        Self {
            pages: [page(), page(), page(), page(), page()],
            registered: usize::MAX,
            head: 0,
        }
    }

    /// Reads every page's metrics into its rows and sparklines. A registry that grew since
    /// the last sample is read again, which restarts the sparklines.
    pub fn sample(&mut self, registry: &MetricRegistry, metrics: &Metrics) {
        if registry.len() != self.registered {
            self.registered = registry.len();
            for id in OverlayPageId::ALL {
                let page = &mut self.pages[id.index()];
                page.rows.clear();
                page.spark.clear();
                for prefix in id.prefixes() {
                    for desc in registry.list(prefix) {
                        if page.rows.len() == MAX_PAGE_ROWS {
                            break;
                        }
                        page.rows.push(Row {
                            name: desc.name,
                            unit: desc.unit,
                            kind: desc.kind,
                            value: 0.0,
                            measured: false,
                        });
                        page.spark.push([0.0; SPARK_LEN]);
                    }
                }
            }
            self.head = 0;
        }
        let head = self.head;
        for page in &mut self.pages {
            for (row, spark) in page.rows.iter_mut().zip(&mut page.spark) {
                (row.value, row.measured) = read(registry, metrics, row);
                spark[head] = row.value as f32;
            }
        }
        self.head = (head + 1) % SPARK_LEN;
    }

    /// Fills `out` with page `id`, reusing its rows. A page with no metrics shows one row:
    /// "No session" on the net page, "No data" elsewhere.
    pub fn view_into(&self, id: OverlayPageId, out: &mut PageView) {
        out.title = id.title();
        out.rows.clear();
        let page = &self.pages[id.index()];
        let offline = id == OverlayPageId::Net
            && page
                .rows
                .iter()
                .find(|r| r.name == "euc.net.transport.connections")
                .is_none_or(|r| r.value <= 0.0);
        if page.rows.is_empty() || offline {
            out.rows.push(OverlayRow {
                label: if id == OverlayPageId::Net {
                    "No session"
                } else {
                    "No data"
                },
                value: 0.0,
                measured: true,
                unit: "",
                spark: [0.0; SPARK_LEN],
            });
            return;
        }
        for (row, ring) in page.rows.iter().zip(&page.spark) {
            let mut spark = [0.0; SPARK_LEN];
            // Oldest first: the ring's head is the oldest slot. A row not measured now has none.
            if row.measured {
                for (k, value) in spark.iter_mut().enumerate() {
                    *value = ring[(self.head + k) % SPARK_LEN];
                }
            }
            out.rows.push(OverlayRow {
                label: row.name,
                value: row.value,
                measured: row.measured,
                unit: row.unit,
                spark,
            });
        }
    }

    /// Page `id` as a new [`PageView`].
    pub fn view(&self, id: OverlayPageId) -> PageView {
        let mut out = PageView::new();
        self.view_into(id, &mut out);
        out
    }
}

/// A metric's current value, as [`MetricRegistry::snapshot`] reads it, and whether it has one: a
/// gauge with no value is not measured right now.
fn read(registry: &MetricRegistry, metrics: &Metrics, row: &Row) -> (f64, bool) {
    let recorded = || registry.key(row.name).map(|key| metrics.recorded(key));
    match row.kind {
        MetricKind::Counter => (
            metrics.get(row.name) as f64 + recorded().map_or(0.0, |r| r.sum),
            true,
        ),
        MetricKind::Gauge => (metrics.gauge(row.name) as f64, metrics.has_gauge(row.name)),
        MetricKind::Histogram => (recorded().map_or(0.0, |r| r.count as f64), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{publish_jobs, JOB_METRICS, LATENCY_METRICS};

    #[test]
    fn frame_page_model_from_metrics() {
        let registry = MetricRegistry::new();
        registry.register_all(&FRAME_METRICS).unwrap();
        registry.register_all(&LATENCY_METRICS).unwrap();
        registry.register_all(&JOB_METRICS).unwrap();
        let metrics = Metrics::new();
        let mut pages = OverlayPages::new();
        for frame in 0..130 {
            // Every tenth frame is slow.
            let dt = if frame % 10 == 9 {
                1.0 / 30.0
            } else {
                1.0 / 60.0
            };
            publish_frame(&metrics, dt);
            pages.sample(&registry, &metrics);
        }
        let page = pages.view(OverlayPageId::Frame);
        assert_eq!(page.title, "Frame");
        assert_eq!(page.rows.len(), FRAME_METRICS.len() + LATENCY_METRICS.len());
        let row = |label: &str| page.rows.iter().find(|r| r.label == label).unwrap();
        let time = row("euc.frame.time_us");
        assert_eq!(time.unit, "us");
        assert_eq!(time.value, 33_333.0, "the last frame was a slow one");
        assert_eq!(time.spark[SPARK_LEN - 1], 33_333.0, "newest last");
        assert_eq!(time.spark[SPARK_LEN - 2], 16_667.0);
        assert_eq!(time.spark.iter().filter(|v| **v > 20_000.0).count(), 12);
        assert_eq!(row("euc.frame.fps").value, 30.0);
        // The frame's own rows come before the kernel's latency rows.
        assert!(page.rows[..FRAME_METRICS.len()]
            .iter()
            .all(|r| r.label.starts_with("euc.frame.")));

        // The GPU frame time is a number only while passes are timed; otherwise its row keeps
        // its place and shows as not measured, with no sparkline.
        let gpu = |pages: &OverlayPages| {
            let page = pages.view(OverlayPageId::Frame);
            page.rows
                .into_iter()
                .find(|r| r.label == "euc.frame.gpu_us")
                .unwrap()
        };
        assert!(!gpu(&pages).measured);
        assert!(gpu(&pages).spark.iter().all(|v| *v == 0.0));
        assert!(row("euc.frame.time_us").measured);
        publish_gpu_frame(&metrics, Some(4.25));
        pages.sample(&registry, &metrics);
        assert!(gpu(&pages).measured);
        assert_eq!(gpu(&pages).value, 4_250.0);
        publish_gpu_frame(&metrics, None);
        pages.sample(&registry, &metrics);
        assert!(!gpu(&pages).measured);
        let snapshot = registry.snapshot(&metrics, "euc.frame.");
        let snap = |name: &str| snapshot.iter().find(|r| r.name == name).unwrap().measured;
        assert!(!snap("euc.frame.gpu_us"));
        assert!(snap("euc.frame.time_us"));

        // Jobs from the kernel's counts; a page with nothing registered says so.
        publish_jobs(
            &metrics,
            &euc_kernel::JobStats {
                submitted: 40,
                completed: 38,
                panicked: 1,
                boxed_spawns: 0,
                stolen: 0,
                injected: 0,
            },
        );
        pages.sample(&registry, &metrics);
        let jobs = pages.view(OverlayPageId::Jobs);
        let submitted = jobs
            .rows
            .iter()
            .find(|r| r.label == "euc.kernel.jobs.submitted")
            .unwrap();
        assert_eq!(submitted.value, 40.0);
        assert_eq!(pages.view(OverlayPageId::Memory).rows[0].label, "No data");
        assert_eq!(pages.view(OverlayPageId::Net).rows[0].label, "No session");

        // Viewing reuses the caller's rows.
        let mut out = PageView::new();
        pages.view_into(OverlayPageId::Frame, &mut out);
        let capacity = out.rows.capacity();
        pages.view_into(OverlayPageId::Frame, &mut out);
        assert_eq!(out.rows.capacity(), capacity);
    }

    #[test]
    fn pages_cycle() {
        let mut page = OverlayPageId::from_setting("off");
        assert_eq!(page, None);
        let mut seen = Vec::new();
        for _ in 0..6 {
            page = OverlayPageId::next(page);
            seen.push(page.map(OverlayPageId::name));
        }
        assert_eq!(
            seen,
            [
                Some("frame"),
                Some("memory"),
                Some("jobs"),
                Some("net"),
                Some("streaming"),
                None
            ]
        );
        for id in OverlayPageId::ALL {
            assert_eq!(OverlayPageId::from_setting(id.name()), Some(id));
        }
        // Pages still to come show the frame page.
        for later in ["budgets", "tick", "spans"] {
            assert_eq!(
                OverlayPageId::from_setting(later),
                Some(OverlayPageId::Frame)
            );
        }
    }

    #[test]
    fn overlay_settings_read_page_and_key() {
        use euc_reflect::settings::SettingValue;
        let lookup = |k: &str| match k {
            super::OVERLAY_KEY => Some(SettingValue::Text("off".into())),
            super::OVERLAY_TOGGLE_KEY => Some(SettingValue::Text("f7".into())),
            _ => None,
        };
        let read = super::OverlaySettings::from_lookup(&lookup);
        assert_eq!(read.page, None);
        assert_eq!(read.key, "F7");
        let defaults = super::OverlaySettings::from_lookup(&|_| None);
        assert_eq!(defaults.page, Some(OverlayPageId::Frame));
        assert_eq!(defaults.key, "F3");
    }
}
