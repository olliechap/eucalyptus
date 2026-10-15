//! Workspace pages. Each one is a header and a body that fills the panel.

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Vec2};

use crate::components::theme::{
    FOREGROUND, GROUP_LABEL, MAIN, MUTED_FG, PRIMARY, TEXT_SM, TEXT_XS,
};
use crate::components::{
    aspect_ratio, badge, breadcrumb, button_tile, composer, empty_paint, field_group, field_label,
    field_row, item_selectable, muted_value, plain_text, popover_at, scroll_y, sidebar_input,
    slider_sized, tip, toggle_group, BadgeVariant, Button, ButtonSize, ButtonVariant,
    ComposerEvent,
};
use crate::frame::{self, WELL};
use crate::shell::{
    file_kind, markdown_links, FileKind, ViewTab, WorldTool, CHANGES_EMPTY, WORLD_EMPTY,
};
use crate::studio::{LogLine, QuoteOffer, Studio};

pub(crate) fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    let view = studio.active_view().cloned();
    let Some(view) = view else {
        let (_, body) = frame::split(ui);
        frame::title(
            ui,
            Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 40.0)),
            "Studio",
        );
        empty_paint(ui, body, None, "No tab open.", "");
        return;
    };
    match view {
        ViewTab::Chat(index) => chat(ui, studio, index),
        ViewTab::World => world(ui, studio),
        ViewTab::Content => content(ui, studio),
        ViewTab::Interface => interface(ui, studio),
        ViewTab::Story => story(ui, studio),
        ViewTab::Changes => changes(ui, studio),
        ViewTab::WikiPage(relative) => wiki(ui, studio, &relative),
        ViewTab::Settings => {}
    }
}

pub(crate) fn detail(ui: &mut egui::Ui, studio: &mut Studio) {
    let (header, body) = frame::split(ui);
    frame::title(ui, header, &detail_title(studio));
    let close = Rect::from_min_size(
        pos2(header.right() - 36.0, header.top() + 8.0),
        vec2(24.0, 24.0),
    );
    let mut closed = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(close), |ui| {
        if Button::new("")
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::IconSm)
            .show_leading(ui, crate::components::paint_close)
            .clicked()
        {
            closed = true;
        }
    });
    if closed {
        studio.close_detail();
        return;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(body);
        match studio.active_view().cloned() {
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
                empty_paint(ui, ui.max_rect(), None, "This thread", &related);
            }
            _ => {}
        }
    });
}

fn detail_title(studio: &Studio) -> String {
    match studio.active_view() {
        Some(ViewTab::Content) => file_name(studio.side_asset.as_deref().unwrap_or("Asset")),
        Some(ViewTab::World) => "Log".into(),
        Some(ViewTab::Changes) => studio
            .selected_change
            .and_then(|index| studio.changes.get(index))
            .map(|change| {
                if change.recommendation.is_empty() {
                    change.area.clone()
                } else {
                    change.recommendation.clone()
                }
            })
            .unwrap_or_else(|| "Change".into()),
        Some(ViewTab::WikiPage(_)) => file_name(studio.wiki_target.as_deref().unwrap_or("File")),
        Some(ViewTab::Chat(index)) => studio
            .threads
            .get(*index)
            .and_then(|thread| thread.related.clone())
            .map(|name| file_name(&name))
            .unwrap_or_else(|| "Detail".into()),
        _ => "Detail".into(),
    }
}

fn chat(ui: &mut egui::Ui, studio: &mut Studio, index: usize) {
    if studio.active_thread != Some(index) {
        studio.select_thread(index);
    }
    let (header, body) = frame::split(ui);
    let title = studio
        .threads
        .get(index)
        .map(|thread| thread.title.clone())
        .unwrap_or_else(|| "New chat".into());
    frame::title(ui, header, &title);
    let column = frame::column(body, true, 0.0);
    let button = Rect::from_min_size(column.min, vec2(120.0, 32.0));
    let composer_h =
        44.0 + (studio.draft.lines().count().max(1).saturating_sub(1).min(5) as f32) * 18.0;
    // Keep the field's radius inside the panel. The 40px gap above it stays.
    let composer_rect = Rect::from_min_max(
        pos2(column.left(), column.bottom() - 16.0 - composer_h),
        pos2(column.right(), column.bottom() - 16.0),
    );
    let messages = Rect::from_min_max(
        pos2(column.left(), button.bottom() + 40.0),
        pos2(column.right(), composer_rect.top() - 40.0),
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
    let project = studio.project_name().to_string();
    if messages.height() > 24.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(messages), |ui| {
            ui.set_clip_rect(messages);
            if transcript.is_empty() {
                empty_thread(ui, messages, &project, &mut studio.draft);
            } else {
                scroll_y(ui, "chat-messages", |ui| {
                    ui.set_width(messages.width());
                    for message in &transcript {
                        let color = if message.person { FOREGROUND } else { MUTED_FG };
                        ui.label(
                            egui::RichText::new(&message.text)
                                .size(TEXT_SM)
                                .color(color),
                        );
                        ui.add_space(12.0);
                    }
                });
            }
        });
    }
    let mut send = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(composer_rect), |ui| {
        if matches!(composer(ui, &mut studio.draft), ComposerEvent::Send) {
            send = true;
        }
    });
    if send {
        studio.submit();
    }
}

