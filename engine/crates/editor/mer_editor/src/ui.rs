use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, Frame, Layout, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, Vec2,
};

use mer_agents::{IntentKind, StubTurn};

use crate::shell::{SidebarItem, ViewTab, CHANGES_EMPTY, LOCAL_USER, WORLD_EMPTY};
use crate::studio::{LogLine, Studio};
use crate::theme::{
    caption, content_rect, empty_state, inset_rect, paint_round, row, ACCENT, BORDER,
    BORDER_STRONG, CANVAS, CONTENT, FOCUS, MUTED, ON_PRIMARY, PAD, PRIMARY, PRIMARY_HOVER, RADIUS,
    RAIL_W, RAISED, ROW_H, SIDEBAR_W, SURFACE, TEXT,
};

pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    apply_theme(&ctx);
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && studio.map_open {
        studio.close_map();
    }
    // Consume the chords so a focused prompt does not insert the letter.
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::B)) {
        studio.toggle_sidebar();
    }
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::J)) {
        studio.open_view(ViewTab::Log);
    }

    egui::Panel::top("toolbar")
        .exact_size(48.0)
        .frame(bar_frame())
        .show(ui, |ui| {
            toolbar(ui, studio);
        });

    egui::Panel::bottom("status")
        .exact_size(32.0)
        .frame(bar_frame())
        .show(ui, |ui| {
            status_bar(ui, studio);
        });

    let side_w = if studio.sidebar_tucked {
        RAIL_W
    } else {
        SIDEBAR_W
    };
    egui::Panel::left("sidebar")
        .exact_size(side_w)
        .resizable(false)
        .frame(pane_frame())
        .show(ui, |ui| {
            sidebar(ui, studio);
        });

    egui::Panel::left("thread")
        .exact_size(420.0)
        .resizable(false)
        .frame(pane_frame())
        .show(ui, |ui| {
            thread_pane(ui, studio);
        });

    egui::CentralPanel::default()
        .frame(pane_frame())
        .show(ui, |ui| {
            view_pane(ui, studio);
        });
}

fn toolbar(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = PAD;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(PAD);
        if panel_button(ui, "Toggle sidebar (Ctrl+B)", false).clicked() {
            studio.toggle_sidebar();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = PAD;
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(PAD);
            let play = if studio.pie.running { "Stop" } else { "Play" };
            if mode_button(ui, play, studio.pie.running)
                .on_hover_text("Play")
                .clicked()
            {
                if studio.pie.running {
                    studio.pie.stop();
                } else {
                    studio.pie.start();
                }
            }
            if mode_button(ui, "Engine", studio.map_open)
                .on_hover_text("Module map")
                .clicked()
            {
                studio.open_view(ViewTab::Engine);
            }
        });
    });
}

fn status_bar(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = PAD;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(CONTENT);
        let side = if studio.sidebar_tucked {
            "tucked"
        } else {
            "open"
        };
        ui.label(
            RichText::new(format!(
                "Ready  ·  kernel {} tick  ·  sidebar {side}  ·  stub, no network",
                studio.kernel_ticks
            ))
            .color(MUTED)
            .size(12.0),
        );
        let issues = format!("{} issues", studio.issue_count());
        if mode_button(ui, &issues, false)
            .on_hover_text("Open issues")
            .clicked()
        {
            studio.open_view(ViewTab::Issues);
        }
    });
}

fn bar_frame() -> Frame {
    Frame::new().fill(SURFACE).inner_margin(0)
}

fn pane_frame() -> Frame {
    Frame::new().fill(SURFACE).inner_margin(0)
}

