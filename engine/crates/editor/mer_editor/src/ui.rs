//! The window, composed from the Mira sidebar, buttons, and command dialog.
//! Chat fills the left panel only on a chat tab. The right panel stays closed
//! until that tab has one detail.

use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::components::theme::MAIN;
use crate::components::{
    apply, chevron_down, chevron_left, chevron_right, command_overlay, dropdown, empty, file_icon,
    folder_icon, gear, menu_action, menu_button, menu_item, menu_sub, menu_sub_button, paint_close,
    panel, plus, scroll_x, scroll_y, search_icon, sidebar_content, sidebar_context, sidebar_footer,
    sidebar_group, sidebar_header, sidebar_menu, sidebar_rail, sidebar_regions, sidebar_separator,
    text_input, textarea, tip, toggle, Button, ButtonSize, ButtonVariant, CommandEvent, CommandRow,
    SidebarCtx,
};
use crate::settings_page::{self, visible};
use crate::shell::{
    file_kind, markdown_links, FileKind, SettingsSection, SidebarEntry, SidebarItem, ViewTab,
    WikiNode, CHANGES_EMPTY, SIDEBAR_GROUPS, WORLD_EMPTY,
};
use crate::studio::{LogLine, Studio};
use crate::theme::{CONTENT, MUTED, RADIUS, TEXT};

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
                row_hot || ctx.collapsed,
            )
        },
    );
    let action = if entry.action {
        menu_action(ui, ctx, hit.rect, true, (salt, entry.label, "plus"), plus)
    } else {
        None
    };
    if action.as_ref().is_some_and(|response| response.clicked()) {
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
        SidebarItem::Content | SidebarItem::Changes => file_icon(ui, at, color),
        SidebarItem::Chat => plus(ui, at, color),
        SidebarItem::World | SidebarItem::Interface | SidebarItem::Story | SidebarItem::Wiki => {
            if show_chevron {
                if expanded {
                    chevron_down(ui, at, color);
                } else {
                    chevron_right(ui, at, color);
                }
            }
        }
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
                    8.0,
                    |_, _, _, _| {},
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
                if menu_sub_button(ui, ("place", index), name, on, dot).clicked() {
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
                if menu_sub_button(ui, ("screen", index), name, on, dot).clicked() {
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
                if menu_sub_button(ui, ("chapter", index), name, on, dot).clicked() {
                    studio.select_chapter(index);
                }
            }
        }
        SidebarItem::Wiki => {
            let tree = studio.wiki_tree.clone();
            wiki_nodes(ui, ctx, studio, &tree);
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
            if menu_sub_button(ui, ("file", relative.clone()), &name, on, file_icon).clicked() {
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
    let right_w = if detail { 340.0 } else { 0.0 };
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
                page(ui, studio);
            }
        });
    });
    if detail {
        ui.scope_builder(egui::UiBuilder::new().max_rect(side), |ui| {
            ui.set_clip_rect(side);
            ui.painter().vline(
                side.left(),
                side.y_range(),
                Stroke::new(1.0, crate::theme::BORDER),
            );
            detail_panel(ui, studio);
        });
    }
}

fn tab_strip(ui: &mut egui::Ui, studio: &mut Studio) {
    let titles = studio.view_titles();
    let active = studio.active_view;
    let mut select = None;
    let mut close = None;
    ui.add_space(8.0);
    scroll_x(ui, "tabs", |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for (index, title) in titles.iter().enumerate() {
                let variant = if index == active {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                };
                let hit = Button::new(title)
                    .variant(variant)
                    .size(ButtonSize::Xs)
                    .show_trailing(ui, paint_close);
                if hit.trailing {
                    close = Some(index);
                } else if hit.response.clicked() {
                    select = Some(index);
                }
            }
        });
    });
    ui.add_space(4.0);
    if let Some(index) = close {
        studio.close_view(index);
    } else if let Some(index) = select {
        studio.select_view(index);
    }
}

fn page(ui: &mut egui::Ui, studio: &mut Studio) {
    let view = studio.active_view().cloned();
    let Some(view) = view else {
        pad(ui, |ui| empty(ui, "No tab open.", ""));
        return;
    };
    match view {
        ViewTab::Chat(index) => chat_page(ui, studio, index),
        ViewTab::World => world_page(ui, studio),
        ViewTab::Content => content_page(ui, studio),
        ViewTab::Interface => interface_page(ui, studio),
        ViewTab::Story => story_page(ui, studio),
        ViewTab::Changes => changes_page(ui, studio),
        ViewTab::WikiPage(relative) => wiki_page(ui, studio, &relative),
        ViewTab::Settings => {}
    }
}