fn empty_thread(ui: &mut egui::Ui, rect: Rect, project: &str, draft: &mut String) {
    empty_paint(
        ui,
        rect,
        None,
        project,
        "Say what you want looked at. Nothing is sent to a model.",
    );
    let prompts = prompts_for(project);
    let Some(prompts) = prompts else {
        return;
    };
    let top = rect.center().y + 28.0;
    let mut y = top;
    for prompt in prompts {
        let row = Rect::from_center_size(pos2(rect.center().x, y + 14.0), vec2(280.0, 28.0));
        let mut hit = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
            if Button::new(prompt)
                .variant(ButtonVariant::Outline)
                .size(ButtonSize::Sm)
                .show(ui)
                .clicked()
            {
                hit = true;
            }
        });
        if hit {
            *draft = prompt.to_string();
        }
        y += 36.0;
    }
}

fn prompts_for(project: &str) -> Option<[&'static str; 3]> {
    match project {
        "Two-Up" => Some([
            "Lay out the open ring",
            "Check the toss against the wiki",
            "Quote the kip",
        ]),
        "Sky Pool Drop" => Some([
            "Lay out the crane",
            "Check the climb against the wiki",
            "Quote the pool",
        ]),
        "Night Shift" => Some([
            "Lay out the deck",
            "Check the shift against the wiki",
            "Quote the spanner",
        ]),
        "Scrub Derby" => Some([
            "Lay out Nor's board",
            "Check the race against the wiki",
            "Quote the whistle",
        ]),
        "Aus Vegas" => Some([
            "Lay out Neon Dirt",
            "Check this chapter against the wiki",
            "Quote the Drag",
        ]),
        _ => None,
    }
}

fn world(ui: &mut egui::Ui, studio: &mut Studio) {
    let (header, body) = frame::split(ui);
    let place = open_name(&studio.places, studio.open_place);
    let three_d = place.is_some() && studio.project_name() != "Two-Up";
    let two_d = place.is_some() && studio.project_name() == "Two-Up";
    toolbar(ui, studio, header, three_d);
    let outliner = Rect::from_min_size(body.min, vec2(240.0, body.height()));
    let well = Rect::from_min_max(outliner.right_top(), body.right_bottom());
    ui.painter().vline(
        outliner.right(),
        outliner.y_range(),
        Stroke::new(1.0, frame::HAIRLINE),
    );
    outliner_column(ui, studio, outliner);
    ui.painter().rect_filled(well, 0.0, WELL);
    if studio.pie.running {
        ui.painter().rect_stroke(
            well,
            0.0,
            Stroke::new(2.0, PRIMARY),
            egui::StrokeKind::Inside,
        );
    }
    if two_d {
        draw_side_stage(ui, well);
    } else if three_d {
        draw_grid(ui, well);
        frame::muted(
            ui,
            pos2(well.left() + 12.0, well.top() + 16.0),
            Align2::LEFT_CENTER,
            "This does not light a scene.",
        );
    }
}

