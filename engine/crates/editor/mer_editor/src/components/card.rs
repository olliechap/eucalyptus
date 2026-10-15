//! Mira `Card`, `CardHeader`, `CardContent`, `CardFooter`.
//! Rounded-lg, card fill, foreground ring.

use egui::{CornerRadius, Margin, Stroke};

use super::theme::{medium, CARD, CARD_RING, GROUP_LABEL, RADIUS_LG, TEXT_XS};

pub fn card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    frame(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

pub fn sections(
    ui: &mut egui::Ui,
    header: &str,
    content: impl FnOnce(&mut egui::Ui),
    footer: Option<&str>,
) {
    frame(ui, |ui| {
        ui.set_width(ui.available_width());
        if !header.is_empty() {
            ui.label(medium(header, 13.0, GROUP_LABEL));
            ui.add_space(8.0);
        }
        content(ui);
        if let Some(footer) = footer {
            ui.add_space(8.0);
            ui.label(medium(footer, TEXT_XS, GROUP_LABEL));
        }
    });
}

fn frame(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, CARD_RING))
        .corner_radius(CornerRadius::same(RADIUS_LG as u8))
        .inner_margin(Margin::same(16))
        .show(ui, body);
}