fn apply_theme(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        *visuals = egui::Visuals::dark();
        visuals.window_fill = SURFACE;
        visuals.panel_fill = SURFACE;
        visuals.extreme_bg_color = CANVAS;
        visuals.faint_bg_color = CANVAS;
        visuals.code_bg_color = CANVAS;
        visuals.window_stroke = Stroke::new(1.0, BORDER);
        visuals.window_corner_radius = CornerRadius::same(8);
        visuals.menu_corner_radius = CornerRadius::same(6);
        let widget_radius = CornerRadius::same(6);
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = widget_radius;
            widget.bg_stroke = Stroke::new(1.0, BORDER);
            widget.fg_stroke.color = TEXT;
        }
        visuals.widgets.noninteractive.bg_fill = SURFACE;
        visuals.widgets.noninteractive.fg_stroke.color = MUTED;
        visuals.widgets.inactive.bg_fill = CANVAS;
        visuals.widgets.inactive.fg_stroke.color = TEXT;
        visuals.widgets.hovered.bg_fill = RAISED;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        visuals.widgets.active.bg_fill = RAISED;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        visuals.widgets.open.bg_fill = RAISED;
        visuals.selection.bg_fill = RAISED;
        visuals.selection.stroke = Stroke::new(1.0, BORDER_STRONG);
        visuals.hyperlink_color = TEXT;
        visuals.override_text_color = Some(TEXT);
        style.spacing.item_spacing = vec2(PAD, PAD);
        style.spacing.button_padding = vec2(12.0, PAD);
        style.spacing.interact_size = vec2(ROW_H, ROW_H);
        style.spacing.indent = CONTENT;
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(16.0));
    });
}

fn mode_button(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = RichText::new(label)
        .size(14.0)
        .color(if on { TEXT } else { MUTED });
    let fill = if on { RAISED } else { SURFACE };
    let stroke = Stroke::new(1.0, if on { BORDER_STRONG } else { BORDER });
    ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(stroke)
            .min_size(vec2(64.0, ROW_H))
            .corner_radius(RADIUS as u8),
    )
}

fn hairline(ui: &mut egui::Ui) {
    let y = ui.cursor().top();
    let clip = ui.clip_rect();
    ui.painter()
        .hline(clip.x_range(), y, Stroke::new(1.0, BORDER));
    ui.add_space(1.0);
}

fn panel_button(ui: &mut egui::Ui, tip: &str, bar_on_right: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ROW_H, ROW_H), Sense::click());
    paint_menu_state(ui, rect, &response, false);
    let color = if response.hovered() || response.has_focus() {
        TEXT
    } else {
        MUTED
    };
    paint_panel_glyph(ui, rect, color, bar_on_right);
    response.on_hover_text(tip)
}

fn paint_panel_glyph(ui: &egui::Ui, rect: Rect, color: Color32, bar_on_right: bool) {
    let icon = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
    ui.painter()
        .rect_stroke(icon, 2.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
    let x = if bar_on_right {
        icon.right() - 4.0
    } else {
        icon.left() + 4.0
    };
    ui.painter()
        .vline(x, icon.y_range().shrink(3.0), Stroke::new(1.0, color));
}

fn paint_menu_state(ui: &egui::Ui, rect: Rect, response: &egui::Response, active: bool) {
    let fill = if active || response.hovered() {
        ACCENT
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if response.has_focus() {
        Stroke::new(2.0, FOCUS)
    } else {
        Stroke::NONE
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        paint_round(ui, rect, fill, stroke);
    }
}

fn sidebar(ui: &mut egui::Ui, studio: &mut Studio) {
    let full = ui.available_rect_before_wrap();
    let footer_h = PAD * 2.0 + ROW_H * 2.0 + 2.0;
    let footer_outer = Rect::from_min_max(
        pos2(full.left(), (full.bottom() - footer_h).max(full.top())),
        full.right_bottom(),
    );
    let body_outer = Rect::from_min_max(full.min, pos2(full.right(), footer_outer.top()));
    let body = inset_rect(body_outer, PAD);
    let footer = inset_rect(footer_outer, PAD);
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(ui.max_rect());
        ui.spacing_mut().item_spacing.y = 2.0;
        let tucked = studio.sidebar_tucked;
        for (index, group) in Studio::sidebar_groups().iter().enumerate() {
            if let Some(heading) = group.heading {
                if tucked {
                    if index > 0 {
                        ui.add_space(8.0);
                    }
                } else {
                    sidebar_heading(ui, heading);
                }
            }
            for entry in group.entries {
                let on = entry
                    .item
                    .is_some_and(|item| studio.sidebar_focus == Some(item));
                if nav_row(ui, entry.label, entry.item, on, tucked).clicked() {
                    if let Some(item) = entry.item {
                        studio.activate_sidebar(item);
                    } else {
                        studio.new_chat();
                    }
                }
            }
        }
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(footer), |ui| {
        ui.set_clip_rect(ui.max_rect());
        ui.spacing_mut().item_spacing.y = 2.0;
        project_row(ui, studio);
        user_row(ui, studio);
    });
}

fn sidebar_heading(ui: &mut egui::Ui, label: &str) {
    ui.add_space(12.0);
    let width = ui.available_width().max(ROW_H);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 2.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.0),
        MUTED,
    );
}