fn toolbar(ui: &mut egui::Ui, studio: &mut Studio, header: Rect, three_d: bool) {
    let tools = [WorldTool::Select, WorldTool::Move, WorldTool::Terrain];
    let labels = ["Select", "Move", "Terrain"];
    let selected = tools
        .iter()
        .position(|tool| *tool == studio.world_tool)
        .unwrap_or(0);
    let bar = header.shrink2(vec2(12.0, 6.0));
    let mut next_tool = None;
    let mut play = None;
    let mut show_log = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if let Some(index) = toggle_group(ui, &labels, selected) {
                next_tool = Some(tools[index]);
            }
            if three_d {
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    field_label(ui, "Time of day");
                });
                ui.add_space(8.0);
                let next = slider_sized(ui, studio.time_of_day, 160.0, true);
                studio.time_of_day = next;
            }
        });
    });
    let actions = Rect::from_min_max(pos2(header.center().x, bar.top()), bar.right_bottom());
    ui.scope_builder(egui::UiBuilder::new().max_rect(actions), |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let running = studio.pie.running;
            let bots = studio.play_bots;
            let play_label = if running && !bots { "Stop" } else { "Play" };
            let bots_label = if running && bots {
                "Stop"
            } else {
                "Play with bots"
            };
            let play_button = if running && !bots {
                Button::new(play_label).size(ButtonSize::Sm)
            } else if running {
                Button::new(play_label)
                    .variant(ButtonVariant::Outline)
                    .size(ButtonSize::Sm)
                    .enabled(false)
            } else {
                Button::new(play_label).size(ButtonSize::Sm)
            };
            if play_button.show(ui).clicked() {
                play = Some(false);
            }
            let bots_button = if running && bots {
                Button::new(bots_label).size(ButtonSize::Sm)
            } else if running {
                Button::new(bots_label)
                    .variant(ButtonVariant::Outline)
                    .size(ButtonSize::Sm)
                    .enabled(false)
            } else {
                Button::new(bots_label)
                    .variant(ButtonVariant::Outline)
                    .size(ButtonSize::Sm)
            };
            if bots_button.show(ui).clicked() {
                play = Some(true);
            }
            if running
                && Button::new("Log")
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Sm)
                    .show(ui)
                    .clicked()
            {
                show_log = true;
            }
        });
    });
    if let Some(tool) = next_tool {
        studio.world_tool = tool;
    }
    if let Some(with_bots) = play {
        if studio.pie.running {
            studio.play(false);
        } else {
            studio.play(with_bots);
        }
    }
    if show_log {
        studio.show_log = true;
    }
}

fn outliner_column(ui: &mut egui::Ui, studio: &mut Studio, rect: Rect) {
    let filter = Rect::from_min_size(
        pos2(rect.left() + 8.0, rect.top() + 8.0),
        vec2(rect.width() - 16.0, 32.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(filter), |ui| {
        sidebar_input(ui, &mut studio.outliner_filter, "Filter");
    });
    let mut top = filter.bottom() + 8.0;
    if studio.world_tool == WorldTool::Terrain {
        let block = Rect::from_min_size(pos2(rect.left() + 8.0, top), vec2(200.0, 88.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(block), |ui| {
            field_group(ui, |ui| {
                field_label(ui, "Size");
                let _ = slider_sized(ui, 0.4, 180.0, false);
                field_label(ui, "Strength");
                let _ = slider_sized(ui, 0.3, 180.0, false);
                ui.label(
                    egui::RichText::new("Terrain is not built yet.")
                        .size(13.0)
                        .color(MUTED_FG),
                );
            });
        });
        top = block.bottom() + 8.0;
    }
    let list = Rect::from_min_max(pos2(rect.left(), top), rect.right_bottom());
    let query = studio.outliner_filter.to_lowercase();
    let rows: Vec<String> = studio
        .world_entries
        .iter()
        .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
        .cloned()
        .collect();
    if rows.is_empty() {
        let (title, description) = if studio.places.is_empty() {
            (WORLD_EMPTY, "Add a place from the sidebar.")
        } else {
            (
                "No objects in this place.",
                "Cameras and lights would be listed here.",
            )
        };
        empty_paint(ui, list, Some(crate::components::globe), title, description);
        return;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
        scroll_y(ui, "outliner", |ui| {
            for name in rows {
                ui.label(egui::RichText::new(name).size(TEXT_XS).color(FOREGROUND));
            }
        });
    });
}

fn draw_side_stage(ui: &egui::Ui, well: Rect) {
    let max_w = (well.width() - 96.0).max(80.0);
    let max_h = (well.height() - 96.0).max(48.0);
    let mut width = max_w;
    let mut height = width * 9.0 / 16.0;
    if height > max_h {
        height = max_h;
        width = height * 16.0 / 9.0;
    }
    let stage = Rect::from_center_size(well.center(), vec2(width, height));
    let ink = Color32::from_rgba_unmultiplied(250, 250, 250, 102);
    let stroke = Stroke::new(1.25, ink);
    ui.painter().rect_stroke(
        stage,
        0.0,
        Stroke::new(1.0, frame::HAIRLINE),
        egui::StrokeKind::Inside,
    );
    let floor_y = stage.top() + stage.height() * 0.7;
    ui.painter()
        .hline(stage.left() + 24.0..=stage.right() - 24.0, floor_y, stroke);
    let ring = Rect::from_center_size(
        pos2(stage.center().x, floor_y - 8.0),
        vec2(width * 0.46, 28.0),
    );
    ui.painter()
        .circle_stroke(ring.center(), ring.width() * 0.5, stroke);
    ui.painter().line_segment(
        [
            pos2(stage.center().x - 18.0, floor_y - 36.0),
            pos2(stage.center().x + 10.0, floor_y - 18.0),
        ],
        Stroke::new(3.0, ink),
    );
    ui.painter()
        .circle_filled(pos2(stage.center().x - 36.0, floor_y - 6.0), 7.0, ink);
    ui.painter()
        .circle_filled(pos2(stage.center().x + 28.0, floor_y - 4.0), 7.0, ink);
    ui.painter().text(
        pos2(stage.left() + 8.0, stage.bottom() - 10.0),
        Align2::LEFT_CENTER,
        "Sprites are not loaded.",
        FontId::proportional(TEXT_XS),
        MUTED_FG,
    );
}

fn draw_grid(ui: &egui::Ui, well: Rect) {
    let vanish = pos2(well.center().x, well.top() + well.height() * 0.42);
    let bottom = well.bottom();
    for index in -16..=16 {
        let x = well.center().x + index as f32 * 36.0;
        let alpha = (40.0 - (index as f32).abs()).max(8.0) as u8;
        ui.painter().line_segment(
            [pos2(x, bottom), vanish],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(250, 250, 250, alpha)),
        );
    }
    for index in 1..14 {
        let t = (index as f32 / 14.0).powf(1.7);
        let y = bottom - t * (bottom - vanish.y - 8.0);
        let alpha = ((1.0 - t) * 70.0) as u8;
        ui.painter().hline(
            well.x_range(),
            y,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(250, 250, 250, alpha)),
        );
    }
}

