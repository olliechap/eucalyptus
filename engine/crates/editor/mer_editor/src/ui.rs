//! The window, composed from the Mira sidebar, buttons, and command dialog.
//! Chat fills the left panel only on a chat tab. The right panel stays closed
//! until that tab has one detail.

use egui::{pos2, vec2, Color32, Pos2, Rect, Sense, Stroke};

use crate::components::theme::MAIN;
use crate::components::{
    app_window, apply, book_open, boxes, chevron_down, chevron_left, chevron_right,
    command_overlay, dropdown, file_text, folder_icon, gear, globe, inbox, menu_action,
    menu_button, menu_item, menu_sub, menu_sub_button, menu_sub_muted, message, paint_close, panel,
    plus, resize_edge, scroll_x, search_icon, sidebar_content, sidebar_context, sidebar_footer,
    sidebar_group, sidebar_header, sidebar_menu, sidebar_rail, sidebar_regions, sidebar_separator,
    tip, Button, ButtonSize, ButtonVariant, CommandEvent, CommandRow, SidebarCtx,
};
use crate::settings_page::{self, visible};
use crate::shell::{SettingsSection, SidebarEntry, SidebarItem, ViewTab, WikiNode, SIDEBAR_GROUPS};
use crate::studio::Studio;

pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    apply(&ctx);
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    if escape && studio.search_open && !studio.map_open {
        studio.close_search();
    } else if escape && studio.map_open {
        studio.close_map();
    }
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::B)) {
        studio.toggle_sidebar();
    }
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
        studio.open_search();
    }
    let (tab, shift) = ctx.input_mut(|input| {
        let shift = input.modifiers.shift;
        let tab = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Tab);
        (tab, shift)
    });
    if tab && !studio.search_open {
        studio.cycle_tabs(if shift { -1 } else { 1 });
    }

    let tucked = studio.sidebar_tucked;
    let settings = matches!(studio.active_view(), Some(ViewTab::Settings));
    let (side_rect, main_rect) = sidebar_regions(ui, tucked);
    ui.painter().rect_filled(main_rect, 0.0, MAIN);
    let side_ctx = sidebar_context(tucked);
    ui.scope_builder(egui::UiBuilder::new().max_rect(side_rect), |ui| {
        ui.set_clip_rect(side_rect);
        side(ui, &side_ctx, studio, settings);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(main_rect), |ui| {
        ui.set_clip_rect(main_rect);
        inset(ui, studio, settings);
    });
    if sidebar_rail(ui, side_rect).clicked() {
        studio.toggle_sidebar();
    }
    if studio.search_open {
        command_bar(&ctx, studio);
    }
}

fn side(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio, settings: bool) {
    let full = ui.max_rect();
    // Header is `p-2` plus the icon-sm trigger (24). Footer is `p-2` plus a menu row (32).
    let header_h = 40.0;
    let footer_h = if ctx.collapsed { 80.0 } else { 48.0 };
    let header = Rect::from_min_size(full.min, vec2(full.width(), header_h));
    let foot = Rect::from_min_max(
        pos2(full.left(), full.bottom() - footer_h),
        full.right_bottom(),
    );
    let body = Rect::from_min_max(header.left_bottom(), pos2(full.right(), foot.top()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(header), |ui| {
        ui.set_clip_rect(header);
        sidebar_trigger(ui, studio);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(body);
        sidebar_content(ui, "sidebar", |ui| {
            if settings {
                settings_nav(ui, ctx, studio);
            } else {
                game_nav(ui, ctx, studio);
            }
        });
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
        ui.set_clip_rect(foot);
        project_footer(ui, ctx, studio);
    });
}

fn sidebar_trigger(ui: &mut egui::Ui, studio: &mut Studio) {
    sidebar_header(ui, |ui| {
        let response = Button::new("")
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::IconSm)
            .show_leading(ui, panel);
        if response.clicked() {
            studio.toggle_sidebar();
        }
        tip(response, "Sidebar");
    });
}

fn game_nav(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio) {
    for (group_index, group) in SIDEBAR_GROUPS.iter().enumerate() {
        sidebar_group(ui, |ui, _group| {
            if let Some(heading) = group.heading {
                group_label_row(ui, ctx, heading);
            }
            sidebar_menu(ui, |ui| {
                for entry in group.entries {
                    row(ui, ctx, studio, group_index, entry);
                }
            });
        });
        if group_index + 1 != SIDEBAR_GROUPS.len() {
            sidebar_separator(ui);
        }
    }
    chat_history(ui, ctx, studio);
}

