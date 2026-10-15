//! Mira `AspectRatio`. `ratio` is width / height.

use egui::{vec2, Rect, Sense};

pub fn show(ui: &mut egui::Ui, width: f32, ratio: f32, body: impl FnOnce(&mut egui::Ui, Rect)) {
    let height = if ratio <= 0.0 { width } else { width / ratio };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect);
        body(ui, rect);
    });
}