fn content(ui: &mut egui::Ui, studio: &mut Studio) {
    ensure_mesh_texture(ui.ctx(), studio);
    let (header, body) = frame::split(ui);
    frame::title(ui, header, "Content");
    frame::muted(
        ui,
        pos2(header.left() + 96.0, header.center().y),
        Align2::LEFT_CENTER,
        &format!("Template {}", studio.content.template),
    );
    let import = Rect::from_min_size(
        pos2(header.right() - 96.0, header.top() + 8.0),
        vec2(84.0, 24.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(import), |ui| {
        let response = Button::new("Import")
            .variant(ButtonVariant::Outline)
            .size(ButtonSize::Sm)
            .enabled(false)
            .show(ui);
        tip(response, "Import is not built yet.");
    });
    let filter = Rect::from_min_size(
        pos2(body.left() + 12.0, body.top() + 12.0),
        vec2(body.width() - 24.0, 32.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(filter), |ui| {
        sidebar_input(ui, &mut studio.content_filter, "Filter");
    });
    let scroll = Rect::from_min_max(
        pos2(body.left(), filter.bottom() + 8.0),
        body.right_bottom(),
    );
    let paths = studio.content.paths.clone();
    let query = studio.content_filter.to_lowercase();
    let selected = studio.side_asset.clone();
    let mut chosen = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(scroll), |ui| {
        scroll_y(ui, "content-grid", |ui| {
            ui.set_width(scroll.width());
            for group in [
                "Pictures",
                "Sounds",
                "Data",
                "Meshes",
                "Animation",
                "Materials",
            ] {
                let rows: Vec<(usize, String)> = paths
                    .iter()
                    .enumerate()
                    .filter(|(_, path)| asset_group(path) == group)
                    .filter(|(_, path)| query.is_empty() || path.to_lowercase().contains(&query))
                    .map(|(index, path)| (index, path.clone()))
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(egui::RichText::new(group).size(TEXT_XS).color(GROUP_LABEL));
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        let grid = (scroll.width() - 32.0).max(112.0);
                        ui.set_width(grid);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                            ui.set_max_width(grid);
                            for (index, path) in &rows {
                                let (tile, _) =
                                    ui.allocate_exact_size(vec2(112.0, 112.0), Sense::hover());
                                let name = file_name(path);
                                let on = selected.as_deref() == Some(path.as_str());
                                if paint_tile(
                                    ui,
                                    studio,
                                    tile,
                                    &name,
                                    on,
                                    path == "meshes/box.gltf",
                                    *index,
                                )
                                .clicked()
                                {
                                    chosen = Some(*index);
                                }
                            }
                        });
                    });
                });
                ui.add_space(8.0);
            }
        });
    });
    if let Some(index) = chosen {
        studio.open_content(index);
        studio.open_view(ViewTab::Content);
    }
}

