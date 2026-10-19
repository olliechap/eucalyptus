//! The level outliner: the open level's actors by folder and parent, with search, hide, lock and
//! isolate, drawn a screenful of rows at a time.

use std::collections::BTreeSet;

use egui::{pos2, vec2, Align2, Color32, CursorIcon, Rect, Sense, Stroke, Ui, Vec2};
use euc_editor_world::edit;
use euc_editor_world::outliner::{OutlinerFilter, OutlinerRow, RowKind};

use super::level;
use crate::icons::{self, Icon};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets;

const ROW: f32 = 26.0;

/// What a click on the outliner asked for, applied after the rows are drawn.
enum Action {
    Select(Vec<u64>),
    Toggle(u64),
    /// Shift-click: the actor rows between two rows.
    Range(usize, usize),
    Open(String),
    Hide(u64),
    Lock(u64),
    Frame(u64),
    Edit(euc_editor_world::WorldEdit),
    Isolate(Vec<u64>),
    EndIsolate,
}

fn icon_for(row: &OutlinerRow) -> Icon {
    match row.type_name {
        "Folder" => Icon::Folder,
        "Group" => Icon::Layers,
        "Light" => Icon::Contrast,
        "Marker" => Icon::Flag,
        "Prefab" => Icon::Layers,
        "Mesh" => Icon::Mesh,
        "Collider" => Icon::Data,
        _ => Icon::Data,
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let settings = level::settings(studio);
    if studio.world.level.is_none() {
        ui.add_space(8.0);
        widgets::section(ui, "LEVEL");
        widgets::paragraph(
            ui,
            "No level open. Pick one in the viewport's level list, or start one with New level.",
            p.text3,
        );
        return;
    }
    let width = ui.available_width();
    ui.add_space(4.0);
    let search = widgets::search_field(
        ui,
        &mut studio.world.search,
        "Search: name, type:Light, tag:prop, name:\"Box A\"",
        width,
    );
    let filter = OutlinerFilter::parse(&studio.world.search);
    let order = level::selected(studio);
    let selected: BTreeSet<u64> = order.iter().copied().collect();
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    let outliner = &mut studio.world.outliner;
    outliner.set_bucket_size(settings.outliner_bucket_size);
    outliner.set_filter(filter.clone());
    outliner.update(&level.doc);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let summary = if filter.is_empty() {
            format!("{} actors", level.doc.len())
        } else {
            format!("{} of {} match", outliner.matches(), level.doc.len())
        };
        ui.label(egui::RichText::new(summary).size(size::TINY).color(p.text3));
        if let Some(isolated) = &level.isolated {
            ui.label(
                egui::RichText::new(format!("· isolating {}", isolated.len()))
                    .size(size::TINY)
                    .color(p.accent),
            );
        }
    });
    if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        studio.world.search.clear();
    }
    ui.add_space(2.0);
    let mut action = None;
    // A selection made elsewhere (the viewport, an agent) opens and scrolls to its row.
    // The revealed actor stays while it is selected, so adding to a selection does not jump.
    let primary = match studio.world.revealed {
        Some(guid) if selected.contains(&guid) => Some(guid),
        _ => order.last().copied(),
    };
    let mut scroll_to = None;
    if primary != studio.world.revealed {
        studio.world.revealed = primary;
        if let Some(guid) = primary {
            if let Some(index) = outliner.reveal(&level.doc, guid) {
                if !studio.world.outliner_rows.contains(&index) {
                    scroll_to = Some(index);
                }
            }
        }
    }
    let total = outliner.total_rows();
    let anchor = studio.world.anchor;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("world-level-outliner")
        .auto_shrink([false, false]);
    if let Some(index) = scroll_to {
        area = area.vertical_scroll_offset(
            (index as f32 - 3.0).max(0.0) * (ROW + ui.spacing().item_spacing.y),
        );
    }
    let mut shown = 0..0;
    area.show_rows(ui, ROW, total, |ui, range| {
        shown = range.clone();
        let first = range.start;
        for (offset, row) in outliner.visible_rows(range).iter().enumerate() {
            let index = first + offset;
            let searching = !filter.is_empty();
            if let Some(a) = row_ui(ui, row, index, anchor, searching, level, &selected, &p) {
                action = Some(a);
            }
        }
    });
    studio.world.outliner_rows = shown;
    if total == 0 {
        widgets::paragraph(
            ui,
            if filter.is_empty() {
                "The level is empty. Drag a mesh from Content into the viewport to place it."
            } else {
                "Nothing matches the search."
            },
            p.text3,
        );
    }
    let Some(action) = action else {
        return;
    };
    let outliner = &mut studio.world.outliner;
    match action {
        Action::Select(guids) => {
            studio.world.anchor = guids
                .first()
                .and_then(|g| outliner.index_of(*g))
                .or(studio.world.anchor);
            select(studio, &guids, "selection.set");
        }
        Action::Range(from, to) => {
            let guids = outliner.actors_between(from, to);
            select(studio, &guids, "selection.set");
        }
        Action::Toggle(guid) => {
            studio.world.anchor = outliner.index_of(guid);
            select(studio, &[guid], "selection.toggle");
        }
        Action::Open(key) => outliner.toggle(&key),
        Action::Edit(edit) => {
            super::apply(studio, Some(ui.ctx()), edit);
        }
        view => {
            if let Some(level) = studio.world.level.as_mut() {
                match view {
                    Action::Hide(guid) => flip(&mut level.hidden, guid),
                    Action::Lock(guid) => flip(&mut level.locked, guid),
                    Action::Frame(guid) => {
                        if let Some((centre, radius)) = level.bounds_of(&[guid]) {
                            level.camera.focus(centre, radius);
                        }
                    }
                    Action::Isolate(guids) => level.isolated = Some(guids.into_iter().collect()),
                    Action::EndIsolate => level.isolated = None,
                    _ => {}
                }
            }
        }
    }
}

