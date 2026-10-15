//! Mira `Tooltip` content: foreground fill, background type, radius-md, px-3 py-1.5.

use super::theme::{tooltip_frame, BACKGROUND, TEXT_XS};

pub fn tip(response: egui::Response, text: &str) -> egui::Response {
    if text.is_empty() {
        return response;
    }
    let mut tooltip = if response.enabled() {
        egui::Tooltip::for_enabled(&response)
    } else {
        egui::Tooltip::for_disabled(&response)
    };
    tooltip = tooltip.gap(6.0);
    tooltip.popup = tooltip.popup.frame(tooltip_frame());
    tooltip.show(|ui| {
        ui.label(egui::RichText::new(text).size(TEXT_XS).color(BACKGROUND));
    });
    response
}
