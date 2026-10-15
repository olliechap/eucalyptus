//! Mira `Popover`. A small panel anchored to a point.

use egui::{pos2, vec2, Pos2};

use super::theme::popup_frame;

pub fn at(ctx: &egui::Context, pos: Pos2, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let mut inside = false;
    egui::Area::new(egui::Id::new("studio-popover"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            popup_frame().show(ui, |ui| {
                ui.set_min_width(160.0);
                ui.set_max_width(240.0);
                body(ui);
            });
            inside = ui.rect_contains_pointer(ui.min_rect());
        });
    let _ = vec2;
    let _ = pos2;
    inside
}
