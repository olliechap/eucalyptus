//! The preview panel at the top of the Graphs page's detail panel.
//!
//! A material graph is drawn on a sphere, plane or cube by the engine's renderer on a worker
//! thread ([`MaterialPreview`]). The panel waits `graph.preview_debounce_ms` after the last
//! edit before it asks, so a run of quick edits compiles once. A change to parameter values
//! alone sets them on the preview without a compile.

use std::time::{Duration, Instant};

use egui::{vec2, Align2, ColorImage, Sense, Stroke, StrokeKind, TextureHandle, Ui};
use mer_editor_graph::{Graph, PreviewKind};
use mer_editor_graph_domains::{
    MaterialAdapter, MaterialGraph, MaterialPreview, PreviewFrame, PreviewShape,
};

use crate::theme::{self, size};
use crate::widgets;

/// Pixels the preview renders at; the panel scales it to fit.
const RENDER_SIZE: u32 = 256;
const SHAPES: [(PreviewShape, &str, &str); 3] = [
    (PreviewShape::Sphere, "sphere", "Sphere"),
    (PreviewShape::Plane, "plane", "Plane"),
    (PreviewShape::Cube, "cube", "Cube"),
];

/// What one material request was: the graph's asset, its compiled form and the shape.
type Request = (String, MaterialGraph, PreviewShape);

/// The preview panel's state.
#[derive(Default)]
pub struct Panel {
    adapter: Option<MaterialAdapter>,
    worker: Option<MaterialPreview>,
    /// The asset and canvas generation last converted, and what it converted to.
    converted: Option<(String, u64, Result<MaterialGraph, String>)>,
    /// A request waiting for the edits to settle, and when it last changed.
    pending: Option<(Request, Instant)>,
    /// The last request sent to the worker.
    sent: Option<Request>,
    waiting: bool,
    frame: Option<PreviewFrame>,
    /// The last good picture and the asset it shows.
    texture: Option<(String, TextureHandle)>,
}

impl Panel {
    /// The newest frame from the worker.
    pub fn frame(&self) -> Option<&PreviewFrame> {
        self.frame.as_ref()
    }

    /// The newest material graph of `asset`, converted once per canvas change.
    fn material(
        &mut self,
        asset: &str,
        generation: u64,
        graph: &Graph,
    ) -> Result<MaterialGraph, String> {
        let fresh = self
            .converted
            .as_ref()
            .is_some_and(|(a, g, _)| a == asset && *g == generation);
        if !fresh {
            let adapter = self.adapter.get_or_insert_with(MaterialAdapter::new);
            let converted = adapter.to_material(&graph.doc).map_err(|e| e.to_string());
            self.converted = Some((asset.to_string(), generation, converted));
        }
        self.converted
            .as_ref()
            .map(|(_, _, m)| m.clone())
            .unwrap_or_else(|| Err("no graph".into()))
    }

    /// Asks the worker for a frame once the request has been unchanged for `debounce`.
    fn request(&mut self, request: Request, debounce: Duration) -> Option<Duration> {
        if self.sent.as_ref() == Some(&request) {
            self.pending = None;
            return None;
        }
        let since = match &self.pending {
            Some((waiting, at)) if *waiting == request => *at,
            _ => {
                self.pending = Some((request.clone(), Instant::now()));
                Instant::now()
            }
        };
        let left = debounce.saturating_sub(since.elapsed());
        if !left.is_zero() {
            return Some(left);
        }
        let worker = self.worker.get_or_insert_with(MaterialPreview::start);
        worker.show(request.1.clone(), request.2, RENDER_SIZE);
        self.sent = Some(request);
        self.pending = None;
        self.waiting = true;
        None
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(frame) = self.worker.as_ref().and_then(MaterialPreview::poll) else {
            return;
        };
        self.waiting = false;
        if frame.problem.is_none() && !frame.rgba.is_empty() {
            let side = frame.size as usize;
            let image = ColorImage::from_rgba_unmultiplied([side, side], &frame.rgba);
            let asset = self
                .sent
                .as_ref()
                .map(|(a, _, _)| a.clone())
                .unwrap_or_default();
            match &mut self.texture {
                Some((shown, texture)) => {
                    texture.set(image, egui::TextureOptions::LINEAR);
                    *shown = asset;
                }
                None => {
                    let texture = ctx.load_texture(
                        "graph-material-preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.texture = Some((asset, texture));
                }
            }
        }
        self.frame = Some(frame);
    }
}

/// Draws the preview for `graph`. Returns a shape the person picked, to save as
/// `graph.preview.material_shape`.
pub fn show(
    ui: &mut Ui,
    panel: &mut Panel,
    asset: &str,
    generation: u64,
    graph: &Graph,
    shape_setting: &str,
    debounce: Duration,
) -> Option<&'static str> {
    let p = theme::palette(ui.ctx());
    let side = ui.available_width().min(220.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
    ui.painter().rect(
        rect,
        theme::radius::CARD,
        p.raised,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let message = |ui: &Ui, text: &str| {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            theme::body(size::SMALL),
            p.text3,
        );
    };
    if graph.adapter().preview() != PreviewKind::MaterialSphere {
        message(ui, "This kind of graph has no preview yet.");
        return None;
    }
    let shape = PreviewShape::parse(shape_setting);
    panel.receive(ui.ctx());
    let mut problem = None;
    match panel.material(asset, generation, graph) {
        Ok(material) => {
            if let Some(left) = panel.request((asset.to_string(), material, shape), debounce) {
                ui.ctx().request_repaint_after(left);
            }
        }
        Err(why) => problem = Some(why),
    }
    if panel.waiting {
        ui.ctx().request_repaint_after(Duration::from_millis(30));
    }
    let frame = panel
        .frame()
        .filter(|_| panel.sent.as_ref().is_some_and(|(a, _, _)| a == asset));
    if problem.is_none() {
        problem = frame.and_then(|f| f.problem.clone());
    }
    let picture = panel.texture.as_ref().filter(|(shown, _)| shown == asset);
    if let Some((_, texture)) = picture {
        let square = egui::Rect::from_center_size(rect.center(), vec2(side - 8.0, side - 8.0));
        ui.painter().image(
            texture.id(),
            square,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else if problem.is_none() {
        message(ui, "Drawing the preview");
    }
    if let Some(problem) = &problem {
        let band = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 1.0, rect.bottom() - 46.0),
            rect.right_bottom() - vec2(1.0, 1.0),
        );
        ui.painter()
            .rect_filled(band, 0.0, p.raised.gamma_multiply(0.92));
        let mut job = egui::text::LayoutJob::simple(
            format!("Not updated. {problem}"),
            theme::body(size::SMALL),
            p.danger,
            band.width() - 16.0,
        );
        job.wrap.max_rows = 2;
        job.wrap.overflow_character = Some('…');
        let galley = ui.painter().layout_job(job);
        let top = band.left_center() + vec2(8.0, -galley.size().y / 2.0);
        ui.painter().galley(top, galley, p.danger);
    }
    let mut picked = None;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (option, value, name) in SHAPES {
            if widgets::chip(ui, name, option == shape).clicked() && option != shape {
                picked = Some(value);
            }
        }
        if let Some(frame) = frame.filter(|f| f.problem.is_none()) {
            let ms = frame.took.as_millis();
            let what = if frame.recompiled {
                format!("Compiled in {ms} ms")
            } else {
                format!("Drawn in {ms} ms, no compile")
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::text(ui, &what, size::TINY, p.text3);
            });
        }
    });
    picked
}
