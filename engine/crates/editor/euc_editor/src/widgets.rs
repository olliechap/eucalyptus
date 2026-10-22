//! The studio's controls. Each one paints itself from the [`Palette`], so pages only lay out.
//! The resizable split is [`crate::resizable`]: a panel group, panels, and the resize handle.

use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    vec2, Align2, Color32, CornerRadius, CursorIcon, Frame, Margin, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::icons::{self, Icon};
use crate::theme::{self, palette, radius, size, Palette};

/// How much a button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The one action a view is for: accent fill.
    Primary,
    /// A bordered button.
    Secondary,
    /// Text only until hovered.
    Ghost,
}

/// A button with an optional leading icon.
pub fn button(ui: &mut Ui, tone: Tone, icon: Option<Icon>, label: &str) -> Response {
    let p = palette(ui.ctx());
    let font = theme::strong(size::SMALL + 0.5);
    // Laid out without a colour, so the tone's text colour below applies.
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let width = galley.size().x + icon_w + if label.is_empty() { 10.0 } else { 24.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    let hovered = response.hovered() && ui.is_enabled();
    let (fill, text, stroke) = match tone {
        Tone::Primary => (
            if hovered {
                p.accent.gamma_multiply(0.88)
            } else {
                p.accent
            },
            p.on_accent,
            Stroke::NONE,
        ),
        Tone::Secondary => (
            if hovered {
                p.hover
            } else {
                Color32::TRANSPARENT
            },
            p.text,
            Stroke::new(1.0, p.border_strong),
        ),
        Tone::Ghost => (
            if hovered {
                p.hover
            } else {
                Color32::TRANSPARENT
            },
            p.text2,
            Stroke::NONE,
        ),
    };
    let painter = ui.painter();
    painter.rect(rect, radius::CONTROL, fill, stroke, StrokeKind::Inside);
    let mut x = rect.left() + if label.is_empty() { 5.0 } else { 12.0 };
    if let Some(icon) = icon {
        icons::paint(
            painter,
            Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), vec2(15.0, 15.0)),
            icon,
            text,
        );
        x += icon_w;
    }
    painter.galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        text,
    );
    focus_ring(ui, &response, rect, radius::CONTROL);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A square icon button with a tooltip.
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let hovered = response.hovered() && ui.is_enabled();
    if hovered {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    let color = if hovered { p.text } else { p.text2 };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(17.0)),
        icon,
        color,
    );
    focus_ring(ui, &response, rect, radius::CONTROL);
    response
        .on_hover_text(tooltip)
        .on_disabled_hover_text(tooltip)
}

/// A row in the sidebar. `collapsed` draws the icon alone, for the rail.
pub fn nav_item(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    badge: Option<(String, Color32)>,
    collapsed: bool,
) -> Response {
    nav_row(ui, icon, label, selected, badge, collapsed, 34.0)
}

