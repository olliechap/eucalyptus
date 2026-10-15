//! Mira `Item` (`cn-item`): title, muted description, actions on the right.

use egui::{pos2, vec2, Align, Align2, Layout, Rect, Sense};

use super::theme::{FOREGROUND, MUTED_FG, TEXT_XS};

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