fn group_label_row(ui: &mut egui::Ui, ctx: &SidebarCtx, text: &str) {
    crate::components::group_label(ui, ctx, text);
}

fn row(
    ui: &mut egui::Ui,
    ctx: &SidebarCtx,
    studio: &mut Studio,
    salt: usize,
    entry: &SidebarEntry,
) {
    let expanded = entry.disclosure && studio.nav == entry.item;
    let active = studio.nav == entry.item
        && entry.item != SidebarItem::Search
        && entry.item != SidebarItem::Chat;
    let hit = menu_button(
        ui,
        ctx,
        (salt, entry.label),
        entry.label,
        active,
        false,
        32.0,
        |ui, at, color, row_hot| {
            leading_icon(
                ui,
                at,
                color,
                entry.item,
                expanded,
                row_hot && !ctx.collapsed && entry.disclosure,
            )
        },
    );
    let wiki_ready = studio.wiki_root.is_dir();
    let action_enabled = entry.item != SidebarItem::Wiki || wiki_ready;
    let action = if entry.action {
        menu_action(
            ui,
            ctx,
            hit.rect,
            true,
            action_enabled,
            (salt, entry.label, "plus"),
            plus,
        )
    } else {
        None
    };
    if let Some(response) = action.as_ref() {
        if entry.item == SidebarItem::Wiki && !wiki_ready {
            tip(response.clone(), "This project has no wiki folder yet.");
        }
    }
    if action
        .as_ref()
        .is_some_and(|response| response.clicked() && action_enabled)
    {
        run_action(studio, entry.item);
    } else if hit.response.clicked() {
        if entry.item == SidebarItem::Search {
            studio.open_search();
        } else if entry.item == SidebarItem::Chat {
            studio.new_chat();
        } else {
            studio.enter(entry.item);
        }
    }
    if expanded {
        children(ui, ctx, studio, entry.item);
    }
}

fn leading_icon(
    ui: &egui::Ui,
    at: Pos2,
    color: Color32,
    item: SidebarItem,
    expanded: bool,
    show_chevron: bool,
) {
    match item {
        SidebarItem::Search => search_icon(ui, at, color),
        SidebarItem::Chat => plus(ui, at, color),
        SidebarItem::World => row_mark(ui, at, color, show_chevron, expanded, globe),
        SidebarItem::Interface => row_mark(ui, at, color, show_chevron, expanded, app_window),
        SidebarItem::Story => row_mark(ui, at, color, show_chevron, expanded, book_open),
        SidebarItem::Wiki => row_mark(ui, at, color, show_chevron, expanded, folder_icon),
        SidebarItem::Content => boxes(ui, at, color),
        SidebarItem::Changes => inbox(ui, at, color),
    }
}

fn row_mark(
    ui: &egui::Ui,
    at: Pos2,
    color: Color32,
    show_chevron: bool,
    expanded: bool,
    icon: fn(&egui::Ui, Pos2, Color32),
) {
    if show_chevron {
        if expanded {
            chevron_down(ui, at, color);
        } else {
            chevron_right(ui, at, color);
        }
    } else {
        icon(ui, at, color);
    }
}

fn run_action(studio: &mut Studio, item: SidebarItem) {
    match item {
        SidebarItem::Chat => {
            studio.new_chat();
        }
        SidebarItem::World => studio.add_place(),
        SidebarItem::Content => studio.add_asset(),
        SidebarItem::Interface => studio.add_screen(),
        SidebarItem::Story => studio.add_chapter(),
        SidebarItem::Wiki => {
            studio.add_wiki_file();
        }
        SidebarItem::Search | SidebarItem::Changes => {}
    }
}

/// Threads sit under Wiki, in their own group. They are not children of New Chat.
fn chat_history(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio) {
    if ctx.collapsed || studio.threads.is_empty() {
        return;
    }
    sidebar_separator(ui);
    let titles: Vec<String> = studio
        .threads
        .iter()
        .map(|thread| thread.title.clone())
        .collect();
    sidebar_group(ui, |ui, _| {
        group_label_row(ui, ctx, "Chats");
        sidebar_menu(ui, |ui| {
            for (index, title) in titles.iter().enumerate() {
                let on = studio.active_view() == Some(&ViewTab::Chat(index));
                let hit = menu_button(
                    ui,
                    ctx,
                    ("history", index),
                    title,
                    on,
                    false,
                    32.0,
                    |ui, at, color, _| message(ui, at, color),
                );
                if hit.response.clicked() {
                    studio.select_thread(index);
                    studio.open_view(ViewTab::Chat(index));
                }
            }
        });
    });
}

