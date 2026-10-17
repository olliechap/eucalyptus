//! The preview panel at the top of the Graphs page's detail panel.
//!
//! A material graph is drawn on a sphere, plane or cube by the engine's renderer on a worker
//! thread ([`MaterialPreview`]). The panel waits `graph.preview_debounce_ms` after the last
//! edit before it asks, so a run of quick edits compiles once. A change to parameter values
//! alone sets them on the preview without a compile.
//!
//! An animation graph plays on the test biped, drawn as bone lines ([`AnimPreview`]). Its
//! parameters are set below the picture for the preview only; dragging turns the view.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use egui::{
    pos2, vec2, Align2, ColorImage, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui,
};
use mer_editor_graph::{Graph, PreviewKind};
use mer_editor_graph_domains::{
    AnimPreview, AnimationAdapter, MaterialAdapter, MaterialGraph, MaterialPreview, ParamKind,
    ParamValue, PreviewFrame, PreviewShape,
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
    /// The animation preview.
    pub(crate) anim: AnimPanel,
}

/// The animation preview's state.
#[derive(Default)]
pub struct AnimPanel {
    adapter: Option<AnimationAdapter>,
    /// The asset and canvas generation the preview was built from.
    built: Option<(String, u64)>,
    preview: Option<Result<AnimPreview, String>>,
    /// Values the person set, kept when the graph changes.
    values: BTreeMap<String, ParamValue>,
    pub paused: bool,
    last: Option<Instant>,
    /// The view's turn about the vertical, radians.
    yaw: f32,
}

impl AnimPanel {
    /// The playing preview, when the graph binds.
    #[cfg(test)]
    pub fn preview(&self) -> Option<&AnimPreview> {
        self.preview.as_ref().and_then(|p| p.as_ref().ok())
    }

    fn build(&mut self, asset: &str, generation: u64, graph: &Graph) {
        if self
            .built
            .as_ref()
            .is_some_and(|(a, g)| a == asset && *g == generation)
        {
            return;
        }
        if self.built.as_ref().is_some_and(|(a, _)| a != asset) {
            self.values.clear();
        }
        let adapter = self.adapter.get_or_insert_with(AnimationAdapter::new);
        let mut made = adapter
            .to_anim(&graph.doc)
            .map_err(|e| e.to_string())
            .and_then(|g| AnimPreview::new(&g));
        if let Ok(preview) = &mut made {
            for (name, value) in &self.values {
                let _ = set(preview, name, *value);
            }
        }
        self.preview = Some(made);
        self.built = Some((asset.to_string(), generation));
    }
}

