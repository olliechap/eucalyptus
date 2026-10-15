//! Mira `Label` (`cn-label`): text-xs, font-medium.

use super::theme::{medium, FOREGROUND, TEXT_XS};

pub fn label(ui: &mut egui::Ui, text: &str) {
    ui.label(medium(text, TEXT_XS, FOREGROUND));
}
