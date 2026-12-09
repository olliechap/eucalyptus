//! The diagnostics overlay (DIAG-06): `euc_diagnostics`' page models drawn with `euc_ui` over
//! the game, on a HUD screen of the game's own tree. The overlay key cycles the pages and off.
//!
//! The client publishes the frame, latency and memory gauges into its own [`Metrics`]; a game
//! publishes its job pool's and its session's into the same ones ([`crate::Client::metrics`]).
//! While the streaming page shows, the client publishes its content's IO service as the
//! `euc.io.*` gauges ([`IO_METRICS`], IO-13).

use std::fmt::Write;
use std::sync::{Arc, Mutex};

use euc_diagnostics::{
    publish_frame, publish_gpu_frame, publish_latency, publish_memory_system, MetricDesc,
    MetricRegistry, Metrics, OverlayPageId, OverlayPages, OverlayRow, OverlaySettings, PageView,
    FRAME_METRICS, JOB_METRICS, LATENCY_METRICS, MEM_METRICS, SPARK_LEN,
};
use euc_io::{Io, StreamCategory};
use euc_kernel::LatencyMarkers;
use euc_platform::{KeyCode, RawInputEvent, RawInputKind};
use euc_ui::{
    Color, DrawCmd, MeasureCx, PaintCx, PropValue, Rect, ScreenId, ScreenLayer, Size, TextAlign,
    UiNodeId, UiTree, Widget,
};

/// The overlay panel's `#id` in the game's tree.
pub const OVERLAY_NODE_ID: &str = "diag-overlay";
/// Seconds between memory reports while the memory page shows; a report walks every tag.
const MEMORY_PERIOD_S: f32 = 0.5;
/// Column widths in ems: the metric's name, its value, its sparkline.
const LABEL_EM: f32 = 17.0;
const VALUE_EM: f32 = 7.0;
const SPARK_EM: f32 = 8.0;
const GAP_EM: f32 = 0.5;
/// The panel's look, inline so the game's sheet does not have to know it.
const PANEL_STYLE: [(&str, &str); 8] = [
    ("position", "absolute"),
    ("left", "8"),
    ("top", "8"),
    ("padding", "8"),
    ("corner-radius", "4"),
    ("background", "#000000c0"),
    ("color", "#ffffff"),
    ("font-size", "14"),
];
/// The streaming page's gauges: what each category holds, how many categories are over budget,
/// the queue, the prefetch share and the deadline misses, from the IO service's stats and
/// residency, as `IoOverlay` reads them, and the bytes a browser build is fetching (IO-17).
pub const IO_METRICS: [MetricDesc; 14] = [
    MetricDesc::gauge("euc.io.textures_bytes", "bytes", "Textures resident"),
    MetricDesc::gauge("euc.io.geometry_bytes", "bytes", "Geometry resident"),
    MetricDesc::gauge("euc.io.audio_bytes", "bytes", "Audio resident"),
    MetricDesc::gauge("euc.io.animation_bytes", "bytes", "Animation resident"),
    MetricDesc::gauge("euc.io.collision_bytes", "bytes", "Collision resident"),
    MetricDesc::gauge("euc.io.world_bytes", "bytes", "World cells resident"),
    MetricDesc::gauge("euc.io.misc_bytes", "bytes", "Other assets resident"),
    MetricDesc::gauge(
        "euc.io.over_budget",
        "categories",
        "Categories over their budget",
    ),
    MetricDesc::gauge("euc.io.queued", "requests", "Requests queued"),
    MetricDesc::gauge("euc.io.in_flight", "requests", "Reads in flight"),
    MetricDesc::gauge(
        "euc.io.prefetch_share",
        "%",
        "Prefetch share of the bytes read",
    ),
    MetricDesc::gauge(
        "euc.io.deadline_misses",
        "requests",
        "Deadline misses, every priority",
    ),
    MetricDesc::gauge(
        "euc.io.fetch_in_flight",
        "bytes",
        "Bytes being fetched over HTTP",
    ),
    MetricDesc::gauge(
        "euc.io.parked",
        "requests",
        "Reads waiting for fetched bytes",
    ),
];

