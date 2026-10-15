//! Mira `Card` (`cn-card`): rounded-lg, card fill, 16px padding, foreground ring.

use egui::{CornerRadius, Margin, Stroke};

use super::theme::{CARD, CARD_RING, RADIUS_LG};

pub fn card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, CARD_RING))
        .corner_radius(CornerRadius::same(RADIUS_LG as u8))
        .inner_margin(Margin::same(16))
        .show(ui, body);
}