fn nav_row(
    ui: &mut egui::Ui,
    label: &str,
    item: Option<SidebarItem>,
    on: bool,
    tucked: bool,
) -> egui::Response {
    let width = if tucked {
        ROW_H
    } else {
        ui.available_width().max(ROW_H)
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    paint_menu_state(ui, rect, &response, on);
    let color = if on || response.hovered() || response.has_focus() {
        TEXT
    } else {
        MUTED
    };
    let icon_at = if tucked {
        rect.center()
    } else {
        pos2(rect.left() + 10.0, rect.center().y)
    };
    paint_nav_icon(ui, icon_at, item, color);
    if !tucked {
        ui.painter().text(
            pos2(rect.left() + 26.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.0),
            color,
        );
    }
    response.on_hover_text(label)
}

fn project_row(ui: &mut egui::Ui, studio: &mut Studio) {
    let tucked = studio.sidebar_tucked;
    let name = studio.project_name().to_string();
    let letter: String = name.chars().take(1).collect();
    let width = if tucked {
        ROW_H
    } else {
        ui.available_width().max(ROW_H)
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    paint_menu_state(ui, rect, &response, open);
    let mark_at = if tucked {
        rect.center()
    } else {
        pos2(rect.left() + 10.0, rect.center().y)
    };
    paint_project_mark(ui, mark_at, &letter);
    if !tucked {
        ui.painter().text(
            pos2(rect.left() + 26.0, rect.center().y),
            Align2::LEFT_CENTER,
            &name,
            egui::FontId::proportional(14.0),
            TEXT,
        );
        paint_chevron(ui, pos2(rect.right() - 10.0, rect.center().y), MUTED);
    }
    let response = response.on_hover_text(&name);
    // Open above the footer. The default menu opens downward and slides under the window.
    egui::Popup::menu(&response)
        .align(egui::RectAlign::TOP_START)
        .width(response.rect.width())
        .show(|ui| {
            for index in 0..studio.launcher.projects.len() {
                let project = studio.launcher.projects[index].clone();
                let selected = studio.launcher.selected == Some(index);
                if ui.selectable_label(selected, project).clicked() {
                    studio.launcher.select(index);
                }
            }
        });
}

fn user_row(ui: &mut egui::Ui, studio: &mut Studio) {
    let tucked = studio.sidebar_tucked;
    let width = if tucked {
        ROW_H
    } else {
        ui.available_width().max(ROW_H)
    };
    let sense = if tucked {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), sense);
    let gear = Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(22.0, 22.0));
    let gear_response = if tucked {
        None
    } else {
        Some(ui.interact(gear, ui.id().with("local-user-gear"), Sense::click()))
    };
    let hot = response.hovered()
        || response.has_focus()
        || gear_response.as_ref().is_some_and(|gear| gear.hovered());
    paint_menu_state(ui, rect, &response, hot);
    let avatar_at = if tucked {
        rect.center()
    } else {
        pos2(rect.left() + 10.0, rect.center().y)
    };
    paint_avatar(ui, avatar_at);
    if tucked {
        if response.on_hover_text(LOCAL_USER).clicked() {
            studio.activate_sidebar(SidebarItem::GameSettings);
        }
        return;
    }
    ui.painter().text(
        pos2(rect.left() + 26.0, rect.center().y),
        Align2::LEFT_CENTER,
        LOCAL_USER,
        egui::FontId::proportional(14.0),
        TEXT,
    );
    if let Some(gear_response) = gear_response {
        let gear_color = if gear_response.hovered() || gear_response.has_focus() {
            TEXT
        } else {
            MUTED
        };
        paint_gear(ui, gear.center(), gear_color);
        if gear_response.on_hover_text("Game Settings").clicked() {
            studio.activate_sidebar(SidebarItem::GameSettings);
        }
    }
}