/// Sets the [`IO_METRICS`] gauges from `io`.
pub(crate) fn publish_io(metrics: &Metrics, io: &Io) {
    let usage = io.residency().usage();
    let mut over = 0;
    for (category, desc) in StreamCategory::ALL.iter().zip(&IO_METRICS) {
        let used = usage
            .iter()
            .find(|u| u.category == *category)
            .map_or(0, |u| {
                if u.used > u.budget {
                    over += 1;
                }
                u.used
            });
        metrics.set_gauge(desc.name, i64::try_from(used).unwrap_or(i64::MAX));
    }
    let stats = io.stats();
    let misses: u64 = stats.deadline_misses.iter().sum();
    let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    metrics.set_gauge(IO_METRICS[7].name, over);
    metrics.set_gauge(IO_METRICS[8].name, count(stats.queued as u64));
    metrics.set_gauge(IO_METRICS[9].name, count(stats.in_flight as u64));
    metrics.set_gauge(IO_METRICS[10].name, i64::from(stats.prefetch_share_pct));
    metrics.set_gauge(IO_METRICS[11].name, count(misses));
    metrics.set_gauge(IO_METRICS[12].name, count(stats.fetch_bytes_in_flight));
    metrics.set_gauge(IO_METRICS[13].name, count(stats.parked as u64));
}

const SPARK_COLOR: Color = Color::rgba(0.35, 0.85, 0.45, 0.85);
const TITLE_COLOR: Color = Color::rgba(1.0, 0.82, 0.29, 1.0);

/// The page the panel draws, shared with its widget. `text` is reused for each value, so a
/// frame's paint allocates nothing of its own.
#[derive(Default)]
struct Shown {
    view: PageView,
    text: String,
}

pub(crate) struct Overlay {
    metrics: Metrics,
    registry: MetricRegistry,
    pages: OverlayPages,
    page: Option<OverlayPageId>,
    key: KeyCode,
    shown: Arc<Mutex<Shown>>,
    /// The screen and panel in the game's tree, once added.
    nodes: Option<(ScreenId, UiNodeId)>,
    since_memory: f32,
}

impl Overlay {
    pub(crate) fn new(settings: &OverlaySettings) -> Self {
        let registry = MetricRegistry::new();
        for set in [
            &FRAME_METRICS[..],
            &LATENCY_METRICS,
            &MEM_METRICS,
            &JOB_METRICS,
            &IO_METRICS,
            euc_rhi::STAGING_METRICS,
            euc_rhi::READBACK_METRICS,
            euc_rhi::STAGING_MEMORY_METRICS,
        ] {
            registry
                .register_all(set)
                .expect("the engine's metric names are valid and distinct");
        }
        Self {
            metrics: Metrics::new(),
            registry,
            pages: OverlayPages::new(),
            page: settings.page,
            key: KeyCode::from_name(&settings.key),
            shown: Arc::default(),
            nodes: None,
            since_memory: MEMORY_PERIOD_S,
        }
    }

    pub(crate) fn metrics(&self) -> &Metrics {
        &self.metrics
    }

    pub(crate) fn registry(&self) -> &MetricRegistry {
        &self.registry
    }

    pub(crate) fn page(&self) -> Option<OverlayPageId> {
        self.page
    }

    pub(crate) fn set_page(&mut self, page: Option<OverlayPageId>) {
        self.page = page;
    }

    /// Takes the overlay key: its press cycles the pages. True when `event` was the key, so it
    /// does not reach the game's actions.
    pub(crate) fn key_event(&mut self, event: &RawInputEvent) -> bool {
        let RawInputKind::Key {
            key,
            pressed,
            repeat,
        } = event.kind
        else {
            return false;
        };
        if key != self.key || key == KeyCode::Unknown {
            return false;
        }
        if pressed && !repeat {
            self.page = OverlayPageId::next(self.page);
        }
        true
    }

