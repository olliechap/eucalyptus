//! Mira `Empty` (`cn-empty`): dashed radius-xl, 24px padding, sm title, xs description.

use egui::{pos2, vec2, Align2, Stroke};

use super::theme::{medium, BORDER, FOREGROUND, MUTED_FG, RADIUS_XL, TEXT_SM, TEXT_XS};

pub fn empty(ui: &mut egui::Ui, title: &str, description: &str) {
    let width = ui.available_width().clamp(80.0, 480.0);
    let height = if description.is_empty() { 72.0 } else { 96.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    dashed_rect(ui, rect);
    ui.painter().text(
        pos2(rect.center().x, rect.top() + 28.0),
        Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(TEXT_SM),
        FOREGROUND,
    );
    let _ = medium(title, TEXT_SM, FOREGROUND);
    if !description.is_empty() {
        ui.painter().text(
            pos2(rect.center().x, rect.top() + 52.0),
            Align2::CENTER_CENTER,
            description,
            egui::FontId::proportional(TEXT_XS),
            MUTED_FG,
        );
    }
}

fn dashed_rect(ui: &egui::Ui, rect: egui::Rect) {
    let stroke = Stroke::new(1.0, BORDER);
    let inset = rect.shrink(0.5);
    for (a, b) in [
        (inset.left_top(), inset.right_top()),
        (inset.right_top(), inset.right_bottom()),
        (inset.right_bottom(), inset.left_bottom()),
        (inset.left_bottom(), inset.left_top()),
    ] {
        for shape in egui::Shape::dashed_line(&[a, b], stroke, 4.0, 3.0) {
            ui.painter().add(shape);
        }
    }
    let _ = RADIUS_XL;
}