/// [`nav_item`] at a given height, so a short window can fit every page.
pub fn nav_row(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    badge: Option<(String, Color32)>,
    collapsed: bool,
    height: f32,
) -> Response {
    let p = palette(ui.ctx());
    let width = if collapsed {
        36.0
    } else {
        ui.available_width()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, radius::CONTROL, p.selected);
    } else if response.hovered() {
        painter.rect_filled(rect, radius::CONTROL, p.hover);
    }
    focus_ring(ui, &response, rect, radius::CONTROL);
    let color = if selected { p.text } else { p.text2 };
    let icon_center = egui::pos2(rect.left() + 18.0, rect.center().y);
    icons::paint(
        painter,
        Rect::from_center_size(icon_center, Vec2::splat(17.0)),
        icon,
        if selected { p.accent } else { color },
    );
    if collapsed {
        if let Some((_, color)) = &badge {
            painter.circle_filled(rect.right_top() + vec2(-7.0, 8.0), 3.5, *color);
        }
        // The caller gives the rail its tooltip, with the shortcut.
        return response.on_hover_cursor(CursorIcon::PointingHand);
    }
    painter.text(
        egui::pos2(rect.left() + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if selected {
            theme::strong(size::BODY)
        } else {
            theme::body(size::BODY)
        },
        color,
    );
    if let Some((text, color)) = badge {
        count_badge(ui, rect.right_center() - vec2(10.0, 0.0), &text, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A small rounded count, right-aligned on `right_center`.
pub fn count_badge(ui: &Ui, right_center: egui::Pos2, text: &str, color: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::strong(size::TINY), color);
    let rect = Rect::from_min_size(
        right_center - vec2(galley.size().x + 12.0, 9.0),
        vec2(galley.size().x + 12.0, 18.0),
    );
    ui.painter()
        .rect_filled(rect, radius::PILL, color.gamma_multiply(0.16));
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
}

/// A rounded label with a coloured dot, for states and kinds.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let width = pill_width(ui.painter(), text);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    paint_pill(ui.painter(), rect.right_center(), text, color);
    response
}

/// How wide [`pill`] draws `text`.
pub fn pill_width(painter: &egui::Painter, text: &str) -> f32 {
    painter
        .layout_no_wrap(
            text.to_string(),
            theme::strong(size::TINY),
            Color32::PLACEHOLDER,
        )
        .size()
        .x
        + 24.0
}

/// Paints a [`pill`] ending at `right_center`, for rows that paint their own content. Returns
/// its rect.
pub fn paint_pill(
    painter: &egui::Painter,
    right_center: egui::Pos2,
    text: &str,
    color: Color32,
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_string(), theme::strong(size::TINY), color);
    let rect = Rect::from_min_size(
        right_center - vec2(galley.size().x + 24.0, 11.0),
        vec2(galley.size().x + 24.0, 22.0),
    );
    painter.rect_filled(rect, radius::PILL, color.gamma_multiply(0.14));
    painter.circle_filled(egui::pos2(rect.left() + 10.0, rect.center().y), 3.0, color);
    painter.galley(
        egui::pos2(rect.left() + 17.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    rect
}

/// A toggle chip for filters.
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let p = palette(ui.ctx());
    let color = if selected { p.text } else { p.text2 };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::body(size::SMALL + 0.5), color);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 22.0, 28.0), Sense::click());
    let fill = if selected {
        p.selected
    } else if response.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter()
        .rect(rect, radius::PILL, fill, stroke, StrokeKind::Inside);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    focus_ring(ui, &response, rect, radius::PILL);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A segmented control. Returns true when the choice changed.
pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = palette(ui.ctx());
    let font = theme::body(size::SMALL + 0.5);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), p.text)
                .size()
                .x
                + 24.0
        })
        .collect();
    let (outer, _) =
        ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, 32.0), Sense::hover());
    ui.painter().rect_filled(outer, radius::CONTROL, p.raised);
    let mut x = outer.left() + 3.0;
    let mut changed = false;
    for ((option, label), width) in options.iter().zip(widths) {
        let rect = Rect::from_min_size(egui::pos2(x, outer.top() + 3.0), vec2(width, 26.0));
        let response = ui
            .interact(rect, ui.id().with(label), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        focus_ring(ui, &response, rect, radius::CONTROL - 2);
        let on = *value == *option;
        if on {
            ui.painter().rect(
                rect,
                radius::CONTROL - 2,
                p.surface,
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font.clone(),
            if on { p.text } else { p.text2 },
        );
        if response.clicked() && !on {
            *value = *option;
            changed = true;
        }
        x += width;
    }
    changed
}

/// An on and off switch. The response is marked changed when it flips.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let p = palette(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    let track = if *on { p.accent } else { p.border_strong };
    ui.painter().rect_filled(rect, radius::PILL, track);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), 8.0, p.surface);
    focus_ring(ui, &response, rect, radius::PILL);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A segmented control where some options may be unavailable. Each option is a label, whether