    /// Publishes this frame's gauges and samples every page, so a page has its history when
    /// it is shown. `gpu_ms` is the GPU time of the newest timed frame, while passes are timed.
    /// `io` is the content's IO service, read while the streaming page shows, since its
    /// residency report allocates.
    pub(crate) fn frame(
        &mut self,
        dt: f32,
        latency: &LatencyMarkers,
        gpu_ms: Option<f64>,
        io: Option<&Io>,
    ) {
        publish_frame(&self.metrics, f64::from(dt));
        publish_gpu_frame(&self.metrics, gpu_ms);
        publish_latency(&self.metrics, latency);
        self.since_memory += dt;
        if self.page == Some(OverlayPageId::Memory) && self.since_memory >= MEMORY_PERIOD_S {
            self.since_memory = 0.0;
            publish_memory_system(&self.metrics);
        }
        if let (Some(OverlayPageId::Streaming), Some(io)) = (self.page, io) {
            publish_io(&self.metrics, io);
        }
        self.pages.sample(&self.registry, &self.metrics);
    }

    /// Adds, updates or removes the panel in `ui`, before its update.
    pub(crate) fn apply(&mut self, ui: &mut UiTree) {
        let live = self
            .nodes
            .filter(|(_, node)| ui.node_id(*node) == Some(OVERLAY_NODE_ID));
        let Some(page) = self.page else {
            if let Some((screen, _)) = live {
                ui.pop_screen(screen);
            }
            self.nodes = None;
            return;
        };
        let node = match live {
            Some((_, node)) => node,
            None => {
                let (screen, root) = ui.push_screen(ScreenLayer::Hud);
                let Ok(node) = ui.insert(
                    root,
                    PanelWidget {
                        shown: Arc::clone(&self.shown),
                        rows: 0,
                    },
                ) else {
                    ui.pop_screen(screen);
                    return;
                };
                ui.set_id(node, OVERLAY_NODE_ID);
                for (property, value) in PANEL_STYLE {
                    ui.set_style(node, property, value);
                }
                self.nodes = Some((screen, node));
                node
            }
        };
        let rows = {
            let mut shown = lock(&self.shown);
            self.pages.view_into(page, &mut shown.view);
            shown.view.rows.len()
        };
        // The row count relays the panel out when it changes; the property marks it for paint.
        ui.set_prop(node, "rows", PropValue::Int(rows as i64));
    }
}

fn lock(shown: &Mutex<Shown>) -> std::sync::MutexGuard<'_, Shown> {
    shown
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The panel: the page's title, then a row per metric of its name, value and sparkline.
struct PanelWidget {
    shown: Arc<Mutex<Shown>>,
    rows: usize,
}

