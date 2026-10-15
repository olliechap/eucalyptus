//! Mira `Separator` (`cn-separator`): a 1px border line.

use egui::{vec2, Sense, Stroke};

use super::theme::BORDER;

pub fn horizontal(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, BORDER));
}

pub fn spaced(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    horizontal(ui);
    ui.add_space(8.0);
}