fn children(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio, item: SidebarItem) {
    menu_sub(ui, ctx, |ui| match item {
        SidebarItem::World => {
            let names: Vec<String> = studio
                .places
                .iter()
                .map(|place| place.name.clone())
                .collect();
            for (index, name) in names.iter().enumerate() {
                let on = studio.open_place == Some(index);
                if menu_sub_button(ui, ("place", index), name, on, globe).clicked() {
                    studio.select_place(index);
                }
            }
        }
        SidebarItem::Interface => {
            let names: Vec<String> = studio
                .screens
                .iter()
                .map(|screen| screen.name.clone())
                .collect();
            for (index, name) in names.iter().enumerate() {
                let on = studio.open_screen == Some(index);
                if menu_sub_button(ui, ("screen", index), name, on, app_window).clicked() {
                    studio.select_screen(index);
                }
            }
        }
        SidebarItem::Story => {
            let names: Vec<String> = studio
                .chapters
                .iter()
                .map(|chapter| chapter.name.clone())
                .collect();
            for (index, name) in names.iter().enumerate() {
                let on = studio.open_chapter == Some(index);
                if menu_sub_button(ui, ("chapter", index), name, on, book_open).clicked() {
                    studio.select_chapter(index);
                }
            }
        }
        SidebarItem::Wiki => {
            if studio.wiki_tree.is_empty() {
                menu_sub_muted(ui, "No files yet.");
            } else {
                let tree = studio.wiki_tree.clone();
                wiki_nodes(ui, ctx, studio, &tree);
            }
        }
        _ => {}
    });
}

fn wiki_nodes(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio, nodes: &[WikiNode]) {
    for node in nodes {
        if node.dir {
            let open = studio
                .wiki_open_dirs
                .iter()
                .any(|dir| dir == &node.relative);
            let name = node.name.clone();
            let relative = node.relative.clone();
            let hit = menu_button(
                ui,
                ctx,
                ("dir", relative.clone()),
                &name,
                false,
                false,
                56.0,
                |ui, at, color, _| {
                    if open {
                        chevron_down(ui, at, color);
                    } else {
                        chevron_right(ui, at, color);
                    }
                    folder_icon(ui, pos2(at.x + 24.0, at.y), color);
                },
            );
            if hit.response.clicked() {
                studio.toggle_wiki_dir(&relative);
                if !open {
                    studio.wiki_folder = relative.clone();
                }
            }
            if open {
                menu_sub(ui, ctx, |ui| wiki_nodes(ui, ctx, studio, &node.children));
            }
        } else {
            let on = studio.wiki_open.as_deref() == Some(node.relative.as_str());
            let name = node.name.clone();
            let relative = node.relative.clone();
            if menu_sub_button(ui, ("file", relative.clone()), &name, on, file_text).clicked() {
                studio.open_wiki_file(&relative);
            }
        }
    }
}

fn dot(ui: &egui::Ui, at: Pos2, color: Color32) {
    ui.painter().circle_filled(at, 2.0, color);
}

fn settings_nav(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio) {
    sidebar_menu(ui, |ui| {
        let back = menu_button(
            ui,
            ctx,
            "settings-back",
            "Back",
            false,
            false,
            32.0,
            |ui, at, color, _| chevron_left(ui, at, color),
        );
        if back.response.clicked() {
            leave_settings(studio);
        }
    });
    ui.add_space(8.0);
    sidebar_group(ui, |ui, _| {
        sidebar_input_row(ui, studio);
        ui.add_space(8.0);
        let visible = visible(studio);
        if visible
            .iter()
            .any(|section| SettingsSection::GAME.contains(section))
        {
            group_label_row(ui, ctx, "Game");
        }
        sidebar_menu(ui, |ui| {
            for section in visible
                .iter()
                .copied()
                .filter(|section| SettingsSection::GAME.contains(section))
            {
                section_row(ui, ctx, studio, section);
            }
        });
        if visible
            .iter()
            .any(|section| SettingsSection::APP.contains(section))
        {
            group_label_row(ui, ctx, "Eucalyptus");
        }
        sidebar_menu(ui, |ui| {
            for section in visible
                .iter()
                .copied()
                .filter(|section| SettingsSection::APP.contains(section))
            {
                section_row(ui, ctx, studio, section);
            }
        });
    });
}

