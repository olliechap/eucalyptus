//! Mira `Input` (`cn-input`). Sidebar search uses the `h-8` sidebar input.

use egui::{vec2, Frame, Margin, Sense, Stroke};

use super::theme::{
    paint_focus, paint_rect, FOREGROUND, INPUT_BORDER, INPUT_FILL, MUTED_FG, RADIUS_MD, RING,
    TEXT_XS,
};

pub fn singleline(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    field(ui, text, hint, 28.0, false, None, None)
}

pub fn singleline_width(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    field(ui, text, hint, 28.0, false, None, Some(width))
}

pub fn sidebar(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    field(ui, text, hint, 32.0, false, None, None)
}

fn field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    height: f32,
    multiline: bool,
    id: Option<egui::Id>,
    width: Option<f32>,
) -> egui::Response {
    let width = width.unwrap_or_else(|| ui.available_width().max(40.0));
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    paint_rect(
        ui,
        rect,
        RADIUS_MD,
        INPUT_FILL,
        Stroke::new(1.0, INPUT_BORDER),
    );
    let mut output = None;
    let inner = rect.shrink2(vec2(8.0, (height - TEXT_XS - 4.0).max(2.0) * 0.5));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.visuals_mut().weak_text_color = Some(MUTED_FG);
        ui.visuals_mut().override_text_color = Some(FOREGROUND);
        let mut edit = if multiline {
            egui::TextEdit::multiline(text)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
        } else {
            egui::TextEdit::singleline(text).desired_width(f32::INFINITY)
        };
        edit = edit
            .hint_text(hint)
            .font(egui::FontId::proportional(TEXT_XS))
            .frame(Frame::NONE)
            .margin(Margin::ZERO);
        if let Some(id) = id {
            edit = edit.id(id);
        }
        output = Some(edit.show(ui));
    });
    let response = output.expect("text edit").response.response;
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            RADIUS_MD,
            Stroke::new(1.0, RING),
            egui::StrokeKind::Inside,
        );
        paint_focus(ui, rect, RADIUS_MD);
    }
    response
}

pub fn area(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    min_height: f32,
    id: Option<egui::Id>,
) -> egui::text_edit::TextEditOutput {
    let width = ui.available_width().max(40.0);
    let height = min_height.max(64.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    paint_rect(
        ui,
        rect,
        RADIUS_MD,
        INPUT_FILL,
        Stroke::new(1.0, INPUT_BORDER),
    );
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8.0, rect.top() + 8.0),
        egui::pos2(rect.right() - 8.0, rect.bottom() - 8.0),
    );
    let mut output = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.visuals_mut().weak_text_color = Some(MUTED_FG);
        ui.visuals_mut().override_text_color = Some(FOREGROUND);
        let rows = ((height - 16.0) / (TEXT_XS + 4.0)).max(2.0) as usize;
        let mut edit = egui::TextEdit::multiline(text)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .desired_rows(rows)
            .font(egui::FontId::proportional(TEXT_XS))
            .frame(Frame::NONE)
            .margin(Margin::ZERO);
        if let Some(id) = id {
            edit = edit.id(id);
        }
        output = Some(edit.show(ui));
    });
    let output = output.expect("textarea");
    if output.response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            RADIUS_MD,
            Stroke::new(1.0, RING),
            egui::StrokeKind::Inside,
        );
        paint_focus(ui, rect, RADIUS_MD);
    }
    output
}

/// A document body: 16px type, transparent fill, no ring.
pub fn plain(
    ui: &mut egui::Ui,
    text: &mut String,
    id: egui::Id,
) -> egui::text_edit::TextEditOutput {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let mut output = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.visuals_mut().weak_text_color = Some(MUTED_FG);
        ui.visuals_mut().override_text_color = Some(FOREGROUND);
        let edit = egui::TextEdit::multiline(text)
            .id(id)
            .desired_width(f32::INFINITY)
            .desired_rows(((rect.height() / 24.0).max(4.0)) as usize)
            .font(egui::FontId::proportional(16.0))
            .frame(Frame::NONE)
            .margin(Margin::ZERO);
        output = Some(edit.show(ui));
    });
    output.expect("plain")
}

pub enum ComposerEvent {
    None,
    Send,
}

/// One-line height 44. Enter sends. Shift+Enter breaks a line. Grows to six lines.
pub fn composer(ui: &mut egui::Ui, text: &mut String) -> ComposerEvent {
    let lines = text.lines().count().max(1).min(6) as f32;
    let height = 44.0 + (lines - 1.0) * 18.0;
    let width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    paint_rect(
        ui,
        rect,
        RADIUS_MD,
        INPUT_FILL,
        Stroke::new(1.0, INPUT_BORDER),
    );
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 12.0, rect.top() + 10.0),
        egui::pos2(rect.right() - 12.0, rect.bottom() - 8.0),
    );
    let mut output = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.visuals_mut().weak_text_color = Some(MUTED_FG);
        ui.visuals_mut().override_text_color = Some(FOREGROUND);
        let edit = egui::TextEdit::multiline(text)
            .id(egui::Id::new("studio-composer"))
            .hint_text("Message")
            .desired_width(f32::INFINITY)
            .desired_rows(lines as usize)
            .font(egui::FontId::proportional(super::theme::TEXT_SM))
            .frame(Frame::NONE)
            .margin(Margin::ZERO);
        output = Some(edit.show(ui));
    });
    let output = output.expect("composer");
    if output.response.has_focus() {
        paint_focus(ui, rect, RADIUS_MD);
    }
    let (enter, shift) =
        ui.input(|input| (input.key_pressed(egui::Key::Enter), input.modifiers.shift));
    if output.response.has_focus() && enter && !shift {
        if text.ends_with('\n') {
            text.pop();
            if text.ends_with('\r') {
                text.pop();
            }
        }
        ComposerEvent::Send
    } else {
        ComposerEvent::None
    }
}