fn paint_nav_icon(ui: &egui::Ui, center: Pos2, item: Option<SidebarItem>, color: Color32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.25, color);
    match item {
        None => {
            painter.hline((center.x - 5.0)..=(center.x + 5.0), center.y, stroke);
            painter.vline(center.x, (center.y - 5.0)..=(center.y + 5.0), stroke);
        }
        Some(SidebarItem::Search) => {
            let lens = pos2(center.x - 1.5, center.y - 1.5);
            painter.circle_stroke(lens, 3.6, stroke);
            painter.line_segment(
                [
                    pos2(lens.x + 2.6, lens.y + 2.6),
                    pos2(center.x + 5.5, center.y + 5.5),
                ],
                stroke,
            );
        }
        Some(SidebarItem::GameSettings) => {
            for (index, knob) in [0.28_f32, 0.68, 0.44].into_iter().enumerate() {
                let y = center.y - 5.0 + index as f32 * 5.0;
                painter.hline((center.x - 6.0)..=(center.x + 6.0), y, stroke);
                painter.circle_filled(pos2(center.x - 6.0 + knob * 12.0, y), 1.7, color);
            }
        }
        Some(SidebarItem::Wiki) => {
            let page = Rect::from_center_size(center, vec2(9.0, 12.0));
            painter.rect_stroke(page, 1.0, stroke, egui::StrokeKind::Inside);
            let fold = page.right() - 3.0;
            painter.line_segment(
                [pos2(fold, page.top()), pos2(page.right(), page.top() + 3.0)],
                stroke,
            );
            painter.hline(
                (page.left() + 2.0)..=(page.right() - 2.0),
                center.y - 1.0,
                stroke,
            );
            painter.hline(
                (page.left() + 2.0)..=(page.right() - 4.0),
                center.y + 2.5,
                stroke,
            );
        }
        Some(SidebarItem::World) => {
            painter.circle_stroke(center, 5.5, stroke);
            painter.hline((center.x - 5.2)..=(center.x + 5.2), center.y, stroke);
            painter.vline(center.x, (center.y - 5.2)..=(center.y + 5.2), stroke);
        }
        Some(SidebarItem::Content) => {
            let body = Rect::from_min_max(
                pos2(center.x - 6.5, center.y - 2.5),
                pos2(center.x + 6.5, center.y + 6.0),
            );
            painter.rect_stroke(body, 1.0, stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [
                    pos2(body.left(), body.top()),
                    pos2(body.left() + 3.5, body.top() - 3.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(body.left() + 3.5, body.top() - 3.0),
                    pos2(body.left() + 7.0, body.top() - 3.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(body.left() + 7.0, body.top() - 3.0),
                    pos2(body.left() + 7.0, body.top()),
                ],
                stroke,
            );
        }
        Some(SidebarItem::Changes) => {
            for (index, right_inset) in [0.0_f32, 4.0, 2.0].into_iter().enumerate() {
                let y = center.y - 5.0 + index as f32 * 5.0;
                painter.hline((center.x - 6.0)..=(center.x + 6.0 - right_inset), y, stroke);
            }
        }
    }
}

fn paint_project_mark(ui: &egui::Ui, center: Pos2, letter: &str) {
    let rect = Rect::from_center_size(center, vec2(16.0, 16.0));
    ui.painter().rect_filled(rect, 4.0, RAISED);
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(11.0),
        TEXT,
    );
}

fn paint_avatar(ui: &egui::Ui, center: Pos2) {
    ui.painter().circle_filled(center, 8.0, RAISED);
    let letter: String = LOCAL_USER.chars().take(1).collect();
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(11.0),
        TEXT,
    );
}

fn paint_chevron(ui: &egui::Ui, center: Pos2, color: Color32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.25, color);
    painter.line_segment(
        [
            pos2(center.x - 4.0, center.y - 2.0),
            pos2(center.x, center.y + 2.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x, center.y + 2.0),
            pos2(center.x + 4.0, center.y - 2.0),
        ],
        stroke,
    );
}

fn paint_gear(ui: &egui::Ui, center: Pos2, color: Color32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.15, color);
    painter.circle_stroke(center, 3.1, stroke);
    for index in 0..6 {
        let angle = index as f32 * std::f32::consts::TAU / 6.0;
        painter.line_segment(
            [
                pos2(center.x + angle.cos() * 4.3, center.y + angle.sin() * 4.3),
                pos2(center.x + angle.cos() * 6.2, center.y + angle.sin() * 6.2),
            ],
            stroke,
        );
    }
}