fn sidebar_input_row(ui: &mut egui::Ui, studio: &mut Studio) {
    crate::components::sidebar_input(ui, &mut studio.settings_query, "Search settings");
}

fn section_row(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio, section: SettingsSection) {
    let on = studio.settings_section == section;
    let hit = menu_button(
        ui,
        ctx,
        ("settings", section.label()),
        section.label(),
        on,
        false,
        32.0,
        |ui, at, color, _| dot(ui, at, color),
    );
    if hit.response.clicked() {
        studio.settings_section = section;
        if section == SettingsSection::Engine {
            studio.map_open = true;
        } else {
            studio.map_open = false;
            studio.selected_module = None;
        }
    }
}

fn leave_settings(studio: &mut Studio) {
    if let Some(index) = studio
        .views
        .iter()
        .position(|view| matches!(view, ViewTab::Settings))
    {
        studio.close_view(index);
    }
}

fn project_footer(ui: &mut egui::Ui, ctx: &SidebarCtx, studio: &mut Studio) {
    sidebar_footer(ui, |ui| {
        if ctx.collapsed {
            let hit = menu_button(
                ui,
                ctx,
                "project",
                studio.project_name(),
                false,
                false,
                32.0,
                |ui, at, color, _| folder_icon(ui, at, color),
            );
            project_menu(&hit.response, studio);
            let gear_hit = Button::new("")
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::IconSm)
                .show_leading(ui, gear);
            if gear_hit.clicked() {
                studio.open_settings();
            }
            tip(gear_hit, "Settings");
            return;
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let name = studio.project_name().to_string();
            let width = (ui.available_width() - 28.0).max(32.0);
            ui.allocate_ui_with_layout(
                vec2(width, 32.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let hit = menu_button(
                        ui,
                        ctx,
                        "project",
                        &name,
                        false,
                        false,
                        32.0,
                        |ui, at, color, _| {
                            folder_icon(ui, at, color);
                        },
                    );
                    project_menu(&hit.response, studio);
                },
            );
            let gear_hit = Button::new("")
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::IconSm)
                .show_leading(ui, gear);
            if gear_hit.clicked() {
                studio.open_settings();
            }
            tip(gear_hit, "Settings");
        });
    });
}

fn project_menu(response: &egui::Response, studio: &mut Studio) {
    let mut chosen = None;
    let _ = dropdown(response, egui::RectAlign::TOP_START, 180.0, |ui| {
        let count = studio.launcher.projects.len();
        for index in 0..count {
            let label = studio.launcher.projects[index].name.clone();
            let on = studio.launcher.selected == Some(index);
            if menu_item(ui, &label, on).clicked() {
                chosen = Some(index);
            }
        }
    });
    if let Some(index) = chosen {
        studio.select(index);
    }
}

fn inset(ui: &mut egui::Ui, studio: &mut Studio, settings: bool) {
    let full = ui.max_rect();
    let detail = studio.detail_open();
    let max_w = (full.width() * 0.5).max(280.0);
    let right_w = if detail {
        studio.detail_width.clamp(280.0, max_w)
    } else {
        0.0
    };
    let main = Rect::from_min_max(full.min, pos2(full.right() - right_w, full.bottom()));
    let side = Rect::from_min_max(pos2(main.right(), full.top()), full.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| {
        ui.set_clip_rect(main);
        tab_strip(ui, studio);
        let body = ui.available_rect_before_wrap();
        ui.allocate_rect(body, Sense::hover());
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            if settings {
                settings_page::show(ui, studio);
            } else {
                crate::pages::show(ui, studio);
            }
        });
    });
    if detail {
        let response = resize_edge(ui, side.left(), side.y_range(), "detail");
        if response.dragged() {
            studio.detail_width =
                (studio.detail_width - response.drag_delta().x).clamp(280.0, max_w);
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(side), |ui| {
            ui.set_clip_rect(side);
            crate::pages::detail(ui, studio);
        });
    }
}

