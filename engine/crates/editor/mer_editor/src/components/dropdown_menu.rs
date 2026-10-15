//! Mira `DropdownMenu` content, item, and separator.

use egui::{vec2, Align2, Sense};

use super::theme::{paint_rect, popup_frame, text_width, ACCENT, FOREGROUND, RADIUS_MD, TEXT_XS};

pub fn menu<R>(
    response: &egui::Response,
    align: egui::RectAlign,
    width: f32,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    egui::Popup::menu(response)
        .align(align)
        .width(width.max(128.0))
        .frame(popup_frame())
        .show(content)
}

pub fn item(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let width = ui
        .available_width()
        .max(text_width(ui, label, TEXT_XS) + 16.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    if selected || response.hovered() || response.has_focus() {
        paint_rect(ui, rect, RADIUS_MD, ACCENT, egui::Stroke::NONE);
    }
    ui.painter().text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(TEXT_XS),
        FOREGROUND,
    );
    response
}

pub fn separator(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(1.0, super::theme::BORDER_HALF),
    );
    ui.add_space(4.0);
}