fn flip(set: &mut BTreeSet<u64>, guid: u64) {
    if !set.remove(&guid) {
        set.insert(guid);
    }
}

/// Selects entities through the shell, so the inspector and the viewport follow.
pub fn select(studio: &mut Studio, guids: &[u64], command: &str) {
    let items: Vec<serde_json::Value> = guids
        .iter()
        .map(|g| serde_json::json!({"kind": "entity", "entity": g}))
        .collect();
    // The shell's toggle takes one item at a time.
    if command == "selection.toggle" {
        for item in items {
            studio.run(Command::Edit(
                command.into(),
                serde_json::json!({ "item": item }),
            ));
        }
        return;
    }
    studio.run(Command::Edit(
        command.into(),
        serde_json::json!({ "items": items }),
    ));
}

#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &mut Ui,
    row: &OutlinerRow,
    index: usize,
    anchor: Option<usize>,
    searching: bool,
    level: &super::Level,
    selected: &BTreeSet<u64>,
    p: &theme::Palette,
) -> Option<Action> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let id = ui.id().with(("outliner-row", &row.key));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let guid = match row.kind {
        RowKind::Actor(guid) => Some(guid),
        _ => None,
    };
    let is_selected = guid.is_some_and(|g| selected.contains(&g));
    let hidden = guid.is_some_and(|g| level.hidden.contains(&g));
    let locked = guid.is_some_and(|g| level.locked.contains(&g));
    let painter = ui.painter();
    if is_selected {
        painter.rect_filled(rect, radius::CONTROL, p.selected);
    } else if response.hovered() {
        painter.rect_filled(rect, radius::CONTROL, p.hover);
    }
    // Dropping a dragged actor here makes it a child of this row's actor, or moves it to this
    // folder at the top level.
    let mut action = None;
    if let Some(dragged) = response.dnd_hover_payload::<u64>() {
        if Some(*dragged) != guid {
            painter.rect_stroke(
                rect,
                radius::CONTROL,
                Stroke::new(1.5, p.accent),
                egui::StrokeKind::Inside,
            );
        }
    }
    if let Some(dragged) = response.dnd_release_payload::<u64>() {
        let dragged = *dragged;
        let planned = match row.kind {
            RowKind::Actor(target) if target != dragged => {
                edit::set_meta(&level.doc, dragged, None, Some(Some(target)), None)
            }
            RowKind::Folder => {
                let folder = row.key.strip_prefix("f:").unwrap_or_default();
                edit::set_meta(&level.doc, dragged, None, Some(None), Some(folder))
            }
            _ => Err(euc_editor_world::WorldEditorError::Invalid(String::new())),
        };
        if let Ok(planned) = planned {
            action = Some(Action::Edit(planned));
        }
    }
    let x = rect.left() + 4.0 + row.depth as f32 * 12.0;
    if let Some(open) = row.open {
        let center = pos2(x + 8.0, rect.center().y);
        let points = if open {
            vec![
                center + vec2(-3.5, -1.5),
                center + vec2(0.0, 2.0),
                center + vec2(3.5, -1.5),
            ]
        } else {
            vec![
                center + vec2(-1.5, -3.5),
                center + vec2(2.0, 0.0),
                center + vec2(-1.5, 3.5),
            ]
        };
        painter.add(egui::Shape::line(points, Stroke::new(1.4, p.text3)));
    }
    let dim = hidden
        || (level.isolated.is_some() && guid.is_some_and(|g| level.options().hidden.contains(&g)));
    let text_color = if is_selected {
        p.text
    } else if dim || (searching && !row.matched) {
        p.text3
    } else {
        p.text2
    };
    icons::paint(
        painter,
        Rect::from_center_size(pos2(x + 25.0, rect.center().y), Vec2::splat(14.0)),
        icon_for(row),
        if is_selected { p.accent } else { p.text3 },
    );
    let mut label = row.label.clone();
    if row.part {
        label.push_str("  ·  prefab part");
    }
    // Hide and lock at the right, shown on hover or when on.
    let eye = Rect::from_center_size(
        pos2(rect.right() - 14.0, rect.center().y),
        Vec2::splat(20.0),
    );
    let lock = Rect::from_center_size(
        pos2(rect.right() - 36.0, rect.center().y),
        Vec2::splat(20.0),
    );
    let right = if guid.is_some() {
        lock.left() - 4.0
    } else {
        rect.right() - 8.0
    };
    let galley = painter.layout_no_wrap(label, theme::body(size::SMALL + 0.5), text_color);
    let clip = Rect::from_min_max(pos2(x + 38.0, rect.top()), pos2(right, rect.bottom()));
    painter.with_clip_rect(clip).galley(
        pos2(x + 38.0, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    if guid.is_none() {
        painter.text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            crate::pages::content::thousands(row.count),
            theme::body(size::TINY),
            p.text3,
        );
    }
    if let Some(guid) = guid {
        let show_icons = response.hovered() || hidden || locked;
        let hover_eye = ui.rect_contains_pointer(eye);
        let hover_lock = ui.rect_contains_pointer(lock);
        if show_icons {
            paint_eye(
                painter,
                eye.center(),
                !hidden,
                if hover_eye { p.text } else { p.text3 },
            );
            icons::paint(
                painter,
                Rect::from_center_size(lock.center(), Vec2::splat(13.0)),
                Icon::Lock,
                if locked {
                    p.accent
                } else if hover_lock {
                    p.text
                } else {
                    Color32::from_rgba_unmultiplied(p.text3.r(), p.text3.g(), p.text3.b(), 110)
                },
            );
        }
        if response.drag_started() && !locked {
            response.dnd_set_drag_payload(guid);
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if response.clicked() {
            let modifiers = ui.input(|i| i.modifiers);
            action = Some(if hover_eye {
                Action::Hide(guid)
            } else if hover_lock {
                Action::Lock(guid)
            } else if modifiers.shift {
                // From the last clicked row to this one.
                match anchor {
                    Some(from) => Action::Range(from, index),
                    None => Action::Select(vec![guid]),
                }
            } else if modifiers.command {
                Action::Toggle(guid)
            } else {
                Action::Select(vec![guid])
            });
        }
        if response.double_clicked() {
            action = Some(Action::Frame(guid));
        }
        let tip = format!("{} · {}", row.type_name, euc_editor_world::guid_text(guid));
        let response = response.on_hover_text(tip);
        response.context_menu(|ui| {
            if let Some(a) = context_menu(ui, level, guid, selected) {
                action = Some(a);
            }
        });
        if row.open.is_some() && arrow_clicked(ui, &response, x) {
            action = Some(Action::Open(row.key.clone()));
        }
    } else if response.clicked() {
        action = Some(Action::Open(row.key.clone()));
    }
    action
}

fn arrow_clicked(ui: &Ui, response: &egui::Response, x: f32) -> bool {
    response.clicked()
        && ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|pos| pos.x < x + 16.0)
}