fn tab_strip(ui: &mut egui::Ui, studio: &mut Studio) {
    let titles = tab_titles(studio);
    let active = studio.active_view;
    let strip = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 36.0));
    ui.allocate_rect(strip, Sense::hover());
    ui.painter().hline(
        strip.x_range(),
        strip.bottom() - 0.5,
        Stroke::new(1.0, crate::frame::HAIRLINE),
    );
    let mut select = None;
    let mut close = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
        scroll_x(ui, "tabs", |ui| {
            ui.set_min_height(36.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                for (index, (title, icon)) in titles.iter().enumerate() {
                    let variant = if index == active {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    };
                    let label = ellipsize(ui, title, 10.0, 160.0);
                    let hit = Button::new(&label)
                        .variant(variant)
                        .size(ButtonSize::Xs)
                        .trail_on_hot(index != active)
                        .show_both(ui, *icon, paint_close);
                    if hit.trailing {
                        close = Some(index);
                    } else if hit.response.clicked() {
                        select = Some(index);
                    }
                }
            });
        });
    });
    if let Some(index) = close {
        studio.close_view(index);
    } else if let Some(index) = select {
        studio.select_view(index);
    }
}

fn tab_titles(studio: &Studio) -> Vec<(String, fn(&egui::Ui, Pos2, Color32))> {
    studio
        .views
        .iter()
        .map(|view| match view {
            ViewTab::Chat(index) => (
                studio
                    .threads
                    .get(*index)
                    .map(|thread| thread.title.clone())
                    .unwrap_or_else(|| "New chat".into()),
                message as fn(&egui::Ui, Pos2, Color32),
            ),
            ViewTab::World => (
                studio
                    .open_place
                    .and_then(|index| studio.places.get(index))
                    .map(|place| place.name.clone())
                    .unwrap_or_else(|| "World".into()),
                globe as fn(&egui::Ui, Pos2, Color32),
            ),
            ViewTab::Content => ("Content".into(), boxes as fn(&egui::Ui, Pos2, Color32)),
            ViewTab::Interface => (
                studio
                    .open_screen
                    .and_then(|index| studio.screens.get(index))
                    .map(|screen| screen.name.clone())
                    .unwrap_or_else(|| "Interface".into()),
                app_window as fn(&egui::Ui, Pos2, Color32),
            ),
            ViewTab::Story => (
                studio
                    .open_chapter
                    .and_then(|index| studio.chapters.get(index))
                    .map(|chapter| chapter.name.clone())
                    .unwrap_or_else(|| "Story".into()),
                book_open as fn(&egui::Ui, Pos2, Color32),
            ),
            ViewTab::Changes => ("Changes".into(), inbox as fn(&egui::Ui, Pos2, Color32)),
            ViewTab::WikiPage(relative) => (
                relative
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(relative)
                    .to_string(),
                file_text as fn(&egui::Ui, Pos2, Color32),
            ),
            ViewTab::Settings => ("Settings".into(), gear as fn(&egui::Ui, Pos2, Color32)),
        })
        .collect()
}

fn ellipsize(ui: &egui::Ui, text: &str, size: f32, max: f32) -> String {
    let width = |value: &str| {
        ui.painter()
            .layout_no_wrap(
                value.to_owned(),
                egui::FontId::proportional(size),
                Color32::WHITE,
            )
            .size()
            .x
    };
    if width(text) <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().collect();
    while cut.chars().count() > 1 && width(&format!("{cut}…")) > max {
        cut.pop();
    }
    format!("{cut}…")
}

fn command_bar(ctx: &egui::Context, studio: &mut Studio) {
    let hits = studio.search(&studio.search_query);
    let rows: Vec<CommandRow> = hits
        .iter()
        .map(|hit| CommandRow {
            group: match hit {
                crate::shell::SearchHit::Thread { .. } => "Threads",
                crate::shell::SearchHit::Wiki { .. } => "Files",
                crate::shell::SearchHit::Content { .. } => "Assets",
                crate::shell::SearchHit::World { .. } => "Places",
            },
            label: hit.label().to_string(),
        })
        .collect();
    let event = command_overlay(
        ctx,
        &mut studio.search_query,
        &rows,
        &mut studio.search_cursor,
    );
    if let Some(event) = event {
        match event {
            CommandEvent::Close => studio.close_search(),
            CommandEvent::Pick(index) => {
                if let Some(hit) = hits.get(index).cloned() {
                    studio.open_hit(&hit);
                }
            }
        }
    }
}
