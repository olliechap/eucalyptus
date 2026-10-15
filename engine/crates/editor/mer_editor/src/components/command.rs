//! Mira `Command` inside `CommandDialog` (`cn-command`, `cn-dialog`).
//! The bar overlays the window. It is not a tab and not a dropdown.

use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke};

use super::icons;
use super::theme::{
    overlay as overlay_color, paint_rect, FOREGROUND, INPUT_BORDER, INPUT_FILL, MUTED, MUTED_FG,
    POPOVER, RADIUS_MD, RADIUS_XL, TEXT_XS,
};

pub struct Row {
    pub group: &'static str,
    pub label: String,
}

pub enum Event {
    Close,
    Pick(usize),
}

pub fn overlay(
    ctx: &egui::Context,
    query: &mut String,
    rows: &[Row],
    cursor: &mut usize,
) -> Option<Event> {
    let mut event = None;
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::new("command-bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let backdrop = ui.interact(screen, ui.id().with("command-backdrop"), Sense::click());
            ui.painter().rect_filled(screen, 0.0, overlay_color());
            if backdrop.clicked() {
                event = Some(Event::Close);
            }
            let shown: Vec<usize> = if query.trim().is_empty() {
                Vec::new()
            } else {
                rows.iter()
                    .enumerate()
                    .take(8)
                    .map(|(index, _)| index)
                    .collect()
            };
            if !shown.is_empty() {
                *cursor = (*cursor).min(shown.len() - 1);
            }
            let list_h = if query.trim().is_empty() {
                0.0
            } else {
                list_height(rows, &shown)
            };
            let panel_w = (screen.width() - 32.0).min(384.0);
            let panel_h = 8.0 + 32.0 + list_h;
            let panel = Rect::from_min_size(
                pos2(
                    screen.center().x - panel_w * 0.5,
                    screen.top() + screen.height() / 3.0,
                ),
                vec2(panel_w, panel_h),
            );
            paint_rect(
                ui,
                panel,
                RADIUS_XL,
                POPOVER,
                Stroke::new(1.0, super::theme::CARD_RING),
            );
            let input = Rect::from_min_size(
                pos2(panel.left() + 4.0, panel.top() + 4.0),
                vec2(panel.width() - 8.0, 32.0),
            );
            paint_rect(
                ui,
                input,
                RADIUS_MD,
                INPUT_FILL,
                Stroke::new(1.0, INPUT_BORDER),
            );
            icons::search(
                ui,
                pos2(input.left() + 14.0, input.center().y),
                Color32::from_rgba_unmultiplied(MUTED_FG.r(), MUTED_FG.g(), MUTED_FG.b(), 128),
            );
            let field = Rect::from_min_max(
                pos2(input.left() + 28.0, input.top()),
                pos2(input.right() - 8.0, input.bottom()),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(field), |ui| {
                let output = egui::TextEdit::singleline(query)
                    .id(egui::Id::new("command-input"))
                    .hint_text("Search threads, files, assets, places")
                    .desired_width(f32::INFINITY)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .font(egui::FontId::proportional(TEXT_XS))
                    .show(ui);
                output.response.request_focus();
            });
            if query.trim().is_empty() {
                // The list stays empty until there is a query.
            } else if shown.is_empty() {
                ui.painter().text(
                    pos2(panel.center().x, input.bottom() + 28.0),
                    Align2::CENTER_CENTER,
                    "No matches.",
                    egui::FontId::proportional(TEXT_XS),
                    MUTED_FG,
                );
            } else {
                paint_rows(ui, panel, input.bottom(), rows, &shown, *cursor, &mut event);
            }
            let (up, down, enter, escape) = ui.input(|input| {
                (
                    input.key_pressed(egui::Key::ArrowUp),
                    input.key_pressed(egui::Key::ArrowDown),
                    input.key_pressed(egui::Key::Enter),
                    input.key_pressed(egui::Key::Escape),
                )
            });
            if escape {
                event = Some(Event::Close);
            } else if !shown.is_empty() && up {
                *cursor = cursor.saturating_sub(1);
            } else if !shown.is_empty() && down {
                *cursor = (*cursor + 1).min(shown.len() - 1);
            } else if !shown.is_empty() && enter {
                event = Some(Event::Pick(shown[*cursor]));
            }
        });
    event
}

fn list_height(rows: &[Row], shown: &[usize]) -> f32 {
    if shown.is_empty() {
        return if rows.is_empty() { 48.0 } else { 0.0 };
    }
    let mut height: f32 = 8.0;
    let mut last = "";
    for index in shown {
        let group = rows[*index].group;
        if group != last {
            height += 24.0;
            last = group;
        }
        height += 28.0;
    }
    height.min(288.0)
}

fn paint_rows(
    ui: &mut egui::Ui,
    panel: Rect,
    top: f32,
    rows: &[Row],
    shown: &[usize],
    cursor: usize,
    event: &mut Option<Event>,
) {
    let mut y = top + 4.0;
    let mut last = "";
    for (slot, index) in shown.iter().copied().enumerate() {
        let row = &rows[index];
        if row.group != last {
            ui.painter().text(
                pos2(panel.left() + 14.0, y + 12.0),
                Align2::LEFT_CENTER,
                row.group,
                egui::FontId::proportional(TEXT_XS),
                MUTED_FG,
            );
            y += 24.0;
            last = row.group;
        }
        let rect =
            Rect::from_min_size(pos2(panel.left() + 4.0, y), vec2(panel.width() - 8.0, 28.0));
        let response = ui.interact(rect, ui.id().with(("command-row", index)), Sense::click());
        if slot == cursor || response.hovered() {
            paint_rect(ui, rect, RADIUS_MD, MUTED, Stroke::NONE);
        }
        ui.painter().text(
            pos2(rect.left() + 10.0, rect.center().y),
            Align2::LEFT_CENTER,
            &row.label,
            egui::FontId::proportional(TEXT_XS),
            FOREGROUND,
        );
        if response.clicked() {
            *event = Some(Event::Pick(index));
        }
        y += 28.0;
    }
    let _ = panel;
}