fn paint_tile(
    ui: &mut egui::Ui,
    studio: &Studio,
    rect: Rect,
    name: &str,
    selected: bool,
    mesh: bool,
    salt: usize,
) -> egui::Response {
    let response = button_tile(ui, rect, selected, salt);
    let inner = rect.shrink(8.0);
    let thumb = Rect::from_min_size(inner.min, vec2(inner.width(), 72.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(thumb), |ui| {
        aspect_ratio(ui, thumb.width(), thumb.width() / 72.0, |ui, ratio_rect| {
            if mesh {
                paint_mesh(ui, studio, ratio_rect, false);
            } else {
                ui.painter().rect_filled(ratio_rect, 0.0, WELL);
            }
        });
    });
    let caption = ellipsize(ui, name, TEXT_XS, inner.width());
    ui.painter().text(
        pos2(inner.left(), inner.bottom() - 8.0),
        Align2::LEFT_CENTER,
        caption,
        FontId::proportional(TEXT_XS),
        FOREGROUND,
    );
    // The mesh thumb registers a drag. This click sits above it so the tile still opens.
    let hit = ui.interact(rect, ui.id().with(("tile-open", salt)), Sense::click());
    if hit.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let _ = response;
    hit
}

fn interface(ui: &mut egui::Ui, studio: &mut Studio) {
    let (header, body) = frame::split(ui);
    let name = open_name(&studio.screens, studio.open_screen);
    let crumb = header.shrink2(vec2(12.0, 8.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(crumb), |ui| match &name {
        Some(name) => breadcrumb(ui, &["Interface", name.as_str()]),
        None => breadcrumb(ui, &["Interface"]),
    });
    ui.painter().rect_filled(body, 0.0, WELL);
    let column = Rect::from_min_size(body.min, vec2(200.0, body.height()));
    ui.painter().vline(
        column.right(),
        column.y_range(),
        Stroke::new(1.0, frame::HAIRLINE),
    );
    frame::section(
        ui,
        pos2(column.left() + 12.0, column.top() + 20.0),
        "Widgets",
    );
    let stage_area = Rect::from_min_max(column.right_top(), body.right_bottom()).shrink(48.0);
    let aspect = studio.settings.width.max(1) as f32 / studio.settings.height.max(1) as f32;
    let (width, height) = fit_aspect(stage_area, aspect);
    let stage = Rect::from_center_size(stage_area.center(), vec2(width, height));
    ui.painter().rect_filled(stage, 0.0, MAIN);
    ui.painter().rect_stroke(
        stage,
        0.0,
        Stroke::new(1.0, frame::HAIRLINE),
        egui::StrokeKind::Inside,
    );
    let (title, description) = if let Some(name) = name {
        (name, "This screen is not built yet.".to_string())
    } else {
        (
            "No screens yet.".into(),
            "Add a screen from the sidebar.".into(),
        )
    };
    frame::semibold(
        ui,
        pos2(stage.center().x, stage.center().y - 10.0),
        Align2::CENTER_CENTER,
        &title,
        TEXT_SM,
        FOREGROUND,
    );
    ui.painter().text(
        pos2(stage.center().x, stage.center().y + 12.0),
        Align2::CENTER_CENTER,
        description,
        FontId::proportional(13.0),
        MUTED_FG,
    );
}

fn story(ui: &mut egui::Ui, studio: &mut Studio) {
    let (header, body) = frame::split(ui);
    let name = open_name(&studio.chapters, studio.open_chapter).unwrap_or_else(|| "Story".into());
    frame::title(ui, header, &name);
    frame::muted(
        ui,
        pos2(
            header.left() + 12.0 + text_width(ui, &name, TEXT_SM) + 12.0,
            header.center().y,
        ),
        Align2::LEFT_CENTER,
        "0",
    );
    if studio.chapters.is_empty() {
        empty_paint(
            ui,
            body,
            Some(crate::components::book_open),
            "No chapters yet.",
            "Add a chapter from the sidebar.",
        );
    } else {
        empty_paint(
            ui,
            body,
            Some(crate::components::book_open),
            "Chapter",
            "Beats, objectives, and dialogue are not laid out yet.",
        );
    }
}

fn changes(ui: &mut egui::Ui, studio: &mut Studio) {
    let (header, body) = frame::split(ui);
    frame::title(ui, header, "Changes");
    let count = studio.changes.len().to_string();
    let badge_rect = Rect::from_min_size(
        pos2(header.left() + 96.0, header.center().y - 10.0),
        vec2(36.0, 20.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(badge_rect), |ui| {
        badge(ui, &count, BadgeVariant::Secondary);
    });
    if studio.changes.is_empty() {
        empty_paint(
            ui,
            body,
            Some(crate::components::inbox),
            CHANGES_EMPTY,
            "Generated batches and engine-improvements rows show up here.",
        );
        return;
    }
    let rows: Vec<_> = studio.changes.clone();
    let mut chosen = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        scroll_y(ui, "changes", |ui| {
            ui.set_width(body.width());
            for (label, kind) in [
                ("Waiting", "edit"),
                ("Batches", "batch"),
                ("Engine", "engine"),
            ] {
                let matching: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| change_kind(row) == kind)
                    .collect();
                if matching.is_empty() {
                    continue;
                }
                ui.add_space(12.0);
                ui.label(egui::RichText::new(label).size(TEXT_XS).color(GROUP_LABEL));
                for (index, row) in matching {
                    let on = studio.selected_change == Some(index);
                    if item_selectable(
                        ui,
                        if row.recommendation.is_empty() {
                            &row.area
                        } else {
                            &row.recommendation
                        },
                        &row.why,
                        on,
                        None,
                        |ui| {
                            badge(ui, kind, BadgeVariant::Outline);
                        },
                    )
                    .clicked()
                    {
                        chosen = Some(index);
                    }
                }
            }
        });
    });
    if let Some(index) = chosen {
        studio.select_change(index);
    }
}