fn pad(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(CONTENT);
    ui.horizontal(|ui| {
        ui.add_space(CONTENT);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - CONTENT).max(40.0));
            body(ui);
        });
    });
}

fn chat_page(ui: &mut egui::Ui, studio: &mut Studio, index: usize) {
    if studio.active_thread != Some(index) {
        studio.select_thread(index);
    }
    let area = ui.max_rect();
    let left = area.left() + CONTENT;
    let right = area.right() - CONTENT;
    let button = Rect::from_min_size(pos2(left, area.top() + 8.0), vec2(120.0, 28.0));
    let composer = Rect::from_min_max(
        pos2(left, area.bottom() - 40.0 - 36.0),
        pos2(right, area.bottom() - 40.0),
    );
    let messages = Rect::from_min_max(
        pos2(left, button.bottom() + 40.0),
        pos2(right, composer.top() - 8.0),
    );
    let mut created = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(button), |ui| {
        if Button::new("New chat")
            .variant(ButtonVariant::Outline)
            .size(ButtonSize::Sm)
            .show(ui)
            .clicked()
        {
            created = true;
        }
    });
    if created {
        studio.new_chat();
        return;
    }
    let transcript: Vec<_> = studio
        .threads
        .get(index)
        .map(|thread| thread.messages.clone())
        .unwrap_or_default();
    let related = studio
        .threads
        .get(index)
        .and_then(|thread| thread.related.clone());
    if messages.height() > 24.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(messages), |ui| {
            scroll_y(ui, "chat-messages", |ui| {
                for message in &transcript {
                    let who = if message.person { "You" } else { "Agent" };
                    ui.label(RichText::new(who).size(12.0).color(MUTED));
                    ui.label(RichText::new(&message.text).size(14.0).color(TEXT));
                    ui.add_space(12.0);
                }
                if related.is_some()
                    && Button::new("Open detail")
                        .variant(ButtonVariant::Link)
                        .size(ButtonSize::Sm)
                        .show(ui)
                        .clicked()
                {
                    if let Some(thread) = studio.threads.get_mut(index) {
                        thread.show_detail = true;
                    }
                }
            });
        });
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(composer), |ui| {
        let response = text_input(ui, &mut studio.draft, "Message");
        if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            studio.submit();
        }
    });
}

fn world_page(ui: &mut egui::Ui, studio: &mut Studio) {
    pad(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tool, label) in [
                (crate::shell::WorldTool::Select, "Select"),
                (crate::shell::WorldTool::Move, "Move"),
                (crate::shell::WorldTool::Terrain, "Terrain"),
            ] {
                if toggle(ui, label, studio.world_tool == tool).clicked() {
                    studio.world_tool = tool;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if studio.pie.running { "Stop" } else { "Play" };
                if Button::new(label).show(ui).clicked() {
                    studio.play(false);
                }
                if !studio.pie.running
                    && Button::new("Play with bots")
                        .variant(ButtonVariant::Outline)
                        .show(ui)
                        .clicked()
                {
                    studio.play(true);
                }
            });
        });
        ui.add_space(12.0);
        if studio.world_tool == crate::shell::WorldTool::Terrain {
            ui.label(
                RichText::new("Terrain is not built yet.")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
        }
        ui.label(RichText::new("Time of day").size(12.0).color(MUTED));
        studio.time_of_day = crate::components::slider(ui, studio.time_of_day);
        ui.label(
            RichText::new("This does not light a scene.")
                .size(12.0)
                .color(MUTED),
        );
        ui.add_space(16.0);
        if studio.places.is_empty() {
            empty(ui, WORLD_EMPTY, "Add a place from the sidebar.");
            return;
        }
        let name = studio
            .open_place
            .and_then(|index| studio.places.get(index))
            .map(|place| place.name.clone())
            .unwrap_or_else(|| "Place".into());
        ui.label(RichText::new(name).size(14.0).color(TEXT));
        ui.add_space(8.0);
        empty(
            ui,
            "No objects in this place.",
            "Cameras and lights would be listed here.",
        );
    });
}