fn thread_pane(ui: &mut egui::Ui, studio: &mut Studio) {
    if !studio.threads.is_empty() {
        let titles: Vec<String> = studio
            .threads
            .iter()
            .map(|thread| thread.title.clone())
            .collect();
        let active = studio.active_thread;
        if let Some(index) = tab_strip(ui, "thread-tabs", &titles, active) {
            studio.select_thread(index);
        }
    }
    let full = ui.available_rect_before_wrap();
    let dock_h = 168.0;
    let split = (full.bottom() - dock_h).max(full.top() + 48.0);
    let body = Rect::from_min_max(
        pos2(full.left() + CONTENT, full.top()),
        pos2(full.right() - CONTENT, split),
    );
    let dock = Rect::from_min_max(pos2(full.left(), split), full.right_bottom());
    let messages: Vec<(bool, String)> = studio
        .active_messages()
        .iter()
        .map(|message| (message.person, message.text.clone()))
        .collect();
    let show_card = thread_has_latest(studio);
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if messages.is_empty() {
                    empty_state(
                        ui,
                        "No chat yet",
                        "New Chat starts a thread. The tab takes its name from the conversation.",
                    );
                    return;
                }
                for (person, text) in &messages {
                    log_block(ui, if *person { "You" } else { "Agent" }, text);
                    ui.add_space(12.0);
                }
                if show_card {
                    if let Some(turn) = &studio.latest {
                        ui.add_space(4.0);
                        turn_card(ui, turn);
                    }
                }
            });
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(dock), |ui| {
        composer(ui, studio);
    });
}

fn thread_has_latest(studio: &Studio) -> bool {
    let Some(turn) = &studio.latest else {
        return false;
    };
    studio
        .active_messages()
        .iter()
        .rev()
        .any(|message| message.person && message.text == turn.intake.prompt)
}

fn composer(ui: &mut egui::Ui, studio: &mut Studio) {
    hairline(ui);
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(CONTENT);
        ui.vertical(|ui| {
            let inner = (ui.available_width() - CONTENT).max(40.0);
            ui.set_width(inner);
            Frame::new()
                .fill(CANVAS)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(RADIUS as u8)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if mode_button(ui, "Ask", studio.kind == IntentKind::Ask).clicked() {
                            studio.kind = IntentKind::Ask;
                        }
                        if mode_button(ui, "Task", studio.kind == IntentKind::Task).clicked() {
                            studio.kind = IntentKind::Task;
                        }
                    });
                    ui.add_space(8.0);
                    let hint = match studio.kind {
                        IntentKind::Ask => "Ask about the studio",
                        IntentKind::Task => "Describe the change",
                    };
                    let response = ui.add(
                        egui::TextEdit::multiline(&mut studio.draft)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY)
                            .desired_rows(2)
                            .frame(Frame::NONE)
                            .margin(egui::Margin::same(0)),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Local only. No model, no network.")
                                .size(12.0)
                                .color(MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let ready = !studio.draft.trim().is_empty();
                            let clicked = primary_button(ui, "Send", ready).clicked();
                            let enter = response.has_focus()
                                && ui.input(|input| {
                                    input.key_pressed(egui::Key::Enter) && !input.modifiers.shift
                                });
                            if clicked || enter {
                                while studio.draft.ends_with('\n') {
                                    studio.draft.pop();
                                }
                                studio.submit();
                            }
                        });
                    });
                });
        });
    });
}

fn view_pane(ui: &mut egui::Ui, studio: &mut Studio) {
    let titles = studio.view_titles();
    let active = studio.active_view;
    if let Some(index) = tab_strip(ui, "view-tabs", &titles, Some(active)) {
        studio.select_view(index);
    }
    let tab = studio.active_view().cloned();
    let area = content_rect(ui);
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| match tab {
        Some(ViewTab::Box) => box_view(ui, studio),
        Some(ViewTab::Engine) => engine_view(ui, studio),
        Some(ViewTab::Search) => search_view(ui, studio),
        Some(ViewTab::GameSettings) => settings_view(ui, studio),
        Some(ViewTab::Wiki) => wiki_tree(ui, studio),
        Some(ViewTab::WikiPage(path)) => wiki_page(ui, studio, &path),
        Some(ViewTab::World) => world_view(ui, studio),
        Some(ViewTab::Content) => content_view(ui, studio),
        Some(ViewTab::Changes) => changes_view(ui, studio),
        Some(ViewTab::Issues) => issues_view(ui),
        Some(ViewTab::Log) => log_view(ui, studio),
        None => {}
    });
}