fn wiki(ui: &mut egui::Ui, studio: &mut Studio, relative: &str) {
    if studio.wiki_open.as_deref() != Some(relative) {
        studio.load_wiki_file(relative);
    }
    let kind = file_kind(relative);
    let (header, body) = frame::split(ui);
    frame::title(ui, header, &file_name(relative));
    match kind {
        FileKind::Graph => empty_paint(
            ui,
            body,
            None,
            &file_name(relative),
            "This graph is not laid out yet.",
        ),
        FileKind::Timeline => empty_paint(
            ui,
            body,
            None,
            &file_name(relative),
            "This timeline is not laid out yet.",
        ),
        FileKind::Markdown | FileKind::Text => markdown(ui, studio, relative, body),
    }
}

fn markdown(ui: &mut egui::Ui, studio: &mut Studio, relative: &str, body: Rect) {
    let column = frame::column(
        Rect::from_min_max(pos2(body.left(), body.top() + 16.0), body.right_bottom()),
        false,
        32.0,
    );
    frame::semibold(
        ui,
        pos2(column.left(), column.top() + 16.0),
        Align2::LEFT_CENTER,
        &file_name(relative),
        24.0,
        FOREGROUND,
    );
    let links = markdown_links(&studio.wiki_text);
    let mut y = column.top() + 40.0;
    let mut open_link = None;
    for (label, target) in &links {
        let row = Rect::from_min_size(pos2(column.left(), y), vec2(column.width(), 24.0));
        ui.painter().text(
            pos2(row.left(), row.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(TEXT_SM),
            FOREGROUND,
        );
        let width = text_width(ui, label, TEXT_SM);
        ui.painter().hline(
            row.left()..=row.left() + width,
            row.center().y + 8.0,
            Stroke::new(1.0, FOREGROUND),
        );
        let response = ui.interact(row, ui.id().with(("wiki-link", label)), Sense::click());
        if response.clicked() {
            open_link = Some(target.clone());
        }
        y += 24.0;
    }
    if let Some(target) = open_link {
        studio.open_wiki_target(&target);
    }
    let editor = Rect::from_min_max(pos2(column.left(), y + 8.0), column.right_bottom());
    let mut text = studio.wiki_text.clone();
    let mut offer = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(editor), |ui| {
        let output = plain_text(ui, &mut text, ui.id().with(("wiki-editor", relative)));
        if output.response.changed() {
            studio.set_wiki_text(text.clone());
        }
        if output.response.drag_stopped() {
            if let Some(range) = output.cursor_range {
                if !range.is_empty() {
                    let chars = range.as_sorted_char_range();
                    let quote = slice_chars(&text, chars.start.0, chars.end.0);
                    if let Some(pos) = ui.input(|input| input.pointer.hover_pos()) {
                        offer = Some(QuoteOffer {
                            relative: relative.to_string(),
                            start: chars.start.0,
                            end: chars.end.0,
                            passage: quote,
                            x: pos.x,
                            y: pos.y + 8.0,
                        });
                    }
                }
            }
        }
    });
    let opened_now = offer.is_some();
    if offer.is_some() {
        studio.quote_offer = offer;
    }
    if let Some(pending) = studio.quote_offer.clone() {
        let mut quote = false;
        let inside = popover_at(ui.ctx(), pos2(pending.x, pending.y), |ui| {
            if Button::new("Quote in a new chat")
                .variant(ButtonVariant::Outline)
                .size(ButtonSize::Sm)
                .show(ui)
                .clicked()
            {
                quote = true;
            }
        });
        if quote {
            studio.quote_wiki_passage_once(
                &pending.relative,
                pending.start,
                pending.end,
                &pending.passage,
            );
            studio.quote_offer = None;
        } else if !opened_now && ui.input(|input| input.pointer.any_click()) && !inside {
            studio.quote_offer = None;
        }
    }
}

