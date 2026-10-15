//! Mira `Empty`, `EmptyHeader`, `EmptyMedia`, `EmptyTitle`, `EmptyDescription`.
//! Centered in the body. No dashed postcard: the page frame is the container.

use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Sense};

use super::theme::{medium, FOREGROUND, GROUP_LABEL, MUTED, MUTED_FG, TEXT_SM};

pub fn empty(ui: &mut egui::Ui, title: &str, description: &str) {
    let rect = ui.available_rect_before_wrap();
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return;
    }
    ui.allocate_rect(rect, Sense::hover());
    paint(ui, rect, None, title, description);
}

pub fn empty_icon(
    ui: &mut egui::Ui,
    rect: Rect,
    icon: fn(&egui::Ui, Pos2, Color32),
    title: &str,
    description: &str,
) {
    paint(ui, rect, Some(icon), title, description);
}

pub fn paint(
    ui: &egui::Ui,
    rect: Rect,
    icon: Option<fn(&egui::Ui, Pos2, Color32)>,
    title: &str,
    description: &str,
) {
    let icon_h = if icon.is_some() { 40.0 } else { 0.0 };
    let desc_h = if description.is_empty() { 0.0 } else { 18.0 };
    let block = icon_h + 22.0 + desc_h;
    let mut y = rect.center().y - block * 0.5;
    if let Some(icon) = icon {
        let media = Rect::from_center_size(pos2(rect.center().x, y + 16.0), vec2(32.0, 32.0));
        ui.painter().rect_filled(media, 8.0, MUTED);
        icon(ui, media.center(), GROUP_LABEL);
        y += 40.0;
    }
    ui.painter().text(
        pos2(rect.center().x, y + 8.0),
        Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(18.0),
        FOREGROUND,
    );
    let _ = medium(title, TEXT_SM, FOREGROUND);
    if !description.is_empty() {
        ui.painter().text(
            pos2(rect.center().x, y + 28.0),
            Align2::CENTER_CENTER,
            description,
            egui::FontId::proportional(13.0),
            MUTED_FG,
        );
    }
}