fn tab_strip(
    ui: &mut egui::Ui,
    salt: &str,
    labels: &[String],
    active: Option<usize>,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let mut clicked = None;
    let saved_y = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), PAD + ROW_H + PAD),
        Sense::hover(),
    );
    let row = Rect::from_min_max(
        pos2(rect.left() + PAD, rect.top() + PAD),
        pos2(rect.right() - PAD, rect.bottom() - PAD),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center)),
    );
    ScrollArea::horizontal()
        .id_salt(salt)
        .auto_shrink([false, true])
        .show(&mut row_ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (index, label) in labels.iter().enumerate() {
                    if tab_chip(ui, label, active == Some(index)).clicked() {
                        clicked = Some(index);
                    }
                }
            });
        });
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, BORDER));
    ui.spacing_mut().item_spacing.y = saved_y;
    clicked
}

fn tab_chip(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = RichText::new(label)
        .size(13.0)
        .color(if on { TEXT } else { MUTED });
    ui.add(
        egui::Button::new(text)
            .fill(if on { RAISED } else { SURFACE })
            .stroke(Stroke::new(1.0, if on { BORDER_STRONG } else { BORDER }))
            .min_size(vec2(0.0, ROW_H))
            .corner_radius(RADIUS as u8),
    )
}

fn box_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ensure_mesh_texture(ui.ctx(), studio);
    let drag = mesh_view_image(ui, studio);
    if drag.camera.x != 0.0 || drag.camera.y != 0.0 {
        studio.orbit_view(drag.camera.x, drag.camera.y);
    }
    if drag.light.x != 0.0 {
        studio.move_view_light(drag.light.x);
    }
    ui.label(
        RichText::new(studio.inspector.selection_label())
            .size(12.0)
            .color(MUTED),
    );
}

fn engine_view(ui: &mut egui::Ui, studio: &mut Studio) {
    let full = ui.available_rect_before_wrap();
    let detail_w = if studio.selected_module.is_some() {
        300.0
    } else {
        0.0
    };
    let map_rect = Rect::from_min_max(
        full.left_top(),
        pos2((full.right() - detail_w).max(full.left()), full.bottom()),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(map_rect), |ui| {
        crate::map_view::map_view(ui, studio);
    });
    if detail_w > 0.0 {
        let detail_rect = Rect::from_min_max(
            pos2(full.right() - detail_w, full.top()),
            full.right_bottom(),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(detail_rect), |ui| {
            crate::map_view::detail(ui, studio);
        });
    }
}

fn search_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.label(
        RichText::new("Threads, wiki headings, content, and world entries.")
            .size(12.0)
            .color(MUTED),
    );
    ui.add_space(8.0);
    ui.add(
        egui::TextEdit::singleline(&mut studio.search_query)
            .hint_text("Search")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(8.0);
    let query = studio.search_query.clone();
    let hits = studio.search(&query);
    if query.trim().is_empty() {
        return;
    }
    if hits.is_empty() {
        empty_state(
            ui,
            "No matches",
            "Try a thread, a heading, or a content path.",
        );
        return;
    }
    let mut chosen = None;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, hit) in hits.iter().enumerate() {
                if ui.selectable_label(false, hit.label()).clicked() {
                    chosen = Some(index);
                }
            }
        });
    if let Some(index) = chosen {
        if let Some(hit) = hits.get(index) {
            studio.open_hit(hit);
        }
    }
}

fn settings_view(ui: &mut egui::Ui, studio: &Studio) {
    let display = format!("{}×{}", studio.settings.width, studio.settings.height);
    let fullscreen = if studio.settings.fullscreen {
        "On"
    } else {
        "Off"
    };
    let volume = studio.settings.volume.to_string();
    row(ui, "Pin", &studio.settings.pin);
    ui.add_space(8.0);
    row(ui, "Display", &display);
    row(ui, "Fullscreen", fullscreen);
    ui.add_space(8.0);
    row(ui, "Volume", &volume);
    ui.add_space(8.0);
    row(ui, "Confirm", &studio.settings.confirm);
    row(ui, "Back", &studio.settings.back);
}

fn wiki_tree(ui: &mut egui::Ui, studio: &mut Studio) {
    let pages = studio.wiki_pages.clone();
    if pages.is_empty() {
        empty_state(
            ui,
            "Wiki is empty",
            "Markdown files in docs/game show up here.",
        );
        return;
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for page in &pages {
                if ui.selectable_label(false, &page.title).clicked() {
                    studio.open_wiki_file(&page.relative);
                }
            }
        });
}

