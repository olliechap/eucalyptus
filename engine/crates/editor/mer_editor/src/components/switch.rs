//! Mira `Switch` (`cn-switch`), default size 28×16.6 with a 14px thumb.

use egui::{pos2, vec2, Sense, Stroke};

use super::theme::{paint_focus, FOREGROUND, PRIMARY, PRIMARY_FG, RING, SWITCH_OFF};

pub fn switch(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 16.6), Sense::click());
    let fill = if on { PRIMARY } else { SWITCH_OFF };
    ui.painter().rect_filled(rect, rect.height() * 0.5, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            rect.height() * 0.5,
            Stroke::new(1.0, RING),
            egui::StrokeKind::Inside,
        );
        paint_focus(ui, rect, rect.height() * 0.5);
    }
    let thumb = if on { PRIMARY_FG } else { FOREGROUND };
    let x = if on {
        rect.left() + 20.0
    } else {
        rect.left() + 8.0
    };
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 7.0, thumb);
    response
}
