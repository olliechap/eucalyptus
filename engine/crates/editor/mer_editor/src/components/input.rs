//! Mira `Input` (`cn-input`). Sidebar search uses the `h-8` sidebar input.

use egui::{vec2, Color32, Frame, Margin, Sense, Stroke};

use super::theme::{
    paint_focus, paint_rect, FOREGROUND, INPUT_BORDER, INPUT_FILL, MUTED_FG, RADIUS_MD, RING,
    TEXT_XS,
};

pub fn singleline(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    field(ui, text, hint, 28.0, false, None)
}

pub fn sidebar(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    field(ui, text, hint, 32.0, false, None)
}

fn field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    height: f32,
    multiline: bool,
    id: Option<egui::Id>,
) -> egui::Response {
    let width = ui.available_width().max(40.0);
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