/// it can be picked, and the tooltip it shows when it cannot. Returns the option clicked.
pub fn choice_bar(
    ui: &mut Ui,
    selected: Option<usize>,
    options: &[(&str, bool, &str)],
) -> (Option<usize>, Response) {
    let p = palette(ui.ctx());
    let font = theme::body(size::SMALL + 0.5);
    let widths: Vec<f32> = options
        .iter()
        .map(|(label, _, _)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), p.text)
                .size()
                .x
                + 22.0
        })
        .collect();
    let (outer, response) =
        ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, 32.0), Sense::hover());
    ui.painter().rect_filled(outer, radius::CONTROL, p.raised);
    let mut x = outer.left() + 3.0;
    let mut clicked = None;
    for (index, ((label, available, why), width)) in options.iter().zip(widths).enumerate() {
        let rect = Rect::from_min_size(egui::pos2(x, outer.top() + 3.0), vec2(width, 26.0));
        let usable = *available && ui.is_enabled();
        let option = ui.interact(
            rect,
            response.id.with(index),
            if usable {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let on = selected == Some(index);
        if on {
            ui.painter().rect(
                rect,
                radius::CONTROL - 2,
                p.surface,
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );
        }
        let color = if !available {
            p.text3.gamma_multiply(0.6)
        } else if on {
            p.text
        } else {
            p.text2
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font.clone(),
            color,
        );
        if usable {
            focus_ring(ui, &option, rect, radius::CONTROL - 2);
            let option = option.on_hover_cursor(CursorIcon::PointingHand);
            if option.clicked() && !on {
                clicked = Some(index);
            }
        } else if !available && !why.is_empty() {
            option.on_hover_text(*why);
        }
        x += width;
    }
    (clicked, response)
}

/// A search field with a leading icon. Returns the text edit's response.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let p = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    ui.painter().rect_filled(rect, radius::CONTROL, p.raised);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            egui::pos2(rect.left() + 16.0, rect.center().y),
            Vec2::splat(15.0),
        ),
        Icon::Search,
        p.text3,
    );
    let inner = Rect::from_min_max(
        rect.left_top() + vec2(30.0, 0.0),
        rect.right_bottom() - vec2(8.0, 0.0),
    );
    // A child, not `ui.put`: `put` moves the cursor, which overlaps the next control in a
    // right-to-left header.
    let mut field = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
    ));
    let response = field.add(
        egui::TextEdit::singleline(text)
            .hint_text(egui::RichText::new(hint).color(p.text3))
            .frame(Frame::NONE)
            .vertical_align(egui::Align::Center)
            .font(theme::body(size::BODY - 0.5)),
    );
    // A field shows where typing goes however it got focus, so its border is the ring.
    let border = if response.has_focus() {
        Stroke::new(1.5, p.accent)
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter()
        .rect_stroke(rect, radius::CONTROL, border, StrokeKind::Inside);
    response
}

/// A card: a rounded surface with a hairline border.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let p = palette(ui.ctx());
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(radius::CARD)
        .inner_margin(Margin::same(18))
        .show(ui, add)
}

/// A muted label above a group.
pub fn section(ui: &mut Ui, text: &str) {
    let p = palette(ui.ctx());
    ui.label(
        egui::RichText::new(text)
            .font(theme::strong(size::TINY))
            .color(p.text3),
    );
}

/// Primary and secondary text.
pub fn text(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    ui.label(
        egui::RichText::new(text)
            .font(theme::body(size))
            .color(color),
    )
}

pub fn strong(ui: &mut Ui, text: &str, size: f32) -> Response {
    let p = palette(ui.ctx());
    ui.label(
        egui::RichText::new(text)
            .font(theme::strong(size))
            .color(p.text),
    )
}

/// Text that wraps to the available width.
pub fn paragraph(ui: &mut Ui, text: &str, color: Color32) -> Response {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .font(theme::body(size::BODY - 0.5))
                .color(color),
        )
        .wrap(),
    )
}

/// Small words joined with " · " on one line, or one part per line when they do not fit, so a
/// part such as "5 min ago" never breaks in the middle.
pub fn meta(ui: &mut Ui, parts: &[&str], color: Color32) {
    let font = theme::body(size::SMALL);
    let line = parts.join(" · ");
    let width = ui
        .painter()
        .layout_no_wrap(line.clone(), font.clone(), color)
        .size()
        .x;
    let lines = if width <= ui.available_width() {
        vec![line]
    } else {
        parts.iter().map(|part| part.to_string()).collect()
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for line in lines {
            ui.add(
                egui::Label::new(egui::RichText::new(line).font(font.clone()).color(color))
                    .truncate()
                    .selectable(false),
            );
        }
    });
}