fn asset_detail(ui: &mut egui::Ui, studio: &mut Studio) {
    ensure_mesh_texture(ui.ctx(), studio);
    let path = studio.side_asset.clone().unwrap_or_default();
    let name = file_name(&path);
    let mesh = path == "meshes/box.gltf";
    let body = ui.max_rect();
    let well = Rect::from_min_size(
        pos2(body.left() + 16.0, body.top() + 16.0),
        vec2((body.width() - 32.0).max(40.0), 320.0),
    );
    ui.painter().rect_filled(well, 0.0, WELL);
    if mesh {
        let drag = paint_mesh(ui, studio, well.shrink(12.0), true);
        if drag.x != 0.0 || drag.y != 0.0 {
            studio.orbit_view(drag.x, drag.y);
        }
    } else if is_picture(&path) {
        ui.painter().text(
            well.center(),
            Align2::CENTER_CENTER,
            &name,
            FontId::proportional(TEXT_SM),
            MUTED_FG,
        );
    } else if is_sound(&path) {
        let y = well.center().y;
        ui.painter().hline(
            well.left() + 24.0..=well.right() - 24.0,
            y,
            Stroke::new(1.0, MUTED_FG),
        );
        ui.painter().text(
            pos2(well.center().x, y + 24.0),
            Align2::CENTER_CENTER,
            "Waveform is not built yet.",
            FontId::proportional(TEXT_XS),
            MUTED_FG,
        );
    } else {
        empty_paint(ui, well, None, &name, "This file has no preview yet.");
    }
    let fields = Rect::from_min_max(
        pos2(body.left() + 16.0, well.bottom() + 12.0),
        pos2(body.right() - 16.0, body.bottom() - 8.0),
    );
    let group = asset_group(&path).to_string();
    let mut light = studio.light_t;
    ui.scope_builder(egui::UiBuilder::new().max_rect(fields), |ui| {
        scroll_y(ui, "asset-fields", |ui| {
            field_row(ui, "Path", "", |ui| muted_value(ui, &path));
            field_row(ui, "Group", "", |ui| muted_value(ui, &group));
            field_row(ui, "Licence", "", |ui| {
                muted_value(ui, "No licence recorded.")
            });
            if mesh {
                field_row(ui, "Light", "", |ui| {
                    light = slider_sized(ui, light, 160.0, true);
                });
            }
        });
    });
    if (light - studio.light_t).abs() > f32::EPSILON {
        studio.move_view_light((light - studio.light_t) * 80.0);
        studio.light_t = light;
    }
}

fn log_detail(ui: &mut egui::Ui, studio: &Studio) {
    let body = ui.max_rect();
    if studio.play_bots {
        ui.painter().text(
            pos2(body.left() + 16.0, body.top() + 16.0),
            Align2::LEFT_CENTER,
            "Play with bots is on. No bots are connected.",
            FontId::proportional(TEXT_XS),
            MUTED_FG,
        );
    }
    if studio.log.is_empty() {
        empty_paint(
            ui,
            body,
            None,
            "The log is empty.",
            "Prompts and local replies are listed here.",
        );
        return;
    }
    let top = if studio.play_bots {
        body.top() + 28.0
    } else {
        body.top()
    };
    let list = Rect::from_min_max(pos2(body.left(), top), body.right_bottom());
    ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
        scroll_y(ui, "play-log", |ui| {
            ui.set_width(list.width() - 16.0);
            for line in &studio.log {
                let text = match line {
                    LogLine::Person(text) | LogLine::Agent(text) => text.as_str(),
                };
                ui.label(
                    egui::RichText::new(text)
                        .size(TEXT_XS)
                        .color(MUTED_FG)
                        .monospace(),
                );
            }
        });
    });
}

