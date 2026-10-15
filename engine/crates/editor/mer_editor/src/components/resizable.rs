//! Mira `Resizable` handle. 1px visible, 8px hit.

use egui::{pos2, Color32, Rangef, Rect, Sense, Stroke};

use super::theme::BORDER;

pub fn edge(
    ui: &mut egui::Ui,
    x: f32,
    y: Rangef,
    id: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Response {
    let hit = Rect::from_min_max(pos2(x - 4.0, y.min), pos2(x + 4.0, y.max));
    let response = ui.interact(hit, ui.id().with(("resize", id)), Sense::drag());
    let color = if response.hovered() || response.dragged() {
        Color32::from_rgb(115, 115, 115)
    } else {
        BORDER
    };
    ui.painter().vline(x, y, Stroke::new(1.0, color));
    response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
}
