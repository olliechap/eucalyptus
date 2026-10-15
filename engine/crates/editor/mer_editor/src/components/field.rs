//! Mira `Field`, `FieldLabel`, `FieldDescription`, and `FieldGroup`.
//! A settings row is a title, a description, and a control on the right.

use egui::{pos2, vec2, Align2, Rect, Sense, Stroke};

use super::theme::{medium, BORDER, FOREGROUND, MUTED_FG, TEXT_SM, TEXT_XS};

pub fn label(ui: &mut egui::Ui, text: &str) {
    ui.label(medium(text, TEXT_XS, MUTED_FG));
}

pub fn description(ui: &mut egui::Ui, text: &str) {
    if text.is_empty() {
        return;
    }
    ui.label(egui::RichText::new(text).size(13.0).color(MUTED_FG));
}

pub fn group(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// One Cursor-style row. Minimum height 44. A hairline sits on the bottom.
pub fn row(ui: &mut egui::Ui, title: &str, description: &str, control: impl FnOnce(&mut egui::Ui)) {
    let desc_h = if description.is_empty() { 0.0 } else { 18.0 };
    let height = (44.0_f32).max(22.0 + desc_h + 12.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.painter().text(
        pos2(rect.left(), rect.top() + 14.0),
        Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(TEXT_SM),
        FOREGROUND,
    );
    if !description.is_empty() {
        ui.painter().text(
            pos2(rect.left(), rect.top() + 32.0),
            Align2::LEFT_CENTER,
            description,
            egui::FontId::proportional(13.0),
            MUTED_FG,
        );
    }
    let control_w = 240.0_f32.min(rect.width() * 0.55);
    let control_rect = Rect::from_min_max(
        pos2(rect.right() - control_w, rect.top()),
        pos2(rect.right(), rect.bottom() - 1.0),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(control_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            control(ui);
        },
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, BORDER),
    );
}

pub fn muted_value(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(13.0).color(MUTED_FG));
}
