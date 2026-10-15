//! Mira `Toggle` (`cn-toggle`), outline variant. Tool modes use this.

use egui::{vec2, Align2, Sense, Stroke};

use super::theme::{
    paint_focus, paint_rect, text_width, FOREGROUND, INPUT_BORDER, MUTED, RADIUS_MD, RING, TEXT_XS,
};

pub fn toggle(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let width = text_width(ui, label, TEXT_XS) + 16.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width.max(28.0), 28.0), Sense::click());
    let fill = if on {
        MUTED
    } else {
        egui::Color32::TRANSPARENT
    };
    let border = if response.has_focus() {
        RING
    } else {
        INPUT_BORDER
    };
    paint_rect(ui, rect, RADIUS_MD, fill, Stroke::new(1.0, border));
    if response.has_focus() {
        paint_focus(ui, rect, RADIUS_MD);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(TEXT_XS),
        FOREGROUND,
    );
    response
}
