//! Names the module map already uses, pointed at the Mira tokens.
//! Stub gold and the v1 ring stay where the map draws them.

use egui::{pos2, Color32, Rect, RichText, Stroke};

pub(crate) use crate::components::theme::{
    BACKGROUND as CANVAS, BORDER, CARD as SURFACE, CONTENT, FOREGROUND as TEXT, MUTED_FG as MUTED,
    PAD, RADIUS_MD as RADIUS, RING as BORDER_STRONG, SECONDARY as RAISED, SIDEBAR_W, TEXT_SM,
    TEXT_XS,
};

pub(crate) const RAIL_W: f32 = 48.0;
pub(crate) const ROW_H: f32 = 32.0;
pub(crate) const DIM: Color32 = Color32::from_rgb(115, 115, 115);
pub(crate) const STUB: Color32 = Color32::from_rgb(186, 152, 96);
pub(crate) const RING_V1: Color32 = Color32::from_rgb(198, 202, 208);

pub(crate) fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    ui.label(RichText::new(title).size(TEXT_SM).color(TEXT));
    ui.add_space(4.0);
    ui.label(RichText::new(body).size(TEXT_XS).color(MUTED));
}

pub(crate) fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(TEXT_XS).color(MUTED));
    ui.add_space(2.0);
}

pub(crate) fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(TEXT_XS).color(MUTED));
        ui.label(RichText::new(value).size(TEXT_SM).color(TEXT));
    });
}

pub(crate) fn content_rect(ui: &egui::Ui) -> Rect {
    let area = ui.available_rect_before_wrap();
    Rect::from_min_max(
        pos2(area.left() + CONTENT, area.top()),
        pos2(area.right() - CONTENT, area.bottom() - PAD),
    )
}

pub(crate) fn inset_rect(rect: Rect, pad: f32) -> Rect {
    Rect::from_min_max(
        pos2(rect.left() + pad, rect.top() + pad),
        pos2(rect.right() - pad, rect.bottom() - pad),
    )
}

pub(crate) fn paint_round(ui: &egui::Ui, rect: Rect, fill: Color32, stroke: Stroke) {
    ui.painter().rect_filled(rect, RADIUS, fill);
    if stroke != Stroke::NONE {
        ui.painter()
            .rect_stroke(rect, RADIUS, stroke, egui::StrokeKind::Inside);
    }
}
