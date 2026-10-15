use egui::{pos2, Color32, Rect, RichText, Stroke};

pub(crate) const CANVAS: Color32 = Color32::from_rgb(14, 15, 17);
pub(crate) const SURFACE: Color32 = Color32::from_rgb(20, 21, 24);
pub(crate) const RAISED: Color32 = Color32::from_rgb(30, 32, 36);
pub(crate) const BORDER: Color32 = Color32::from_rgb(42, 44, 49);
pub(crate) const BORDER_STRONG: Color32 = Color32::from_rgb(78, 82, 90);
pub(crate) const TEXT: Color32 = Color32::from_rgb(232, 233, 236);
pub(crate) const MUTED: Color32 = Color32::from_rgb(138, 142, 150);
pub(crate) const DIM: Color32 = Color32::from_rgb(98, 102, 110);
pub(crate) const PRIMARY: Color32 = Color32::from_rgb(236, 236, 238);
pub(crate) const PRIMARY_HOVER: Color32 = Color32::from_rgb(255, 255, 255);
pub(crate) const ON_PRIMARY: Color32 = Color32::from_rgb(17, 17, 19);
pub(crate) const STUB: Color32 = Color32::from_rgb(186, 152, 96);
pub(crate) const RING_V1: Color32 = Color32::from_rgb(198, 202, 208);

pub(crate) const RADIUS: f32 = 6.0;
/// shadcn sidebar: 16rem expanded, 3rem icon rail, h-8 rows, p-2, p-4 content.
pub(crate) const SIDEBAR_W: f32 = 256.0;
pub(crate) const RAIL_W: f32 = 48.0;
pub(crate) const ROW_H: f32 = 32.0;
pub(crate) const PAD: f32 = 8.0;
pub(crate) const CONTENT: f32 = 16.0;
pub(crate) const ACCENT: Color32 = Color32::from_rgb(38, 40, 46);
pub(crate) const FOCUS: Color32 = Color32::from_rgb(168, 172, 180);

pub(crate) fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    ui.label(RichText::new(title).size(14.0).color(TEXT));
    ui.add_space(4.0);
    ui.label(RichText::new(body).size(12.0).color(MUTED));
}

pub(crate) fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(MUTED));
    ui.add_space(2.0);
}

pub(crate) fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED));
        ui.label(RichText::new(value).size(14.0).color(TEXT));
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