fn paint_eye(painter: &egui::Painter, center: egui::Pos2, open: bool, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    let w = 7.0;
    let h = 4.0;
    let top: Vec<egui::Pos2> = (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0 * std::f32::consts::PI;
            center + vec2(-w * t.cos(), -h * t.sin())
        })
        .collect();
    let bottom: Vec<egui::Pos2> = top
        .iter()
        .map(|q| pos2(q.x, 2.0 * center.y - q.y))
        .collect();
    painter.add(egui::Shape::line(top, stroke));
    painter.add(egui::Shape::line(bottom, stroke));
    if open {
        painter.circle_filled(center, 1.8, color);
    } else {
        painter.line_segment(
            [center + vec2(-w, h + 1.0), center + vec2(w, -h - 1.0)],
            stroke,
        );
    }
}

/// The right-click menu of an actor row.
fn context_menu(
    ui: &mut Ui,
    level: &super::Level,
    guid: u64,
    selected: &BTreeSet<u64>,
) -> Option<Action> {
    let targets: Vec<u64> = if selected.contains(&guid) {
        selected.iter().copied().collect()
    } else {
        vec![guid]
    };
    let mut action = None;
    if ui.button("Frame in viewport").clicked() {
        action = Some(Action::Frame(guid));
    }
    if ui.button("Duplicate").clicked() {
        action = Some(Action::Edit(edit::duplicate(
            &level.doc,
            &targets,
            euc_editor_world::Vec3d::new(0.5, 0.0, 0.0),
        )));
    }
    if ui.button("Delete").clicked() {
        action = Some(Action::Edit(edit::delete(&level.doc, &targets)));
    }
    ui.separator();
    match &level.isolated {
        Some(_) => {
            if ui.button("Stop isolating").clicked() {
                action = Some(Action::EndIsolate);
            }
        }
        None => {
            if ui
                .button("Isolate")
                .on_hover_text("Draw only these and their children")
                .clicked()
            {
                action = Some(Action::Isolate(targets.clone()));
            }
        }
    }
    let actor = level.doc.actor(guid)?;
    if actor.parent.is_some()
        && actor.member.is_none()
        && ui.button("Move to the top level").clicked()
    {
        if let Ok(planned) = edit::set_meta(&level.doc, guid, None, Some(None), None) {
            action = Some(Action::Edit(planned));
        }
    }
    if action.is_some() {
        ui.close();
    }
    action
}