/// A centred icon, title and hint for a view with nothing in it yet.
pub fn empty_state(ui: &mut Ui, icon: Icon, title: &str, hint: &str) {
    let p = palette(ui.ctx());
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.28);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
        ui.painter().rect(
            rect,
            14,
            p.surface,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
            icon,
            p.text2,
        );
        ui.add_space(12.0);
        strong(ui, title, size::HEADING + 1.0);
        ui.add_space(2.0);
        ui.set_max_width(ui.available_width().min(380.0));
        ui.add(
            egui::Label::new(
                egui::RichText::new(hint)
                    .font(theme::body(size::BODY - 0.5))
                    .color(p.text2),
            )
            .wrap(),
        );
    });
}

/// A ring that fills clockwise from the top.
pub fn progress_ring(ui: &Ui, center: egui::Pos2, r: f32, fraction: f32, color: Color32) {
    let p = palette(ui.ctx());
    let width = (r * 0.22).max(2.5);
    ui.painter()
        .circle_stroke(center, r, Stroke::new(width, p.selected));
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.0 {
        return;
    }
    let steps = (64.0 * fraction).ceil() as usize + 1;
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let angle = -std::f32::consts::FRAC_PI_2
                + std::f32::consts::TAU * fraction * i as f32 / steps as f32;
            center + vec2(angle.cos(), angle.sin()) * r
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(width, color)));
}

/// A thin horizontal bar.
pub fn progress_bar(ui: &mut Ui, fraction: f32, color: Color32, width: f32) {
    let p = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, radius::PILL, p.selected);
    let mut filled = rect;
    filled.set_width(rect.width() * fraction.clamp(0.0, 1.0));
    if filled.width() > 0.0 {
        ui.painter().rect_filled(filled, radius::PILL, color);
    }
}

/// A keyboard key, such as `Ctrl K`.
pub fn kbd(ui: &mut Ui, keys: &str) {
    let p = palette(ui.ctx());
    let galley = ui
        .painter()
        .layout_no_wrap(keys.to_string(), theme::body(size::TINY), p.text2);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(12.0, 8.0), Sense::hover());
    ui.painter().rect(
        rect,
        5,
        p.raised,
        Stroke::new(1.0, p.border_strong),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text2);
}

/// A command in a code well with a copy button. Returns true when copy is clicked.
pub fn code_line(ui: &mut Ui, code: &str) -> bool {
    let p = palette(ui.ctx());
    Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(radius::CONTROL)
        .inner_margin(Margin {
            left: 12,
            right: 4,
            top: 3,
            bottom: 3,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let copied = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let copied = icon_button(ui, Icon::Copy, "Copy").clicked();
                        let (rect, response) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                        paint_truncated_centered(
                            ui.painter(),
                            rect.left_center(),
                            code,
                            theme::mono(size::SMALL),
                            p.text,
                            rect.width(),
                        );
                        response.on_hover_text(code);
                        copied
                    })
                    .inner;
                copied
            })
            .inner
        })
        .inner
}

/// A read-only value in a field-shaped box, for numbers that cannot be edited yet.
pub fn value_box(ui: &mut Ui, text: &str, width: f32) -> Response {
    let p = palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
    ui.painter().rect(
        rect,
        radius::CONTROL - 2,
        p.raised,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        theme::body(size::SMALL),
        p.text3,
    );
    response
}

/// `text` painted at the left of a fixed-width cell, for label columns.
pub fn cell(ui: &mut Ui, text: &str, width: f32, font: egui::FontId, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    paint_truncated_centered(
        ui.painter(),
        rect.left_center(),
        text,
        font,
        color,
        width - 6.0,
    );
}

/// A hairline across the available width.
pub fn divider(ui: &mut Ui) {
    let p = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, p.border));
}

