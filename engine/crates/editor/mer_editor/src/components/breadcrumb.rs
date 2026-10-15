//! Mira `Breadcrumb`. Parts separated by a chevron.

use egui::{vec2, Sense};

use super::icons::chevron_right;
use super::theme::{FOREGROUND, MUTED_FG, TEXT_SM};

pub fn show(ui: &mut egui::Ui, parts: &[&str]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                let (rect, _) = ui.allocate_exact_size(vec2(12.0, 16.0), Sense::hover());
                chevron_right(ui, rect.center(), MUTED_FG);
            }
            let color = if index + 1 == parts.len() {
                FOREGROUND
            } else {
                MUTED_FG
            };
            ui.label(
                egui::RichText::new(*part)
                    .size(TEXT_SM)
                    .strong()
                    .color(color),
            );
        }
    });
}
