//! Mira `Item` (`cn-item`): title, muted description, actions on the right.

use egui::{pos2, vec2, Align, Align2, Color32, Layout, Pos2, Rect, Sense};

use super::theme::{FOREGROUND, MUTED_FG, SIDEBAR_ACCENT, TEXT_SM, TEXT_XS};

pub fn item(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    actions: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 52.0), Sense::hover());
    let inner = rect.shrink2(vec2(12.0, 10.0));
    ui.painter().text(
        pos2(inner.left(), inner.center().y - 8.0),
        Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(TEXT_XS),
        FOREGROUND,
    );
    if !description.is_empty() {
        ui.painter().text(
            pos2(inner.left(), inner.center().y + 8.0),
            Align2::LEFT_CENTER,
            description,
            egui::FontId::proportional(TEXT_XS),
            MUTED_FG,
        );
    }
    let actions_rect = Rect::from_min_max(
        pos2((inner.right() - 220.0).max(inner.left()), inner.top()),
        inner.right_bottom(),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(actions_rect)
            .layout(Layout::right_to_left(Align::Center)),
        actions,
    );
}

/// A full-width inbox or beat row. Returns whether it was clicked.
pub fn selectable(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    selected: bool,
    icon: Option<fn(&egui::Ui, Pos2, Color32)>,
    actions: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let width = ui.available_width();
    let height = if description.is_empty() { 44.0 } else { 56.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, 0.0, SIDEBAR_ACCENT);
    }
    let text_left = if icon.is_some() {
        rect.left() + 40.0
    } else {
        rect.left() + 16.0
    };
    if let Some(icon) = icon {
        icon(ui, pos2(rect.left() + 20.0, rect.center().y), FOREGROUND);
    }
    let title_y = if description.is_empty() {
        rect.center().y
    } else {
        rect.center().y - 8.0
    };
    ui.painter().text(
        pos2(text_left, title_y),
        Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(TEXT_SM),
        FOREGROUND,
    );
    if !description.is_empty() {
        ui.painter().text(
            pos2(text_left, rect.center().y + 10.0),
            Align2::LEFT_CENTER,
            description,
            egui::FontId::proportional(TEXT_XS),
            MUTED_FG,
        );
    }
    let actions_rect = Rect::from_min_max(
        pos2((rect.right() - 160.0).max(text_left), rect.top()),
        pos2(rect.right() - 12.0, rect.bottom()),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(actions_rect)
            .layout(Layout::right_to_left(Align::Center)),
        actions,
    );
    response
}