fn set(preview: &mut AnimPreview, name: &str, value: ParamValue) -> Result<(), String> {
    match value {
        ParamValue::Float(v) => preview.set_float(name, v),
        ParamValue::Bool(v) => preview.set_bool(name, v),
        ParamValue::Int(v) => preview.set_int(name, v),
        ParamValue::Event(_) => preview.fire(name),
    }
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

/// A problem across the bottom of the picture.
fn problem_band(ui: &Ui, rect: Rect, text: &str, p: &theme::Palette) {
    let band = Rect::from_min_max(
        pos2(rect.left() + 1.0, rect.bottom() - 46.0),
        rect.right_bottom() - vec2(1.0, 1.0),
    );
    ui.painter()
        .rect_filled(band, 0.0, p.raised.gamma_multiply(0.92));
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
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

/// Draws the preview for `graph`. Returns a material shape the person picked, to save as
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
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::drag());
    ui.painter().rect(
        rect,
        theme::radius::CARD,
        p.raised,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    match graph.adapter().preview() {
        PreviewKind::MaterialSphere => material(
            ui,
            panel,
            rect,
            side,
            asset,
            generation,
            graph,
            shape_setting,
            debounce,
        ),
        PreviewKind::AnimCharacter => {
            anim(
                ui,
                &mut panel.anim,
                rect,
                &response,
                asset,
                generation,
                graph,
            );
            None
        }
        kind => {
            let text = if kind == PreviewKind::ScriptDebug {
                "Scripts run in the game. Stepping through a running script comes later."
            } else {
                "This kind of graph has no preview yet."
            };
            message(ui, rect, text, p.text3);
            None
        }
    }
}

/// Text in the middle of the picture, wrapped to its width.
fn message(ui: &Ui, rect: Rect, text: &str, colour: egui::Color32) {
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
        theme::body(size::SMALL),
        colour,
        rect.width() - 32.0,
    );
    job.halign = egui::Align::Center;
    let galley = ui.painter().layout_job(job);
    let top = pos2(rect.center().x, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(top, galley, colour);
}

#[allow(clippy::too_many_arguments)]
fn material(
    ui: &mut Ui,
    panel: &mut Panel,
    rect: Rect,
    side: f32,
    asset: &str,
    generation: u64,
    graph: &Graph,
    shape_setting: &str,
    debounce: Duration,
) -> Option<&'static str> {
    let p = theme::palette(ui.ctx());
    let message = |ui: &Ui, text: &str| message(ui, rect, text, p.text3);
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
        problem_band(ui, rect, &format!("Not updated. {problem}"), &p);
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

/// Turns a model-space point into the picture: a turn about +Y, a slight look down, the feet
/// near the bottom.
fn project(rect: Rect, yaw: f32, at: [f32; 3]) -> Pos2 {
    let (sy, cy) = yaw.sin_cos();
    let x = at[0] * cy + at[2] * sy;
    let z = -at[0] * sy + at[2] * cy;
    let pitch = 0.3f32;
    let y = at[1] * pitch.cos() - z * pitch.sin();
    let scale = rect.height() * 0.42;
    pos2(
        rect.center().x + x * scale,
        rect.bottom() - rect.height() * 0.16 - y * scale,
    )
}

fn anim(
    ui: &mut Ui,
    panel: &mut AnimPanel,
    rect: Rect,
    response: &egui::Response,
    asset: &str,
    generation: u64,
    graph: &Graph,
) {
    let p = theme::palette(ui.ctx());
    panel.build(asset, generation, graph);
    if response.dragged() {
        panel.yaw += response.drag_delta().x * 0.01;
    }
    let now = Instant::now();
    let dt = panel
        .last
        .map_or(0.0, |t| now.duration_since(t).as_secs_f32())
        .min(0.1);
    panel.last = Some(now);
    let paused = panel.paused;
    let yaw = panel.yaw - 0.6;
    let painter = ui.painter_at(rect);
    // The floor: a square grid a metre either way.
    let floor = Stroke::new(1.0, p.border);
    for i in -2..=2 {
        let t = i as f32 * 0.5;
        painter.line_segment(
            [
                project(rect, yaw, [t, 0.0, -1.0]),
                project(rect, yaw, [t, 0.0, 1.0]),
            ],
            floor,
        );
        painter.line_segment(
            [
                project(rect, yaw, [-1.0, 0.0, t]),
                project(rect, yaw, [1.0, 0.0, t]),
            ],
            floor,
        );
    }
    let failed = match panel.preview.as_mut() {
        Some(Ok(preview)) => {
            let stepped = if paused { Ok(()) } else { preview.step(dt) };
            if !paused {
                ui.ctx().request_repaint();
            }
            for (from, to) in preview.bones() {
                let (a, b) = (project(rect, yaw, from), project(rect, yaw, to));
                painter.line_segment([a, b], Stroke::new(3.0, p.accent));
                painter.circle_filled(b, 3.5, p.text);
            }
            let states: Vec<String> = preview
                .states()
                .into_iter()
                .map(|(m, s)| format!("{m}: {s}"))
                .collect();
            painter.text(
                rect.left_top() + vec2(10.0, 8.0),
                Align2::LEFT_TOP,
                states.join("\n"),
                theme::body(size::SMALL),
                p.text2,
            );
            painter.text(
                rect.right_top() + vec2(-10.0, 8.0),
                Align2::RIGHT_TOP,
                format!("{:.1} s", preview.time),
                theme::body(size::TINY),
                p.text3,
            );
            stepped.err()
        }
        Some(Err(why)) => Some(why.clone()),
        None => None,
    };
    if let Some(why) = &failed {
        problem_band(ui, rect, &format!("Not playing. {why}"), &p);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let label = if panel.paused { "Play" } else { "Pause" };
        if widgets::chip(ui, label, false).clicked() {
            panel.paused = !panel.paused;
        }
        if widgets::chip(ui, "Restart", false).clicked() {
            panel.built = None;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            widgets::text(ui, "Test biped, stand-in clips", size::TINY, p.text3);
        });
    });
    let Some(Ok(preview)) = panel.preview.as_mut() else {
        return;
    };
    let mut changed = Vec::new();
    let parameters = preview.parameters();
    if !parameters.is_empty() {
        ui.add_space(4.0);
        widgets::text(
            ui,
            "Values to try. They are not saved.",
            size::TINY,
            p.text3,
        );
    }
    for (name, kind) in parameters {
        ui.horizontal(|ui| {
            ui.add_sized(
                vec2(96.0, 22.0),
                egui::Label::new(
                    egui::RichText::new(name.replace('_', " "))
                        .color(p.text2)
                        .size(size::SMALL),
                )
                .truncate(),
            );
            let now = preview.value(&name);
            match (kind, now) {
                (ParamKind::Float(_), Some(ParamValue::Float(mut v))) => {
                    if ui
                        .add(egui::DragValue::new(&mut v).speed(0.05).max_decimals(2))
                        .changed()
                    {
                        changed.push((name.clone(), ParamValue::Float(v)));
                    }
                }
                (ParamKind::Bool(_), Some(ParamValue::Bool(mut v))) => {
                    if widgets::switch(ui, &mut v).changed() {
                        changed.push((name.clone(), ParamValue::Bool(v)));
                    }
                }
                (ParamKind::Int(_), Some(ParamValue::Int(mut v))) => {
                    if ui.add(egui::DragValue::new(&mut v)).changed() {
                        changed.push((name.clone(), ParamValue::Int(v)));
                    }
                }
                (ParamKind::Event, _) if widgets::chip(ui, "Fire", false).clicked() => {
                    changed.push((name.clone(), ParamValue::Event(true)));
                }
                _ => {}
            }
        });
    }
    for (name, value) in changed {
        if set(preview, &name, value).is_ok() && !matches!(value, ParamValue::Event(_)) {
            panel.values.insert(name, value);
        }
    }
}