impl Widget for PanelWidget {
    fn type_name(&self) -> &'static str {
        "DiagOverlay"
    }

    fn measure(&self, cx: &mut MeasureCx, _max_width: Option<f32>) -> Size {
        let em = cx.style.font_size * cx.scale;
        let line = cx.text.line_height_in(cx.font(), em).ceil();
        Size {
            w: ((LABEL_EM + VALUE_EM + SPARK_EM + GAP_EM * 2.0) * em).ceil(),
            h: line * (self.rows + 1) as f32,
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        cx.background();
        let em = cx.style.font_size * cx.scale;
        let line = cx.line_height(em).ceil();
        let color = cx.style.color;
        let area = cx.content;
        let mut shown = lock(&self.shown);
        let Shown { view, text } = &mut *shown;
        let title = Rect::new(area.x, area.y, area.w, line);
        cx.text_px(view.title, title, TextAlign::Start, false, TITLE_COLOR, em);
        let value_x = area.x + LABEL_EM * em;
        let spark_x = value_x + (VALUE_EM + GAP_EM) * em;
        for (i, row) in view.rows.iter().enumerate() {
            let y = area.y + line * (i + 1) as f32;
            let label = Rect::new(area.x, y, LABEL_EM * em, line);
            cx.text_px(row.label, label, TextAlign::Start, false, color, em);
            text.clear();
            format_value(text, row);
            let value = Rect::new(value_x, y, VALUE_EM * em, line);
            cx.text_px(text, value, TextAlign::End, false, color, em);
            spark(
                cx,
                row,
                Rect::new(spark_x, y + 1.0, SPARK_EM * em, line - 2.0),
            );
        }
    }

    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("rows", PropValue::Int(rows)) => {
                let rows = rows.max(0) as usize;
                let changed = self.rows != rows;
                self.rows = rows;
                changed
            }
            _ => false,
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A row's value with its unit: bytes in MiB, whole numbers without decimals.
fn format_value(out: &mut String, row: &OverlayRow) {
    let _ = match row.unit {
        _ if !row.measured => write!(out, "—"),
        _ if row.unit.is_empty() && row.value == 0.0 && row.label.starts_with("No ") => Ok(()),
        "bytes" => write!(out, "{:.1} MiB", row.value / (1024.0 * 1024.0)),
        unit if row.value.fract() == 0.0 => write!(out, "{:.0} {unit}", row.value),
        unit => write!(out, "{:.2} {unit}", row.value),
    };
}

/// The row's history as bars, scaled to its largest sample.
fn spark(cx: &mut PaintCx, row: &OverlayRow, area: Rect) {
    let peak = row.spark.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if !row.measured || peak <= 0.0 || area.is_empty() {
        return;
    }
    let w = area.w / SPARK_LEN as f32;
    for (i, v) in row.spark.iter().enumerate() {
        let h = (v.abs() / peak * area.h).max(1.0);
        cx.list.push(DrawCmd::Rect {
            rect: Rect::new(area.x + w * i as f32, area.bottom() - h, w, h),
            color: SPARK_COLOR,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ui::{ReactiveCx, UiFrameInput, UiRootDesc};

    fn tree() -> UiTree {
        let mut ui = UiTree::new(UiRootDesc {
            width: 640.0,
            height: 360.0,
            scale: 1.0,
        });
        let font = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../content/fonts/Ubuntu-Light.ttf"),
        )
        .unwrap();
        ui.text_system().add_font("ui", font).unwrap();
        ui
    }

    fn key(key: KeyCode, pressed: bool) -> RawInputEvent {
        RawInputEvent {
            device: euc_platform::DeviceId::KEYBOARD,
            t_ns: 0,
            kind: RawInputKind::Key {
                key,
                pressed,
                repeat: false,
            },
        }
    }

    #[test]
    fn io_gauges_follow_the_categories() {
        for (category, desc) in StreamCategory::ALL.iter().zip(&IO_METRICS) {
            assert_eq!(desc.name, format!("euc.io.{}_bytes", category.name()));
        }
    }

    /// An IO service that has read one 4 KiB texture.
    fn io_with_a_texture() -> Io {
        use euc_asset_db::AssetId;
        use euc_io::{
            IoConfig, IoPriority, IoRequest, LoadingScope, MemoryMount, ResidencyManager, Vfs,
        };
        let vfs = Arc::new(Vfs::new());
        let mount = MemoryMount::new("game");
        mount.insert_asset(AssetId(7), 0, vec![0u8; 4096]);
        vfs.mount(Box::new(mount), 10);
        let io = Io::new(
            vfs,
            Arc::new(ResidencyManager::new([1 << 20; 7])),
            IoConfig::default(),
        );
        io.request(
            IoRequest::asset(AssetId(7), 0, IoPriority::Visible)
                .with_category(StreamCategory::Textures),
        )
        .wait(&LoadingScope::begin("test"))
        .unwrap();
        io
    }

    #[test]
    fn overlay_draws_the_streaming_page_categories() {
        let io = io_with_a_texture();
        let mut overlay = Overlay::new(&OverlaySettings::default());
        overlay.set_page(Some(OverlayPageId::Streaming));
        let mut ui = tree();
        let mut cx = ReactiveCx::new();
        for _ in 0..3 {
            overlay.frame(1.0 / 60.0, &LatencyMarkers::default(), None, Some(&io));
        }
        overlay.apply(&mut ui);
        ui.update(&mut cx, &UiFrameInput::default());
        let shown = lock(&overlay.shown);
        assert_eq!(shown.view.title, "Streaming");
        let labels: Vec<&str> = shown.view.rows.iter().map(|r| r.label).collect();
        let mut want: Vec<&str> = IO_METRICS.iter().map(|d| d.name).collect();
        want.sort_unstable();
        assert_eq!(
            labels, want,
            "every category, the queue and misses, by name"
        );
        let row = |name: &str| {
            shown
                .view
                .rows
                .iter()
                .find(|r| r.label == name)
                .map(|r| (r.measured, r.value))
                .unwrap()
        };
        assert_eq!(row("euc.io.textures_bytes"), (true, 4096.0));
        assert_eq!(row("euc.io.geometry_bytes"), (true, 0.0));
        assert_eq!(row("euc.io.over_budget"), (true, 0.0));
        drop(shown);
        assert_eq!(ui.find(&format!("#{OVERLAY_NODE_ID}")).len(), 1);
    }

    #[test]
    fn overlay_draws_frame_page_rows() {
        let mut overlay = Overlay::new(&OverlaySettings::default());
        let mut ui = tree();
        let mut cx = ReactiveCx::new();
        for _ in 0..3 {
            overlay.frame(1.0 / 60.0, &LatencyMarkers::default(), None, None);
        }
        overlay.apply(&mut ui);
        ui.update(&mut cx, &UiFrameInput::default());
        let node = ui.find(&format!("#{OVERLAY_NODE_ID}"))[0];
        let rect = ui.layout_rect(node).unwrap();
        let rows = lock(&overlay.shown).view.rows.len();
        assert_eq!(rows, FRAME_METRICS.len() + LATENCY_METRICS.len());
        assert!(rect.h > rect.w * 0.2 && rect.x == 8.0, "{rect:?}");
        let list = ui.layer_list(ScreenLayer::Hud).0;
        let glyphs = list
            .cmds
            .iter()
            .filter(|c| matches!(c, DrawCmd::Glyph { .. }))
            .count();
        let bars = list
            .cmds
            .iter()
            .filter(|c| matches!(c, DrawCmd::Rect { color, .. } if *color == SPARK_COLOR))
            .count();
        assert!(glyphs > 20, "{glyphs} glyphs");
        assert_eq!(bars % SPARK_LEN, 0);
        assert!(bars >= SPARK_LEN, "the frame time row draws its sparkline");

        // The key cycles to the memory page, then off; off removes the panel.
        assert!(!overlay.key_event(&key(KeyCode::F4, true)));
        assert!(overlay.key_event(&key(KeyCode::F3, true)));
        assert!(overlay.key_event(&key(KeyCode::F3, false)));
        assert_eq!(overlay.page(), Some(OverlayPageId::Memory));
        overlay.frame(1.0 / 60.0, &LatencyMarkers::default(), None, None);
        overlay.apply(&mut ui);
        assert_eq!(ui.find(&format!("#{OVERLAY_NODE_ID}")), vec![node]);
        overlay.set_page(None);
        overlay.apply(&mut ui);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(ui.find(&format!("#{OVERLAY_NODE_ID}")).is_empty());
        assert!(ui.layer_list(ScreenLayer::Hud).0.cmds.is_empty());
        assert!(!ui.wants_input(), "the overlay never takes focus");
    }
}
