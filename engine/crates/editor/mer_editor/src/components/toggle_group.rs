//! Mira `ToggleGroup`, type single, size sm. Items share one outline.

use egui::{pos2, vec2, Align2, Sense, Stroke};

use super::theme::{
    paint_focus, paint_rect, text_width, FOREGROUND, INPUT_BORDER, MUTED, RADIUS_MD, TEXT_XS,
};

pub fn single(ui: &mut egui::Ui, labels: &[&str], selected: usize) -> Option<usize> {
    let mut widths = Vec::with_capacity(labels.len());
    let mut total = 0.0;
    for label in labels {
        let width = text_width(ui, label, TEXT_XS) + 16.0;
        widths.push(width);
        total += width;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(total.max(28.0), 28.0), Sense::hover());
    paint_rect(
        ui,
        rect,
        RADIUS_MD,
        egui::Color32::TRANSPARENT,
        Stroke::new(1.0, INPUT_BORDER),
    );
    let mut chosen = None;
    let mut x = rect.left();
    for (index, label) in labels.iter().enumerate() {
        let item =
            egui::Rect::from_min_size(pos2(x, rect.top()), vec2(widths[index], rect.height()));
        let response = ui.interact(
            item,
            ui.id().with(("toggle-group", index, *label)),
            Sense::click(),
        );
        let on = index == selected;
        if on {
            ui.painter().rect_filled(item, 0.0, MUTED);
        }
        if response.has_focus() {
            paint_focus(ui, item, RADIUS_MD);
        }
        ui.painter().text(
            item.center(),
            Align2::CENTER_CENTER,
            *label,
            egui::FontId::proportional(TEXT_XS),
            FOREGROUND,
        );
        if index + 1 != labels.len() {
            ui.painter()
                .vline(item.right(), item.y_range(), Stroke::new(1.0, INPUT_BORDER));
        }
        if response.clicked() {
            chosen = Some(index);
        }
        x += widths[index];
    }
    chosen
}