fn wiki_page(ui: &mut egui::Ui, studio: &mut Studio, relative: &str) {
    if studio.wiki_open.as_deref() != Some(relative) {
        studio.load_wiki_file(relative);
    }
    ui.label(RichText::new(relative).size(12.0).color(MUTED));
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "Highlight a passage to quote it in a new thread. Nothing is sent to a model.",
        )
        .size(12.0)
        .color(MUTED),
    );
    ui.add_space(8.0);
    wiki_editor(ui, studio);
}

fn wiki_editor(ui: &mut egui::Ui, studio: &mut Studio) {
    let relative = studio.wiki_open.clone().unwrap_or_default();
    let mut text = studio.wiki_text.clone();
    Frame::new()
        .fill(CANVAS)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(RADIUS as u8)
        .inner_margin(12.0)
        .show(ui, |ui| {
            let output = egui::TextEdit::multiline(&mut text)
                .id_source(relative.clone())
                .desired_width(f32::INFINITY)
                .desired_rows(16)
                .frame(Frame::NONE)
                .margin(egui::Margin::same(0))
                .show(ui);
            let changed = output.response.changed();
            let quote_now = output.response.drag_stopped();
            let range = output.cursor_range;
            if changed {
                studio.set_wiki_text(text.clone());
            }
            if quote_now {
                if let Some(range) = range {
                    if !range.is_empty() {
                        let chars = range.as_sorted_char_range();
                        let quote = slice_chars(&text, chars.start.0, chars.end.0);
                        studio.quote_wiki_passage_once(
                            &relative,
                            chars.start.0,
                            chars.end.0,
                            &quote,
                        );
                    }
                }
            }
        });
}

fn slice_chars(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

fn world_view(ui: &mut egui::Ui, studio: &Studio) {
    if studio.world_entries.is_empty() {
        empty_state(
            ui,
            WORLD_EMPTY,
            "Places in the play space will be listed here.",
        );
        return;
    }
    for entry in &studio.world_entries {
        ui.label(RichText::new(entry).size(14.0).color(TEXT));
    }
}

fn content_view(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.label(
        RichText::new(format!("Template  {}", studio.content.template))
            .size(12.0)
            .color(MUTED),
    );
    ui.add_space(8.0);
    let paths = studio.content.paths.clone();
    let selected = studio.selected_content.clone();
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, path) in paths.iter().enumerate() {
                if ui
                    .selectable_label(selected.as_ref() == Some(path), path)
                    .clicked()
                {
                    studio.open_content(index);
                }
            }
            if studio.selected_content.as_deref() == Some("meshes/box.gltf") {
                if let Some(mesh) = &studio.content_mesh {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "{}  {} vertices  {} triangles",
                            mesh.name,
                            mesh.positions.len(),
                            mesh.triangle_count()
                        ))
                        .size(12.0)
                        .color(TEXT),
                    );
                }
            }
        });
}

fn changes_view(ui: &mut egui::Ui, studio: &Studio) {
    if studio.changes.is_empty() {
        empty_state(
            ui,
            CHANGES_EMPTY,
            "Rows from engine-improvements are listed here when they exist.",
        );
        return;
    }
    for change in &studio.changes {
        ui.label(
            RichText::new(format!("{}  {}", change.area, change.recommendation))
                .size(14.0)
                .color(TEXT),
        );
        ui.label(RichText::new(&change.why).size(12.0).color(MUTED));
        ui.add_space(8.0);
    }
}

fn issues_view(ui: &mut egui::Ui) {
    empty_state(
        ui,
        "No problems",
        "When a check fails, it is counted in the status bar.",
    );
}

fn log_view(ui: &mut egui::Ui, studio: &Studio) {
    if studio.log.is_empty() {
        empty_state(
            ui,
            "The log is empty",
            "Prompts and local replies are listed here.",
        );
        return;
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for line in &studio.log {
                match line {
                    LogLine::Person(text) => log_block(ui, "You", text),
                    LogLine::Agent(text) => log_block(ui, "Agent", text),
                }
                ui.add_space(12.0);
            }
        });
}

struct MeshDrags {
    camera: Vec2,
    light: Vec2,
}