/// A clickable row with hover and selection fills. The caller paints its content.
pub fn row(ui: &mut Ui, height: f32, selected: bool) -> (Rect, Response) {
    let p = palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if selected {
        ui.painter().rect_filled(rect, radius::CONTROL, p.selected);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    focus_ring(ui, &response, rect, radius::CONTROL);
    (rect, response.on_hover_cursor(CursorIcon::PointingHand))
}

/// Where [`track_focus`] keeps whether the keyboard moved focus last.
fn keyboard_id() -> egui::Id {
    egui::Id::new("studio-keyboard-focus")
}

/// Notes, once a frame, whether the person is moving through controls with the keyboard. Focus
/// rings show after Tab, not after a click, so a mouse user never sees them.
pub fn track_focus(ctx: &egui::Context) {
    let (keys, pointer) = ctx.input(|i| {
        let keys = i.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Tab
                        | egui::Key::ArrowUp
                        | egui::Key::ArrowDown
                        | egui::Key::ArrowLeft
                        | egui::Key::ArrowRight,
                    pressed: true,
                    ..
                }
            )
        });
        (keys, i.pointer.any_pressed())
    });
    if keys || pointer {
        ctx.data_mut(|data| data.insert_temp(keyboard_id(), keys && !pointer));
    }
}

/// True when `response` has focus and the keyboard put it there.
pub fn focus_visible(ui: &Ui, response: &Response) -> bool {
    response.has_focus()
        && ui
            .ctx()
            .data(|data| data.get_temp::<bool>(keyboard_id()))
            .unwrap_or(false)
}

/// An accent ring around `rect` when the keyboard focused `response`. Enter and Space then
/// press it: egui clicks a focused control on either.
pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, corner: impl Into<CornerRadius>) {
    if focus_visible(ui, response) {
        let p = palette(ui.ctx());
        ui.painter().rect_stroke(
            rect.expand(1.0),
            corner,
            Stroke::new(2.0, p.accent),
            StrokeKind::Outside,
        );
    }
}

/// A key and value on one line, for detail panels.
pub fn fact(ui: &mut Ui, key: &str, value: &str) {
    let p = palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        cell(ui, key, 96.0, theme::body(size::SMALL), p.text3);
        ui.add(
            egui::Label::new(
                egui::RichText::new(value)
                    .font(theme::body(size::SMALL + 0.5))
                    .color(p.text),
            )
            .wrap(),
        );
    });
}

/// A text box in a raised well.
pub fn text_box(ui: &mut Ui, text: &mut String, hint: &str, rows: usize) -> Response {
    let p = palette(ui.ctx());
    let shown = Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(radius::CONTROL)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .hint_text(egui::RichText::new(hint).color(p.text3))
                    .frame(Frame::NONE)
                    .desired_rows(rows)
                    .desired_width(f32::INFINITY)
                    .font(theme::body(size::BODY)),
            )
        });
    if shown.inner.has_focus() {
        ui.painter().rect_stroke(
            shown.response.rect,
            radius::CONTROL,
            Stroke::new(1.5, p.accent),
            StrokeKind::Inside,
        );
    }
    shown.inner
}

