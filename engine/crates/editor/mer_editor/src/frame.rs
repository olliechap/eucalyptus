//! Page chrome shared by the workspace tabs.
//! A header is 40px. The body under it fills the panel.

use egui::{pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Stroke};

use crate::components::theme::{FOREGROUND, GROUP_LABEL, TEXT_SM, TEXT_XS};

pub const HEADER_H: f32 = 40.0;
pub const WELL: Color32 = Color32::from_rgb(18, 18, 18);
pub const DOC: f32 = 720.0;
/// White at 12% over the main panel.
pub const HAIRLINE: Color32 = Color32::from_rgb(59, 59, 59);

pub fn split(ui: &egui::Ui) -> (Rect, Rect) {
    let full = ui.max_rect();
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
    let body = Rect::from_min_max(header.left_bottom(), full.right_bottom());
    ui.painter().hline(
        header.x_range(),
        header.bottom() - 0.5,
        Stroke::new(1.0, HAIRLINE),
    );
    (header, body)
}

pub fn title(ui: &egui::Ui, header: Rect, text: &str) {
    semibold(
        ui,
        pos2(header.left() + 12.0, header.center().y),
        Align2::LEFT_CENTER,
        text,
        TEXT_SM,
        FOREGROUND,
    );
}

pub fn semibold(ui: &egui::Ui, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    ui.painter().text(pos, align, text, font.clone(), color);
    ui.painter()
        .text(pos + vec2(0.35, 0.0), align, text, font, color);
}

pub fn muted(ui: &egui::Ui, pos: Pos2, align: Align2, text: &str) {
    ui.painter()
        .text(pos, align, text, FontId::proportional(13.0), GROUP_LABEL);
}

pub fn section(ui: &egui::Ui, pos: Pos2, text: &str) {
    ui.painter().text(
        pos,
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(TEXT_XS),
        GROUP_LABEL,
    );
}

/// A document column. `centered` puts it in the middle of `rect`. Otherwise it
/// sits `inset` from the left. The gray outside it is the margin.
pub fn column(rect: Rect, centered: bool, inset: f32) -> Rect {
    let width = (rect.width() - inset).min(DOC).max(80.0);
    let left = if centered {
        rect.left() + (rect.width() - width) * 0.5
    } else {
        rect.left() + inset
    };
    Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()))
}