fn mesh_view_image(ui: &mut egui::Ui, studio: &Studio) -> MeshDrags {
    let Some(handle) = &studio.mesh_texture else {
        return MeshDrags {
            camera: Vec2::ZERO,
            light: Vec2::ZERO,
        };
    };
    let (frame_w, frame_h) = studio
        .mesh_view
        .as_ref()
        .map(|frame| (frame.width as f32, frame.height as f32))
        .unwrap_or((1.0, 1.0));
    let width = ui.available_width();
    let height = (width * frame_h / frame_w).min(ui.available_height() * 0.62);
    let response = ui.add(
        egui::Image::new(handle)
            .fit_to_exact_size(vec2(width, height.max(32.0)))
            .corner_radius(RADIUS as u8)
            .sense(Sense::drag()),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::Grab);
    ui.add_space(8.0);
    let light = light_row(ui);
    ui.add_space(12.0);
    MeshDrags {
        camera: view_drag_delta(ui, &response),
        light: view_drag_delta(ui, &light),
    }
}

fn light_row(ui: &mut egui::Ui) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::drag());
    let swatch = Rect::from_center_size(pos2(rect.left() + 6.0, rect.center().y), vec2(8.0, 8.0));
    ui.painter()
        .rect_filled(swatch, 2.0, Color32::from_rgb(236, 186, 96));
    ui.painter().text(
        pos2(rect.left() + 18.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Light",
        egui::FontId::proportional(12.0),
        MUTED,
    );
    response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
}

/// Motion since the last frame while this view is orbiting.
///
/// A release can land in the same frame as the last motion. `drag_delta`
/// is empty on that frame, so the release still counts the pointer motion.
fn view_drag_delta(ui: &egui::Ui, response: &egui::Response) -> Vec2 {
    if response.dragged() {
        return response.drag_delta();
    }
    if response.drag_stopped() {
        return ui.input(|input| input.pointer.delta());
    }
    Vec2::ZERO
}

fn ensure_mesh_texture(ctx: &egui::Context, studio: &mut Studio) {
    if studio.mesh_texture.is_some() {
        return;
    }
    let Some(frame) = &studio.mesh_view else {
        return;
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [frame.width as usize, frame.height as usize],
        &frame.rgba,
    );
    studio.mesh_texture = Some(ctx.load_texture("mesh-view", image, egui::TextureOptions::NEAREST));
}

fn turn_card(ui: &mut egui::Ui, turn: &StubTurn) {
    caption(ui, "You");
    ui.label(
        RichText::new(turn.intake.prompt.as_str())
            .size(14.0)
            .color(TEXT),
    );
    ui.add_space(12.0);
    caption(ui, "Agent");
    ui.label(
        RichText::new("Recorded locally. Nothing was sent to a model.")
            .size(14.0)
            .color(TEXT),
    );
    ui.add_space(10.0);
    Frame::new()
        .fill(CANVAS)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(RADIUS as u8)
        .inner_margin(12.0)
        .show(ui, |ui| {
            scan_row(ui, "Plan", turn.plan.rationale.as_str());
            ui.add_space(8.0);
            scan_row(ui, "Sandbox", turn.sandbox.note.as_str());
            ui.add_space(8.0);
            scan_row(ui, "Approval", turn.approval.line.as_str());
        });
}

fn scan_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).size(12.0).color(MUTED));
    ui.label(RichText::new(value).size(14.0).color(TEXT));
}

fn primary_button(ui: &mut egui::Ui, label: &str, ready: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(84.0, 32.0), Sense::click());
    let fill = if !ready {
        RAISED
    } else if response.hovered() || response.has_focus() {
        PRIMARY_HOVER
    } else {
        PRIMARY
    };
    let fg = if ready { ON_PRIMARY } else { MUTED };
    let stroke = if response.has_focus() {
        Stroke::new(2.0, FOCUS)
    } else {
        Stroke::NONE
    };
    paint_round(ui, rect, fill, stroke);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(14.0),
        fg,
    );
    response.on_hover_text("Record a local stub reply")
}

fn log_block(ui: &mut egui::Ui, who: &str, text: &str) {
    ui.label(RichText::new(who).size(12.0).color(MUTED));
    ui.add_space(2.0);
    for line in text.lines() {
        if line.is_empty() {
            ui.add_space(6.0);
        } else {
            ui.label(RichText::new(line).size(14.0).color(TEXT));
        }
    }
}