/// Paints a rounded fill behind `rect` in the palette's surface colour.
pub fn surface(ui: &Ui, rect: Rect, corner: impl Into<CornerRadius>) {
    let p: Palette = palette(ui.ctx());
    ui.painter().rect(
        rect,
        corner,
        p.surface,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
}

/// One line of text cut with an ellipsis to `max_width`.
pub fn truncated(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

/// Paints [`truncated`] text from `top_left`.
pub fn paint_truncated(
    painter: &egui::Painter,
    top_left: egui::Pos2,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) {
    painter.galley(
        top_left,
        truncated(painter, text, font, color, max_width),
        color,
    );
}

/// Paints [`truncated`] text centred vertically on `left_center`.
pub fn paint_truncated_centered(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) {
    let galley = truncated(painter, text, font, color, max_width);
    let top_left = left_center - vec2(0.0, galley.size().y / 2.0);
    painter.galley(top_left, galley, color);
}

/// `text` cut in the middle until `fits` accepts it, keeping what follows the last `/` (a file
/// name) whole while it fits: `engine/games/…/actors/a.ron`. A name too long on its own keeps
/// its start and its last few characters, so the extension stays.
pub fn middle_cut(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let name_at = text.rfind('/').map_or(0, |at| text[..at].chars().count());
    let tail: String = chars[name_at..].iter().collect();
    let cut = |head: usize| -> String {
        let mut out: String = chars[..head].iter().collect();
        out.push('…');
        out.push_str(&tail);
        out
    };
    // The whole name, and as much of the folder as fits before it.
    if name_at > 0 && fits(&cut(0)) {
        return cut(largest(name_at, |head| fits(&cut(head))));
    }
    // The name alone is too long: keep its start and its last few characters.
    let name_start = if name_at > 0 { name_at + 1 } else { 0 };
    let name: Vec<char> = chars[name_start..].to_vec();
    let end: String = name[name.len().saturating_sub(8)..].iter().collect();
    let start = |count: usize| -> String {
        let mut out: String = name[..count].iter().collect();
        out.push('…');
        out.push_str(&end);
        out
    };
    let room = name.len().saturating_sub(end.chars().count());
    let kept = largest(room, |count| fits(&start(count)));
    if fits(&start(kept)) {
        start(kept)
    } else {
        // Narrower than the extension: plain end truncation.
        let count = largest(name.len(), |count| {
            let mut out: String = name[..count].iter().collect();
            out.push('…');
            fits(&out)
        });
        let mut out: String = name[..count].iter().collect();
        out.push('…');
        out
    }
}

/// The largest `n` in `0..=max` that `fits`, assuming it holds for every smaller `n`. 0 when
/// none does.
fn largest(max: usize, fits: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, max);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if fits(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

/// One line of a path cut in the middle to `max_width`, so the file name stays readable.
pub fn path_galley(
    painter: &egui::Painter,
    path: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let width = |text: &str| {
        painter
            .layout_no_wrap(text.to_string(), font.clone(), color)
            .size()
            .x
    };
    let text = middle_cut(path, |text| width(text) <= max_width);
    painter.layout_no_wrap(text, font, color)
}

/// Paints [`path_galley`] centred vertically on `left_center`.
pub fn paint_path(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    path: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) {
    let galley = path_galley(painter, path, font, color, max_width);
    let top_left = left_center - vec2(0.0, galley.size().y / 2.0);
    painter.galley(top_left, galley, color);
}

/// "3 min ago" for a Unix time in milliseconds.
pub fn ago(at_ms: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);
    let seconds = now.saturating_sub(at_ms) / 1000;
    match seconds {
        0..=44 => "just now".to_string(),
        45..=5399 => format!("{} min ago", (seconds + 30) / 60),
        5400..=129_599 => format!("{} h ago", (seconds + 1800) / 3600),
        _ => format!("{} d ago", (seconds + 43_200) / 86_400),
    }
}

/// "12.4 KB" for a byte count.
pub fn bytes(count: u64) -> String {
    match count {
        0..=999 => format!("{count} B"),
        1000..=999_999 => format!("{:.1} KB", count as f64 / 1e3),
        _ => format!("{:.1} MB", count as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_sizes_read_like_people_write_them() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert_eq!(ago(now), "just now");
        assert_eq!(ago(now - 3 * 60_000), "3 min ago");
        assert_eq!(ago(now - 5 * 3_600_000), "5 h ago");
        assert_eq!(ago(now - 2 * 86_400_000), "2 d ago");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(12_400), "12.4 KB");
        assert_eq!(bytes(3_200_000), "3.2 MB");
    }

    #[test]
    fn paths_lose_their_middle_and_keep_the_file_name() {
        let fits = |max: usize| move |text: &str| text.chars().count() <= max;
        let path = "engine/games/sky-pool-drop/World/cells/actors/021662d6.ron";
        assert_eq!(middle_cut(path, fits(200)), path);
        let cut = middle_cut(path, fits(30));
        assert!(cut.ends_with("/021662d6.ron"), "{cut}");
        assert!(cut.starts_with("engine/"), "{cut}");
        assert!(cut.contains('…') && cut.chars().count() <= 30, "{cut}");
        let tight = middle_cut(path, fits(12));
        assert_eq!(tight, "021…62d6.ron");
        assert!(tight.chars().count() <= 12, "{tight}");
        let narrow = middle_cut(path, fits(4));
        assert!(narrow.chars().count() <= 4, "{narrow}");
        assert_eq!(
            middle_cut("no-folder-name.png", fits(12)).chars().count(),
            12
        );
    }
}