fn change_detail(ui: &mut egui::Ui, studio: &Studio) {
    let Some(change) = studio
        .selected_change
        .and_then(|index| studio.changes.get(index))
        .cloned()
    else {
        return;
    };
    let body = ui.max_rect();
    ui.painter().text(
        pos2(body.left() + 16.0, body.top() + 20.0),
        Align2::LEFT_CENTER,
        &change.recommendation,
        FontId::proportional(TEXT_SM),
        FOREGROUND,
    );
    ui.painter().text(
        pos2(body.left() + 16.0, body.top() + 44.0),
        Align2::LEFT_TOP,
        &change.why,
        FontId::proportional(13.0),
        MUTED_FG,
    );
}

fn wiki_detail(ui: &mut egui::Ui, studio: &mut Studio) {
    let Some(target) = studio.wiki_target.clone() else {
        return;
    };
    if studio.content.paths.iter().any(|path| path == &target) {
        studio.side_asset = Some(target);
        asset_detail(ui, studio);
        return;
    }
    let body = ui.max_rect();
    if studio.places.iter().any(|place| place.name == target) {
        frame::semibold(
            ui,
            pos2(body.left() + 16.0, body.top() + 24.0),
            Align2::LEFT_CENTER,
            &target,
            TEXT_SM,
            FOREGROUND,
        );
        let button = Rect::from_min_size(
            pos2(body.left() + 16.0, body.top() + 48.0),
            vec2(140.0, 28.0),
        );
        let mut open = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(button), |ui| {
            if Button::new("Open in World")
                .variant(ButtonVariant::Outline)
                .size(ButtonSize::Sm)
                .show(ui)
                .clicked()
            {
                open = true;
            }
        });
        if open {
            if let Some(index) = studio.places.iter().position(|place| place.name == target) {
                studio.select_place(index);
            }
            studio.open_view(ViewTab::World);
        }
        return;
    }
    empty_paint(
        ui,
        body,
        None,
        &file_name(&target),
        "That file is in the project tree.",
    );
}

fn paint_mesh(ui: &mut egui::Ui, studio: &Studio, rect: Rect, orbit: bool) -> Vec2 {
    let Some(handle) = &studio.mesh_texture else {
        return Vec2::ZERO;
    };
    let (frame_w, frame_h) = studio
        .mesh_view
        .as_ref()
        .map(|frame| (frame.width as f32, frame.height as f32))
        .unwrap_or((1.0, 1.0));
    let scale = (rect.width() / frame_w).min(rect.height() / frame_h);
    let size = vec2(frame_w * scale, frame_h * scale);
    let image = Rect::from_center_size(rect.center(), size);
    ui.painter().image(
        handle.id(),
        image,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    if !orbit {
        return Vec2::ZERO;
    }
    let response = ui.interact(image, ui.id().with("mesh-orbit"), Sense::drag());
    if response.dragged() {
        response.drag_delta()
    } else {
        Vec2::ZERO
    }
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

fn open_name(rows: &[crate::shell::Named], open: Option<usize>) -> Option<String> {
    open.and_then(|index| rows.get(index).map(|row| row.name.clone()))
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn asset_group(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "exr" | "tga" => "Pictures",
        "wav" | "ogg" | "mp3" | "flac" => "Sounds",
        "json" | "toml" | "txt" | "csv" => "Data",
        "gltf" | "glb" | "fbx" | "obj" => "Meshes",
        "anim" => "Animation",
        "mat" | "material" => "Materials",
        _ => "Data",
    }
}

fn is_picture(path: &str) -> bool {
    asset_group(path) == "Pictures"
}

fn is_sound(path: &str) -> bool {
    asset_group(path) == "Sounds"
}

fn change_kind(row: &crate::shell::ChangeRow) -> &'static str {
    let status = row.status.to_lowercase();
    if status.contains("batch") {
        "batch"
    } else if status.contains("engine") || row.area.to_lowercase().contains("engine") {
        "engine"
    } else {
        "edit"
    }
}

fn fit_aspect(area: Rect, aspect: f32) -> (f32, f32) {
    if area.width() <= 1.0 || area.height() <= 1.0 {
        return (1.0, 1.0);
    }
    let mut width = area.width();
    let mut height = width / aspect.max(0.1);
    if height > area.height() {
        height = area.height();
        width = height * aspect;
    }
    (width, height)
}

fn text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(size), FOREGROUND)
        .size()
        .x
}

fn ellipsize(ui: &egui::Ui, text: &str, size: f32, max: f32) -> String {
    if text_width(ui, text, size) <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().collect();
    while cut.chars().count() > 1 && text_width(ui, &format!("{cut}…"), size) > max {
        cut.pop();
    }
    format!("{cut}…")
}

fn slice_chars(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}