fn content_page(ui: &mut egui::Ui, studio: &mut Studio) {
    pad(ui, |ui| {
        ui.label(
            RichText::new(format!("Template  {}", studio.content.template))
                .size(12.0)
                .color(MUTED),
        );
        ui.add_space(12.0);
        let paths = studio.content.paths.clone();
        let mut chosen = None;
        for group in [
            "Meshes",
            "Pictures",
            "Sounds",
            "Animation",
            "Materials",
            "Data",
        ] {
            let rows: Vec<(usize, String)> = paths
                .iter()
                .enumerate()
                .filter(|(_, path)| asset_group(path) == group)
                .map(|(index, path)| (index, path.clone()))
                .collect();
            if rows.is_empty() {
                continue;
            }
            ui.label(RichText::new(group).size(12.0).color(MUTED));
            ui.add_space(4.0);
            for (index, path) in rows {
                let name = path.rsplit('/').next().unwrap_or(path.as_str()).to_string();
                if Button::new(&name)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Sm)
                    .show(ui)
                    .clicked()
                {
                    chosen = Some(index);
                }
            }
            ui.add_space(8.0);
        }
        if let Some(index) = chosen {
            studio.open_content(index);
            studio.open_view(ViewTab::Content);
        }
    });
}

fn asset_group(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "gltf" | "glb" | "fbx" | "obj" => "Meshes",
        "png" | "jpg" | "jpeg" | "webp" | "exr" | "tga" => "Pictures",
        "wav" | "ogg" | "mp3" | "flac" => "Sounds",
        "anim" => "Animation",
        "mat" | "material" => "Materials",
        _ => "Data",
    }
}

fn interface_page(ui: &mut egui::Ui, studio: &mut Studio) {
    pad(ui, |ui| {
        if studio.screens.is_empty() {
            empty(ui, "No screens yet.", "Add a screen from the sidebar.");
            return;
        }
        let name = studio
            .open_screen
            .and_then(|index| studio.screens.get(index))
            .map(|screen| screen.name.clone())
            .unwrap_or_else(|| "Screen".into());
        empty(ui, &name, "This screen is not built yet.");
    });
}

fn story_page(ui: &mut egui::Ui, studio: &mut Studio) {
    pad(ui, |ui| {
        if studio.chapters.is_empty() {
            empty(ui, "No chapters yet.", "Add a chapter from the sidebar.");
            return;
        }
        let name = studio
            .open_chapter
            .and_then(|index| studio.chapters.get(index))
            .map(|chapter| chapter.name.clone())
            .unwrap_or_else(|| "Chapter".into());
        empty(
            ui,
            &name,
            "Beats, objectives, and dialogue are not laid out yet.",
        );
    });
}

fn changes_page(ui: &mut egui::Ui, studio: &mut Studio) {
    pad(ui, |ui| {
        if studio.changes.is_empty() {
            empty(
                ui,
                CHANGES_EMPTY,
                "Generated batches and engine-improvements rows show up here.",
            );
            return;
        }
        let rows: Vec<_> = studio
            .changes
            .iter()
            .map(|change| {
                (
                    change.area.clone(),
                    change.recommendation.clone(),
                    change.status.clone(),
                )
            })
            .collect();
        let mut chosen = None;
        for (index, (area, recommendation, status)) in rows.iter().enumerate() {
            let on = studio.selected_change == Some(index);
            let label = format!("{area}  {recommendation}  {status}");
            if Button::new(&label)
                .variant(if on {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                })
                .size(ButtonSize::Sm)
                .show(ui)
                .clicked()
            {
                chosen = Some(index);
            }
        }
        if let Some(index) = chosen {
            studio.select_change(index);
        }
    });
}

fn wiki_page(ui: &mut egui::Ui, studio: &mut Studio, relative: &str) {
    if studio.wiki_open.as_deref() != Some(relative) {
        studio.load_wiki_file(relative);
    }
    let kind = file_kind(relative);
    pad(ui, |ui| {
        ui.label(RichText::new(relative).size(12.0).color(MUTED));
        ui.add_space(8.0);
        match kind {
            FileKind::Graph => empty(ui, "This graph is not built yet.", ""),
            FileKind::Timeline => empty(ui, "This timeline is not built yet.", ""),
            FileKind::Markdown | FileKind::Text => markdown_page(ui, studio, relative),
        }
    });
}

fn markdown_page(ui: &mut egui::Ui, studio: &mut Studio, relative: &str) {
    ui.label(
        RichText::new("Highlight a passage to quote it in a new chat. Nothing is sent to a model.")
            .size(12.0)
            .color(MUTED),
    );
    ui.add_space(8.0);
    let links = markdown_links(&studio.wiki_text);
    let mut open_link = None;
    for (label, target) in &links {
        if Button::new(label)
            .variant(ButtonVariant::Link)
            .size(ButtonSize::Sm)
            .show(ui)
            .clicked()
        {
            open_link = Some(target.clone());
        }
    }
    if let Some(target) = open_link {
        studio.open_wiki_target(&target);
    }
    ui.add_space(8.0);
    let mut text = studio.wiki_text.clone();
    let output = textarea(
        ui,
        &mut text,
        "Write",
        220.0,
        Some(egui::Id::new(("wiki-editor", relative))),
    );
    if output.response.changed() {
        studio.set_wiki_text(text.clone());
    }
    if output.response.drag_stopped() {
        if let Some(range) = output.cursor_range {
            if !range.is_empty() {
                let chars = range.as_sorted_char_range();
                let quote = slice_chars(&text, chars.start.0, chars.end.0);
                studio.quote_wiki_passage_once(relative, chars.start.0, chars.end.0, &quote);
            }
        }
    }
}

