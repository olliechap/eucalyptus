//! Mira `Slider` (`cn-slider`): 4px track, primary range, 12px white thumb.

use egui::{pos2, vec2, Rect, Sense, Stroke};

use super::theme::{paint_focus, ring_30, MUTED, PRIMARY, RADIUS_MD, RING, WHITE};

pub fn slider(ui: &mut egui::Ui, value: f32) -> f32 {
    slider_sized(ui, value, ui.available_width().clamp(48.0, 220.0), true)
}

pub fn slider_sized(ui: &mut egui::Ui, value: f32, width: f32, enabled: bool) -> f32 {
    let width = width.max(48.0);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 16.0), sense);
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    ui.painter().rect_filled(track, RADIUS_MD, MUTED);
    let t = value.clamp(0.0, 1.0);
    let filled = Rect::from_min_max(
        track.left_top(),
        pos2(track.left() + track.width() * t, track.bottom()),
    );
    ui.painter().rect_filled(filled, RADIUS_MD, PRIMARY);
    let knob = pos2(track.left() + track.width() * t, rect.center().y);
    let knob_rect = Rect::from_center_size(knob, vec2(12.0, 12.0));
    ui.painter().rect_filled(knob_rect, RADIUS_MD, WHITE);
    ui.painter().rect_stroke(
        knob_rect,
        RADIUS_MD,
        Stroke::new(1.0, RING),
        egui::StrokeKind::Inside,
    );
    if response.hovered() || response.has_focus() || response.dragged() {
        ui.painter().rect_stroke(
            knob_rect.expand(1.0),
            RADIUS_MD + 1.0,
            Stroke::new(2.0, ring_30()),
            egui::StrokeKind::Outside,
        );
    }
    if response.has_focus() {
        paint_focus(ui, knob_rect, RADIUS_MD);
    }
    if enabled && (response.dragged() || response.clicked()) {
        let pointer = response
            .interact_pointer_pos()
            .map(|pos| pos.x)
            .unwrap_or(knob.x);
        ((pointer - track.left()) / track.width()).clamp(0.0, 1.0)
    } else {
        t
    }
}
