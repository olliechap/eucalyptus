//! Mira `Kbd` (`cn-kbd`): 20px, radius-xs, muted fill, 10px type.

use egui::{vec2, Align2, Sense};

use super::theme::{paint_rect, text_width, MUTED, MUTED_FG, RADIUS_XS, TEXT_2XS};

pub fn kbd(ui: &mut egui::Ui, text: &str) {
    let text_w = text_width(ui, text, TEXT_2XS);
    let width = (text_w + 8.0).max(20.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    paint_rect(ui, rect, RADIUS_XS, MUTED, egui::Stroke::NONE);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(TEXT_2XS),
        MUTED_FG,
    );
}
