//! 16px line icons. These are drawings, not controls.

use egui::{pos2, Color32, Pos2, Stroke};

fn stroke(color: Color32) -> Stroke {
    Stroke::new(1.25, color)
}

pub fn plus(ui: &egui::Ui, center: Pos2, color: Color32) {
    let d = 5.0;
    ui.painter().line_segment(
        [pos2(center.x - d, center.y), pos2(center.x + d, center.y)],
        stroke(color),
    );
    ui.painter().line_segment(
        [pos2(center.x, center.y - d), pos2(center.x, center.y + d)],
        stroke(color),
    );
}

pub fn chevron_right(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().line_segment(
        [
            pos2(center.x - 3.0, center.y - 4.0),
            pos2(center.x + 2.0, center.y),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x + 2.0, center.y),
            pos2(center.x - 3.0, center.y + 4.0),
        ],
        s,
    );
}

pub fn chevron_left(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().line_segment(
        [
            pos2(center.x + 3.0, center.y - 4.0),
            pos2(center.x - 2.0, center.y),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 2.0, center.y),
            pos2(center.x + 3.0, center.y + 4.0),
        ],
        s,
    );
}

pub fn chevron_down(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().line_segment(
        [
            pos2(center.x - 4.0, center.y - 2.0),
            pos2(center.x, center.y + 3.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x, center.y + 3.0),
            pos2(center.x + 4.0, center.y - 2.0),
        ],
        s,
    );
}

pub fn search(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().circle_stroke(center, 4.0, s);
    ui.painter().line_segment(
        [
            pos2(center.x + 3.0, center.y + 3.0),
            pos2(center.x + 6.0, center.y + 6.0),
        ],
        s,
    );
}

pub fn panel(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    let rect = egui::Rect::from_center_size(center, egui::vec2(12.0, 10.0));
    ui.painter()
        .rect_stroke(rect, 1.5, s, egui::StrokeKind::Inside);
    ui.painter().vline(rect.left() + 4.0, rect.y_range(), s);
}

pub fn gear(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().circle_stroke(center, 2.5, s);
    for index in 0..6 {
        let angle = index as f32 * std::f32::consts::TAU / 6.0;
        let inner = 4.0;
        let outer = 6.5;
        ui.painter().line_segment(
            [
                pos2(
                    center.x + angle.cos() * inner,
                    center.y + angle.sin() * inner,
                ),
                pos2(
                    center.x + angle.cos() * outer,
                    center.y + angle.sin() * outer,
                ),
            ],
            s,
        );
    }
}

pub fn file(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    let rect = egui::Rect::from_center_size(center, egui::vec2(8.0, 10.0));
    ui.painter()
        .rect_stroke(rect, 1.0, s, egui::StrokeKind::Inside);
    ui.painter().line_segment(
        [
            pos2(rect.right() - 3.0, rect.top()),
            pos2(rect.right(), rect.top() + 3.0),
        ],
        s,
    );
}

pub fn globe(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().circle_stroke(center, 6.0, s);
    ui.painter().circle_stroke(center, 2.5, s);
    ui.painter()
        .hline(center.x - 6.0..=center.x + 6.0, center.y, s);
}

pub fn boxes(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    let top = pos2(center.x, center.y - 5.0);
    let left = pos2(center.x - 6.0, center.y - 2.0);
    let right = pos2(center.x + 6.0, center.y - 2.0);
    let bottom = pos2(center.x, center.y + 5.5);
    let mid = pos2(center.x, center.y + 1.0);
    for (a, b) in [
        (top, left),
        (top, right),
        (left, mid),
        (right, mid),
        (left, pos2(left.x, left.y + 4.0)),
        (right, pos2(right.x, right.y + 4.0)),
        (pos2(left.x, left.y + 4.0), bottom),
        (pos2(right.x, right.y + 4.0), bottom),
        (mid, bottom),
    ] {
        ui.painter().line_segment([a, b], s);
    }
}

pub fn app_window(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    let rect = egui::Rect::from_center_size(center, egui::vec2(12.0, 10.0));
    ui.painter()
        .rect_stroke(rect, 1.5, s, egui::StrokeKind::Inside);
    ui.painter().hline(rect.x_range(), rect.top() + 3.0, s);
}

pub fn book_open(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().line_segment(
        [
            pos2(center.x, center.y - 5.0),
            pos2(center.x, center.y + 5.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x, center.y - 5.0),
            pos2(center.x - 6.0, center.y - 3.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 6.0, center.y - 3.0),
            pos2(center.x - 6.0, center.y + 5.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 6.0, center.y + 5.0),
            pos2(center.x, center.y + 4.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x, center.y - 5.0),
            pos2(center.x + 6.0, center.y - 3.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x + 6.0, center.y - 3.0),
            pos2(center.x + 6.0, center.y + 5.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x + 6.0, center.y + 5.0),
            pos2(center.x, center.y + 4.0),
        ],
        s,
    );
}

pub fn inbox(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    ui.painter().line_segment(
        [
            pos2(center.x - 6.0, center.y - 2.0),
            pos2(center.x - 6.0, center.y + 4.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 6.0, center.y + 4.0),
            pos2(center.x + 6.0, center.y + 4.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x + 6.0, center.y + 4.0),
            pos2(center.x + 6.0, center.y - 2.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 6.0, center.y - 2.0),
            pos2(center.x - 2.0, center.y + 1.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x + 6.0, center.y - 2.0),
            pos2(center.x + 2.0, center.y + 1.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 2.0, center.y + 1.0),
            pos2(center.x + 2.0, center.y + 1.0),
        ],
        s,
    );
}

pub fn file_text(ui: &egui::Ui, center: Pos2, color: Color32) {
    file(ui, center, color);
    let s = stroke(color);
    ui.painter().line_segment(
        [
            pos2(center.x - 2.5, center.y - 1.0),
            pos2(center.x + 2.5, center.y - 1.0),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            pos2(center.x - 2.5, center.y + 1.5),
            pos2(center.x + 2.5, center.y + 1.5),
        ],
        s,
    );
}

pub fn message(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    let rect = egui::Rect::from_center_size(pos2(center.x, center.y - 1.0), egui::vec2(12.0, 8.0));
    ui.painter()
        .rect_stroke(rect, 1.5, s, egui::StrokeKind::Inside);
    ui.painter().line_segment(
        [
            pos2(rect.left() + 3.0, rect.bottom()),
            pos2(rect.left() + 1.0, rect.bottom() + 3.0),
        ],
        s,
    );
}

pub fn circle(ui: &egui::Ui, center: Pos2, color: Color32) {
    ui.painter().circle_stroke(center, 5.0, stroke(color));
}

pub fn folder(ui: &egui::Ui, center: Pos2, color: Color32) {
    let s = stroke(color);
    let left = center.x - 6.0;
    let right = center.x + 6.0;
    let top = center.y - 4.0;
    let bottom = center.y + 4.0;
    ui.painter()
        .line_segment([pos2(left, top + 2.0), pos2(left + 4.0, top + 2.0)], s);
    ui.painter()
        .line_segment([pos2(left + 4.0, top + 2.0), pos2(left + 6.0, top)], s);
    ui.painter()
        .line_segment([pos2(left + 6.0, top), pos2(right, top)], s);
    ui.painter()
        .line_segment([pos2(right, top), pos2(right, bottom)], s);
    ui.painter()
        .line_segment([pos2(right, bottom), pos2(left, bottom)], s);
    ui.painter()
        .line_segment([pos2(left, bottom), pos2(left, top + 2.0)], s);
}