fn slice_chars(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

fn detail_panel(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(RichText::new("Detail").size(14.0).color(TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if Button::new("")
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::IconSm)
                .show_leading(ui, paint_close)
                .clicked()
            {
                studio.close_detail();
            }
        });
    });
    ui.add_space(8.0);
    let view = studio.active_view().cloned();
    pad(ui, |ui| match view {
        Some(ViewTab::Content) => asset_detail(ui, studio),
        Some(ViewTab::World) => log_detail(ui, studio),
        Some(ViewTab::Changes) => change_detail(ui, studio),
        Some(ViewTab::WikiPage(_)) => wiki_detail(ui, studio),
        Some(ViewTab::Chat(index)) => {
            let related = studio
                .threads
                .get(index)
                .and_then(|thread| thread.related.clone())
                .unwrap_or_default();
            empty(ui, "This thread", &related);
        }
        _ => {}
    });
}

fn asset_detail(ui: &mut egui::Ui, studio: &mut Studio) {
    let path = studio.side_asset.clone().unwrap_or_default();
    ui.label(RichText::new(&path).size(12.0).color(MUTED));
    ui.add_space(8.0);
    if path == "meshes/box.gltf" {
        ensure_mesh_texture(ui.ctx(), studio);
        let drag = mesh_view_image(ui, studio);
        if drag.camera.x != 0.0 || drag.camera.y != 0.0 {
            studio.orbit_view(drag.camera.x, drag.camera.y);
        }
        if drag.light.x != 0.0 {
            studio.move_view_light(drag.light.x);
        }
    } else {
        let name = path.rsplit('/').next().unwrap_or(path.as_str());
        empty(ui, name, "This file has no preview yet.");
    }
}

fn log_detail(ui: &mut egui::Ui, studio: &Studio) {
    if studio.play_bots {
        ui.label(
            RichText::new("Play with bots is on. No bots are connected.")
                .size(12.0)
                .color(MUTED),
        );
        ui.add_space(8.0);
    }
    if studio.log.is_empty() {
        empty(
            ui,
            "The log is empty.",
            "Prompts and local replies are listed here.",
        );
        return;
    }
    for line in &studio.log {
        let (who, text) = match line {
            LogLine::Person(text) => ("You", text.as_str()),
            LogLine::Agent(text) => ("Agent", text.as_str()),
        };
        ui.label(RichText::new(who).size(12.0).color(MUTED));
        ui.label(RichText::new(text).size(12.0).color(TEXT));
        ui.add_space(8.0);
    }
}

fn change_detail(ui: &mut egui::Ui, studio: &Studio) {
    let Some(change) = studio
        .selected_change
        .and_then(|index| studio.changes.get(index))
    else {
        return;
    };
    ui.label(RichText::new(&change.area).size(14.0).color(TEXT));
    ui.add_space(6.0);
    ui.label(RichText::new(&change.recommendation).size(12.0).color(TEXT));
    ui.add_space(6.0);
    ui.label(RichText::new(&change.why).size(12.0).color(MUTED));
    ui.add_space(8.0);
    empty(
        ui,
        &change.status,
        "This is the recommendation, not a diff.",
    );
}

fn wiki_detail(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(target) = studio.wiki_target.clone() else {
        return;
    };
    if studio.content.paths.iter().any(|path| path == &target) {
        ui.label(RichText::new(&target).size(12.0).color(MUTED));
        ui.add_space(8.0);
        if target == "meshes/box.gltf" {
            ensure_mesh_texture(ui.ctx(), studio);
            let _ = mesh_view_image(ui, studio);
        } else {
            empty(ui, &target, "This file has no preview yet.");
        }
        return;
    }
    if let Some(page) = studio
        .wiki_pages
        .iter()
        .find(|page| page.relative == target)
    {
        empty(ui, &page.title, "That file is in the project tree.");
        return;
    }
    if studio.places.iter().any(|place| place.name == target)
        || studio.world_entries.iter().any(|entry| entry == &target)
    {
        empty(ui, &target, "That place is in this project.");
        return;
    }
    empty(ui, "Not in this project.", &target);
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
