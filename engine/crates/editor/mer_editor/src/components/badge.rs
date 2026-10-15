//! Mira `Badge` (`cn-badge`). Outline is the one the inbox status uses.

use egui::{vec2, Align2, Color32, Sense, Stroke};

use super::theme::{
    paint_rect, text_width, BORDER, DESTRUCTIVE, DESTRUCTIVE_20, FOREGROUND, INPUT_FILL, PRIMARY,
    PRIMARY_FG, SECONDARY, TEXT_2XS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Default,
    Secondary,
    Outline,
    Destructive,
}

pub fn badge(ui: &mut egui::Ui, text: &str, variant: Variant) -> egui::Response {
    let width = text_width(ui, text, TEXT_2XS) + 16.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width.max(20.0), 20.0), Sense::hover());
    let (fill, color, border) = match variant {
        Variant::Default => (PRIMARY, PRIMARY_FG, Color32::TRANSPARENT),
        Variant::Secondary => (SECONDARY, FOREGROUND, Color32::TRANSPARENT),
        Variant::Outline => (INPUT_FILL, FOREGROUND, BORDER),
        Variant::Destructive => (DESTRUCTIVE_20, DESTRUCTIVE, Color32::TRANSPARENT),
    };
    paint_rect(
        ui,
        rect,
        rect.height() * 0.5,
        fill,
        Stroke::new(1.0, border),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(TEXT_2XS),
        color,
    );
    response
}
