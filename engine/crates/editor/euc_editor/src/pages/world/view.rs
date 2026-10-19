//! The Level tab of the viewport panel: the toolbar, the GPU-drawn level with its overlay, and
//! the camera.
//!
//! Camera: hold the right mouse button to look, with W A S D to fly and Q E down and up (Shift
//! is faster; the wheel changes speed while flying). Alt and the left button orbit, the middle
//! button pans, Alt and the right button or the wheel zoom. F frames the selection.

use std::collections::BTreeSet;

use egui::{pos2, vec2, Align, Align2, Color32, Key, Layout, Rect, Sense, Stroke, Ui, UiBuilder};
use euc_editor_world::overlay::{self, OverlayInput};
use euc_editor_world::{edit, FlyInput, LevelPath, Vec3d, ViewMode};

use super::level::{self, Gpu, Level, PlaceMode, Tool};
use crate::icons::Icon;
use crate::studio::Studio;
use crate::theme::{self, size};
use crate::widgets::{self, Tone};

/// How the camera is being moved, kept between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Nav {
    #[default]
    Idle,
    Fly,
    Orbit,
    Pan,
    Zoom,
}

fn color(c: overlay::Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// The toolbar above the level: which level, save, view mode and the lighting preview.
pub fn toolbar(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let levels = super::levels(studio);
    let title = studio
        .world
        .level
        .as_ref()
        .map_or_else(|| "No level open".to_string(), Level::title);
    let mut open: Option<LevelPath> = None;
    egui::ComboBox::from_id_salt("world_level")
        .selected_text(title)
        .width(160.0)
        .show_ui(ui, |ui| {
            if levels.is_empty() {
                ui.label("No levels under world/<world>/cells/ yet");
            }
            for path in &levels {
                let current = studio
                    .world
                    .level
                    .as_ref()
                    .and_then(|l| l.doc.path.as_ref())
                    == Some(path);
                if ui.selectable_label(current, path.label()).clicked() && !current {
                    open = Some(path.clone());
                }
            }
        });
    if let Some(path) = open {
        super::open_level(studio, path);
    }
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    let dirty = level.doc.is_dirty();
    let (save, revert) = ui
        .add_enabled_ui(dirty, |ui| {
            ui.horizontal(|ui| {
                let save = widgets::icon_button(
                    ui,
                    Icon::Check,
                    if dirty {
                        "Save: writes the actors that changed, one file each (Ctrl S)"
                    } else {
                        "Nothing to save: no change since the level was opened or saved"
                    },
                );
                let revert = widgets::icon_button(
                    ui,
                    Icon::Refresh,
                    if dirty {
                        "Revert: opens the level again from disk, dropping the changes since the last save"
                    } else {
                        "Nothing to revert: no change since the level was opened or saved"
                    },
                );
                (save.clicked(), revert.clicked())
            })
            .inner
        })
        .inner;
    if save {
        super::save_level(studio);
    } else if revert {
        super::revert_level(studio);
    }
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    let mut save_sun = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let mut mode = level.mode;
        egui::ComboBox::from_id_salt("world_view_mode")
            .selected_text(mode.label())
            .width(96.0)
            .show_ui(ui, |ui| {
                for option in ViewMode::ALL {
                    ui.selectable_value(&mut mode, option, option.label());
                }
            })
            .response
            .on_hover_text("View mode (world_editor.view_mode)");
        level.mode = mode;
        ui.add_space(4.0);
        let response = widgets::icon_button(
            ui,
            Icon::Contrast,
            "Lighting preview: the sun's time of day and the night, without changing the level",
        );
        egui::Popup::menu(&response)
            .width(260.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(260.0);
                ui.set_min_width(260.0);
                ui.spacing_mut().slider_width = 190.0;
                widgets::section(ui, "LIGHTING PREVIEW");
                let mut scrub = level.preview.hour.is_some();
                ui.horizontal(|ui| {
                    widgets::switch(ui, &mut scrub);
                    ui.label("Time of day");
                });
                let mut hour = level.preview.hour.unwrap_or(14.0);
                ui.add_enabled_ui(scrub, |ui| {
                    ui.add(
                        egui::Slider::new(&mut hour, 0.0..=24.0)
                            .suffix(" h")
                            .step_by(0.25),
                    );
                });
                level.preview.hour = scrub.then_some(hour);
                ui.horizontal(|ui| {
                    widgets::switch(ui, &mut level.preview.night);
                    ui.label("Preview at night");
                });
                widgets::paragraph(
                    ui,
                    "The preview never changes the level. Save sun moves the level's sun to the previewed direction, as one undo step.",
                    p.text3,
                );
                let can_save = level.preview.hour.is_some();
                ui.add_enabled_ui(can_save, |ui| {
                    if widgets::button(ui, Tone::Secondary, None, "Save sun")
                        .on_disabled_hover_text("Turn on Time of day to choose a sun direction first")
                        .clicked()
                    {
                        save_sun = level.preview.hour;
                    }
                });
            });
    });
    if let Some(hour) = save_sun {
        super::save_sun(studio, hour);
    }
}

/// The level view: the image, the overlay and the camera.
pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let area = ui.available_rect_before_wrap();
    if studio.world.level.is_none() {
        let mut child = ui.new_child(UiBuilder::new().max_rect(area));
        empty(&mut child, studio);
        ui.allocate_rect(area, Sense::hover());
        return;
    }
    let ctx = ui.ctx().clone();
    let device = studio.world.device.clone();
    let settings = level::settings(studio);
    let order = level::selected(studio);
    let selected: BTreeSet<u64> = order.iter().copied().collect();
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    // An undo or a delete can take away the instance open for editing.
    if level
        .open_prefab
        .is_some_and(|root| level.doc.actor(root).is_none_or(|a| a.prefab.is_none()))
    {
        level.open_prefab = None;
    }
    let response = ui.allocate_rect(area, Sense::click_and_drag());
    studio.world.view_rect = Some(area);
    let size = [
        (area.width().max(16.0)) as u32,
        (area.height().max(16.0)) as u32,
    ];
    navigate(
        ui,
        &response,
        level,
        &settings,
        &selected,
        &mut studio.world.nav,
    );
    let navigating = studio.world.nav != Nav::Idle;
    let mut tool = if level.tool == Tool::Place {
        super::tools::place(
            ui,
            &response,
            level,
            &mut studio.world.stroke,
            &settings,
            navigating,
        )
    } else {
        super::tools::run(
            ui,
            &response,
            level,
            &mut studio.world.drag,
            &settings,
            &order,
            navigating,
        )
    };
    // A mesh dragged in from Content: show where it lands, place it on release.
    let rel = |p: egui::Pos2| [f64::from(p.x - area.left()), f64::from(p.y - area.top())];
    let dragged_in = response.dnd_hover_payload::<super::PlaceAsset>();
    let dropped = response.dnd_release_payload::<super::PlaceAsset>();
    if let Some(asset) = dropped.as_ref().or(dragged_in.as_ref()) {
        // Not `response.hover_pos()`: egui counts nothing as hovered while another widget drags.
        if let Some(at) = ui.input(|i| i.pointer.latest_pos()).map(rel) {
            let ray = level.camera.ray(
                at[0],
                at[1],
                f64::from(area.width()),
                f64::from(area.height()),
            );
            level.physics(&BTreeSet::new());
            let source = euc_editor_world::placement::Source::parse(&asset.0)
                .unwrap_or_else(|| euc_editor_world::placement::Source::Mesh(asset.0.clone()));
            if dropped.is_some() {
                tool.consumed = true;
                let align = super::tools::snap(level, &settings).align_to_normal;
                match euc_editor_world::placement::place(
                    &level.doc,
                    level.physics_ref(),
                    &source,
                    &ray,
                    align,
                ) {
                    Ok(planned) => tool.commit = Some(planned),
                    Err(error) => tool.problem = Some(error.to_string()),
                }
            } else {
                tool.brush = level
                    .physics_ref()
                    .and_then(|p| p.raycast(&ray, 1.0e5))
                    .map(|h| (h.position, 0.3));
                tool.readout = Some(format!("Drop to place {}", source.name()));
            }
        }
    }
    let picked = if tool.consumed {
        studio.world.marquee = None;
        None
    } else {
        pointer_selection(
            ui,
            &response,
            level,
            &mut studio.world.marquee,
            studio.world.nav,
        )
    };
    level.render(&ctx, device.as_ref(), size);
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 10, Color32::from_rgb(24, 26, 30));
    match (&level.gpu, &level.texture) {
        (Gpu::Ready(_), Some(texture)) => {
            let shade = (level.mode.image_brightness() * 255.0) as u8;
            painter.image(
                texture.id(),
                area,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::from_gray(shade),
            );
        }
        (Gpu::Failed(error), _) => {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                format!("The GPU viewport did not start: {error}"),
                theme::body(size::SMALL),
                p.danger,
            );
        }
        _ => {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "The viewport draws with the studio window's GPU. The outliner and inspector still work.",
                theme::body(size::SMALL),
                Color32::from_gray(170),
            );
        }
    }
    // The overlay, in the same pixels the frame was drawn at.
    let hidden = level.options().hidden;
    let drawn = overlay::build(
        &level.doc,
        &OverlayInput {
            camera: &level.camera,
            width: f64::from(area.width()),
            height: f64::from(area.height()),
            mode: level.mode,
            frame: level.frame.as_ref(),
            viewport: level.viewport(),
            selected: &selected,
            hidden: &hidden,
            grid: true,
        },
    );
    let mut drawn = drawn;
    if let Some((centre, radius)) = tool.brush {
        brush_ring(&level.camera, area, centre, radius, &mut drawn);
    }
    if let Some(gizmo) = tool.gizmo {
        let view = euc_editor_world::gizmo::View {
            camera: &level.camera,
            size: [f64::from(area.width()), f64::from(area.height())],
        };
        gizmo.draw(&view, tool.hot, &mut drawn);
    }
    paint_overlay(&painter, area, &drawn);
    if let (Some(text), Some(at)) = (
        &tool.readout,
        response
            .hover_pos()
            .or(ui.input(|i| i.pointer.latest_pos())),
    ) {
        let galley = painter.layout_no_wrap(text.clone(), theme::body(size::SMALL), Color32::WHITE);
        let mut rect = Rect::from_min_size(at + vec2(16.0, 14.0), galley.size() + vec2(12.0, 6.0));
        // Kept inside the view.
        let over = (rect.right() - (area.right() - 6.0)).max(0.0);
        rect = rect.translate(vec2(-over, 0.0));
        painter.rect_filled(rect, 4, Color32::from_black_alpha(190));
        painter.galley(rect.min + vec2(6.0, 3.0), galley, Color32::WHITE);
    }
    if let (Some(start), Some(now)) = (
        studio.world.marquee,
        response
            .hover_pos()
            .or(ui.input(|i| i.pointer.latest_pos())),
    ) {
        let rect = Rect::from_two_pos(start, now).intersect(area);
        painter.rect_filled(rect, 0, Color32::from_rgba_unmultiplied(90, 160, 255, 30));
        painter.rect_stroke(
            rect,
            0,
            Stroke::new(1.0, Color32::from_rgb(110, 175, 255)),
            egui::StrokeKind::Inside,
        );
    }
    status(&painter, area, level, &settings);
    if let Some(root) = level.open_prefab {
        let name = level
            .doc
            .actor(root)
            .map_or("the prefab", |a| a.name.as_str());
        let galley = painter.layout(
            format!("Editing {name} in place: the rest of the level is dimmed. Close it in the inspector, or press Escape with nothing selected."),
            theme::body(size::SMALL),
            Color32::WHITE,
            area.width() - 32.0,
        );
        let rect = Rect::from_min_size(
            pos2(
                area.left() + 8.0,
                area.bottom() - 34.0 - galley.size().y - 8.0,
            ),
            galley.size() + vec2(16.0, 8.0),
        );
        painter.rect_filled(rect, 6, Color32::from_rgba_unmultiplied(30, 80, 60, 225));
        painter.galley(rect.min + vec2(8.0, 4.0), galley, Color32::WHITE);
    }
    if level.tool != Tool::Select {
        tool_options(ui, area, level, &settings);
    }
    if let Some(error) = &level.error {
        painter.text(
            area.center_top() + vec2(0.0, 16.0),
            Align2::CENTER_TOP,
            error,
            theme::body(size::SMALL),
            p.danger,
        );
    }
    if let Some(problem) = tool.problem {
        studio.toast(problem);
    }
    if let Some(commit) = tool.commit {
        super::apply(studio, Some(&ctx), commit);
    }
    if let Some(picked) = picked {
        let (command, guids) = match picked {
            Picked::Set(guids) => ("selection.set", guids),
            Picked::Add(guids) => ("selection.add", guids),
            Picked::Toggle(guids) => ("selection.toggle", guids),
        };
        if guids.is_empty() && command == "selection.set" {
            if !selected.is_empty() {
                studio.run(crate::studio::Command::Edit(
                    "selection.clear".into(),
                    serde_json::json!({}),
                ));
            }
        } else if !guids.is_empty() {
            super::outline::select(studio, &guids, command);
        }
    }
}

/// A selection change from a click or a marquee in the view.
enum Picked {
    Set(Vec<u64>),
    Add(Vec<u64>),
    Toggle(Vec<u64>),
}

/// Click to select the actor under the pointer (Shift adds, Ctrl toggles); drag on empty view
/// to select by marquee. Alt and the camera buttons belong to navigation.
fn pointer_selection(
    ui: &Ui,
    response: &egui::Response,
    level: &mut Level,
    marquee: &mut Option<egui::Pos2>,
    nav: Nav,
) -> Option<Picked> {
    let area = response.rect;
    let modifiers = ui.input(|i| i.modifiers);
    if nav != Nav::Idle || modifiers.alt {
        *marquee = None;
        return None;
    }
    let size = [f64::from(area.width()), f64::from(area.height())];
    let rel = |p: egui::Pos2| [f64::from(p.x - area.left()), f64::from(p.y - area.top())];
    let wrap = |guids: Vec<u64>| {
        if modifiers.shift {
            Picked::Add(guids)
        } else if modifiers.command {
            Picked::Toggle(guids)
        } else {
            Picked::Set(guids)
        }
    };
    if response.drag_started_by(egui::PointerButton::Primary) {
        *marquee = ui.input(|i| i.pointer.press_origin());
    }
    if let Some(start) = *marquee {
        let released = !ui.input(|i| i.pointer.primary_down());
        if released {
            *marquee = None;
            let end = ui.input(|i| i.pointer.latest_pos()).unwrap_or(start);
            if start.distance(end) < 3.0 {
                return None;
            }
            return Some(wrap(level.marquee(rel(start), rel(end), size)));
        }
        return None;
    }
    if response.clicked_by(egui::PointerButton::Primary) {
        let pos = response.interact_pointer_pos()?;
        let hit = level.pick(rel(pos), size);
        return Some(wrap(hit.into_iter().collect()));
    }
    None
}

/// Paints overlay lines, discs and labels with their origin at `area`'s corner.
pub fn paint_overlay(painter: &egui::Painter, area: Rect, overlay: &overlay::Overlay) {
    let at = |p: [f32; 2]| area.min + vec2(p[0], p[1]);
    for line in &overlay.lines {
        painter.line_segment(
            [at(line.a), at(line.b)],
            Stroke::new(line.width, color(line.color)),
        );
    }
    for disc in &overlay.discs {
        if disc.filled {
            painter.circle_filled(at(disc.at), disc.radius, color(disc.color));
        } else {
            painter.circle_stroke(
                at(disc.at),
                disc.radius,
                Stroke::new(2.0, color(disc.color)),
            );
        }
    }
    for label in &overlay.labels {
        painter.text(
            at(label.at),
            Align2::LEFT_BOTTOM,
            &label.text,
            theme::body(size::TINY),
            color(label.color),
        );
    }
}

/// The line along the bottom: mode, light, counts and how to move.
fn status(
    painter: &egui::Painter,
    area: Rect,
    level: &Level,
    settings: &euc_editor_world::WorldEditorSettings,
) {
    let mut parts = vec![level.mode.label().to_string()];
    if let Some(viewport) = level.viewport() {
        let lit = viewport.lit_by();
        match lit.sun {
            Some((_, lux)) if lit.default_sun => parts.push(format!("editor sun {lux:.0} lux")),
            Some((_, lux)) => parts.push(format!("sun {lux:.0} lux")),
            None if level.preview.night => parts.push("night".into()),
            None => parts.push("sun below the horizon".into()),
        }
        if lit.lamps > 0 {
            let s = if lit.lamps == 1 { "" } else { "s" };
            parts.push(format!("{} lamp{s}", lit.lamps));
        }
    }
    parts.push(format!("{} actors", level.doc.len()));
    parts.push(format!(
        "camera {}",
        settings.units.format(level.camera.position.y)
    ));
    let text = parts.join(" · ");
    let bar = Rect::from_min_max(pos2(area.left(), area.bottom() - 26.0), area.max);
    // Dark enough that the text reads over a sunlit floor.
    painter.rect_filled(bar, 0, Color32::from_black_alpha(190));
    let facts = painter.layout_no_wrap(text, theme::body(size::TINY), Color32::from_gray(225));
    let room = bar.width() - facts.size().x - 30.0;
    painter.galley(
        pos2(bar.left() + 10.0, bar.center().y - facts.size().y / 2.0),
        facts,
        Color32::from_gray(225),
    );
    // The longest hint that fits beside the facts.
    for hint in [
        "Right drag + WASD to fly · Alt drag to orbit · middle drag to pan · wheel to zoom · F to frame",
        "Right drag + WASD fly · Alt drag orbit · F frame",
        "F to frame",
    ] {
        let galley = painter.layout_no_wrap(hint.into(), theme::body(size::TINY), Color32::from_gray(170));
        if galley.size().x <= room {
            painter.galley(
                pos2(bar.right() - 10.0 - galley.size().x, bar.center().y - galley.size().y / 2.0),
                galley,
                Color32::from_gray(170),
            );
            break;
        }
    }
}

/// Camera moves from the mouse and keys.
fn navigate(
    ui: &Ui,
    response: &egui::Response,
    level: &mut Level,
    settings: &euc_editor_world::WorldEditorSettings,
    selected: &BTreeSet<u64>,
    nav: &mut Nav,
) {
    let (pressed_secondary, pressed_primary, pressed_middle, down_any, alt, delta, scroll, dt) = ui
        .input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Secondary),
                i.pointer.button_pressed(egui::PointerButton::Primary),
                i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.any_down(),
                i.modifiers.alt,
                i.pointer.delta(),
                i.smooth_scroll_delta.y,
                i.stable_dt.min(0.1),
            )
        });
    if response.hovered() {
        if pressed_secondary {
            *nav = if alt { Nav::Zoom } else { Nav::Fly };
        } else if pressed_middle {
            *nav = Nav::Pan;
        } else if pressed_primary && alt {
            *nav = Nav::Orbit;
        }
    }
    if !down_any {
        *nav = Nav::Idle;
    }
    let (dx, dy) = (f64::from(delta.x), f64::from(delta.y));
    match *nav {
        Nav::Fly => {
            level.camera.look(dx, dy);
            let keys = ui.input(|i| {
                let axis = |pos: Key, neg: Key| {
                    f64::from(i.key_down(pos) as u8) - f64::from(i.key_down(neg) as u8)
                };
                FlyInput {
                    forward: axis(Key::W, Key::S),
                    right: axis(Key::D, Key::A),
                    up: axis(Key::E, Key::Q),
                    fast: i.modifiers.shift,
                }
            });
            level
                .camera
                .fly(keys, f64::from(dt), settings.camera_speed_scale);
            if scroll != 0.0 {
                level.camera.change_speed(f64::from(scroll) / 50.0);
            }
            ui.ctx().request_repaint();
        }
        Nav::Orbit => level.camera.orbit(dx, dy),
        Nav::Pan => level.camera.pan(dx, dy, f64::from(response.rect.height())),
        Nav::Zoom => level.camera.zoom(-dy / 40.0),
        Nav::Idle => {
            if response.hovered() && scroll != 0.0 {
                level.camera.zoom(f64::from(scroll) / 50.0);
            }
        }
    }
    let wants_keys = ui.ctx().egui_wants_keyboard_input();
    if response.hovered() && !wants_keys && ui.input(|i| i.key_pressed(Key::F)) {
        let guids: Vec<u64> = if selected.is_empty() {
            level.doc.actors().map(|a| a.guid).collect()
        } else {
            selected.iter().copied().collect()
        };
        if let Some((centre, radius)) = level.bounds_of(&guids) {
            level.camera.focus(centre, radius);
        }
    }
}

/// No level open: the levels on disk and how to start one.
fn empty(ui: &mut Ui, studio: &mut Studio) {
    let levels = super::levels(studio);
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.25);
        widgets::empty_state(
            ui,
            Icon::World,
            "No level open",
            if levels.is_empty() {
                "Levels live in world/<world>/cells/<level>/, one file per actor. Start one with New level."
            } else {
                "Pick a level to open it, or start one with New level."
            },
        );
        ui.add_space(8.0);
        for path in levels.into_iter().take(8) {
            if widgets::button(ui, Tone::Secondary, Some(Icon::World), &format!("Open {}", path.label())).clicked() {
                super::open_level(studio, path);
            }
        }
    });
}

/// Level shortcuts while World shows the open level: Ctrl S saves; Q W E R pick the tool;
/// Delete removes; Ctrl D duplicates; Ctrl C and Ctrl V copy and paste; the arrow keys nudge
/// (Page Up and Page Down for up and down); Escape clears the selection, then closes an open
/// prefab.
pub fn shortcuts(ctx: &egui::Context, studio: &mut Studio) {
    // A gizmo drag has the keyboard for typed numbers and Escape.
    if ctx.egui_wants_keyboard_input()
        || studio.finder.open
        || studio.world.drag.is_some()
        || studio.world.stroke.is_some()
    {
        return;
    }
    let save = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::S);
    if ctx.input_mut(|i| i.consume_shortcut(&save)) {
        super::save_level(studio);
        return;
    }
    let duplicate = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::D);
    let duplicate = ctx.input_mut(|i| i.consume_shortcut(&duplicate));
    let (copy, cut, paste) = ctx.input(|i| {
        let mut copy = false;
        let mut cut = false;
        let mut paste = None;
        for event in &i.events {
            match event {
                egui::Event::Copy => copy = true,
                egui::Event::Cut => cut = true,
                egui::Event::Paste(text) => paste = Some(text.clone()),
                _ => {}
            }
        }
        (copy, cut, paste)
    });
    let plain = |key: Key| ctx.input(|i| i.modifiers.is_none() && i.key_pressed(key));
    let flying = studio.world.nav != Nav::Idle;
    let selected = level::selected(studio);
    let settings = level::settings(studio);
    if !flying {
        for (key, tool) in [
            (Key::Q, Tool::Select),
            (Key::W, Tool::Move),
            (Key::E, Tool::Rotate),
            (Key::R, Tool::Scale),
            (Key::P, Tool::Place),
        ] {
            if plain(key) {
                if let Some(level) = studio.world.level.as_mut() {
                    level.tool = tool;
                }
            }
        }
    }
    if selected.is_empty() && plain(Key::Escape) {
        if let Some(level) = studio.world.level.as_mut() {
            level.open_prefab = None;
        }
    }
    let Some(level) = studio.world.level.as_ref() else {
        return;
    };
    let movable: Vec<u64> = selected
        .iter()
        .copied()
        .filter(|g| !level.locked.contains(g))
        .collect();
    let mut edit = None;
    if copy || cut {
        if !selected.is_empty() {
            let text = edit::copy_text(&level.doc, &selected);
            ctx.copy_text(text.clone());
            studio.world.clipboard = Some(text);
            if cut {
                edit = Some(edit::delete(&level.doc, &movable));
            }
        }
    } else if let Some(text) = paste {
        let text = if text.contains("WorldClipboard") {
            Some(text)
        } else {
            studio.world.clipboard.clone()
        };
        if let Some(text) = text {
            match edit::paste(&text, None) {
                Ok(paste) => edit = Some(paste),
                Err(error) => studio.toast(format!("Nothing to paste: {error}")),
            }
        }
    } else if duplicate && !selected.is_empty() {
        let step = settings.snap.grid_m.max(0.5);
        edit = Some(edit::duplicate(
            &level.doc,
            &selected,
            Vec3d::new(step, 0.0, 0.0),
        ));
    } else if (plain(Key::Delete) || plain(Key::Backspace)) && !movable.is_empty() {
        edit = Some(edit::delete(&level.doc, &movable));
    } else if plain(Key::Escape) && !selected.is_empty() {
        studio.run(crate::studio::Command::Edit(
            "selection.clear".into(),
            serde_json::json!({}),
        ));
    } else if !movable.is_empty() && !flying {
        let (dir, shift) = ctx.input(|i| {
            let mut d = Vec3d::ZERO;
            if i.key_pressed(Key::ArrowLeft) {
                d.x -= 1.0;
            }
            if i.key_pressed(Key::ArrowRight) {
                d.x += 1.0;
            }
            if i.key_pressed(Key::ArrowUp) {
                d.z -= 1.0;
            }
            if i.key_pressed(Key::ArrowDown) {
                d.z += 1.0;
            }
            if i.key_pressed(Key::PageUp) {
                d.y += 1.0;
            }
            if i.key_pressed(Key::PageDown) {
                d.y -= 1.0;
            }
            (d, i.modifiers.shift)
        });
        if dir != Vec3d::ZERO {
            let step = if settings.snap.grid_m > 0.0 {
                settings.snap.grid_m
            } else {
                0.1
            } * if shift { 10.0 } else { 1.0 };
            let offset = nudge_axes(&level.camera, dir) * step;
            let items: Vec<(u64, euc_editor_world::Xform)> = edit::roots_of(&level.doc, &movable)
                .into_iter()
                .map(|g| {
                    let mut world = level.doc.world_xform(g);
                    world.position += offset;
                    (g, world)
                })
                .collect();
            let mut nudge = edit::set_world_transforms(
                &level.doc,
                &format!("Nudge {}", settings.units.format(step)),
                &items,
            );
            nudge.merge = Some(edit::merge_key("world.nudge"));
            edit = Some(nudge);
        }
    }
    if let Some(edit) = edit {
        super::apply(studio, Some(ctx), edit);
    }
}

/// Screen-relative nudges: left and right along the world axis nearest the camera's right,
/// up and down the arrow keys along the one nearest its forward, on the ground.
fn nudge_axes(camera: &euc_editor_world::Camera, dir: Vec3d) -> Vec3d {
    let nearest = |v: Vec3d| {
        if v.x.abs() >= v.z.abs() {
            Vec3d::new(v.x.signum(), 0.0, 0.0)
        } else {
            Vec3d::new(0.0, 0.0, v.z.signum())
        }
    };
    let right = nearest(camera.right());
    let forward = nearest(camera.forward());
    right * dir.x - forward * dir.z + Vec3d::Y * dir.y
}

/// The gizmo's switches over the top of the view: axes, snapping, surface snap and alignment.
fn tool_options(
    ui: &mut Ui,
    area: Rect,
    level: &mut Level,
    settings: &euc_editor_world::WorldEditorSettings,
) {
    // Chips wrap onto more rows when the view is narrow.
    let bar = Rect::from_min_size(
        area.min + vec2(8.0, 8.0),
        vec2(area.width() - 16.0, (area.height() - 60.0).max(28.0)),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(bar)
            .layout(Layout::left_to_right(Align::Min).with_main_wrap(true)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 4.0;
    // A dark backing so the chips read over a bright sky; sized once they are laid out.
    let backing = ui.painter().add(egui::Shape::Noop);
    let snap = super::tools::snap(level, settings);
    if level.tool == Tool::Place {
        place_options(ui, level);
        let used = ui.min_rect().expand(4.0);
        ui.painter().set(
            backing,
            egui::epaint::RectShape::filled(used, 8, Color32::from_black_alpha(150)),
        );
        return;
    }
    let axes = if level.local {
        "Local axes"
    } else {
        "World axes"
    };
    if widgets::chip(ui, axes, level.local)
        .on_hover_text("Move and rotate along the actor's own axes or the world's. Scale always uses the actor's own.")
        .clicked()
    {
        level.local = !level.local;
    }
    let steps = match level.tool {
        Tool::Rotate => format!("Snap {}°", snap.angle_deg),
        Tool::Scale => format!("Snap ×{}", snap.scale_step),
        _ => format!("Snap {}", settings.units.format(snap.grid_m)),
    };
    if widgets::chip(ui, &steps, level.snapping)
        .on_hover_text("Grid, angle and scale steps come from the world editor settings. Hold Ctrl while dragging to invert.")
        .clicked()
    {
        level.snapping = !level.snapping;
    }
    if level.tool == Tool::Move {
        if widgets::chip(ui, "Surface", snap.surface)
            .on_hover_text("Dragging the centre handle rests the selection on what is under the pointer, through the physics query world")
            .clicked()
        {
            level.surface = Some(!snap.surface);
        }
        ui.add_enabled_ui(snap.surface, |ui| {
            if widgets::chip(ui, "Align to normal", snap.align_to_normal)
                .on_hover_text("Turns the selection so its up follows the surface")
                .on_disabled_hover_text("Turn on Surface first")
                .clicked()
            {
                level.align = Some(!snap.align_to_normal);
            }
        });
    }
    let used = ui.min_rect().expand(4.0);
    ui.painter().set(
        backing,
        egui::epaint::RectShape::filled(used, 8, Color32::from_black_alpha(150)),
    );
}

/// The Place tool's brush: a ring on the ground around `centre`.
fn brush_ring(
    camera: &euc_editor_world::Camera,
    area: Rect,
    centre: Vec3d,
    radius: f64,
    out: &mut overlay::Overlay,
) {
    let size = [f64::from(area.width()), f64::from(area.height())];
    let points: Vec<Option<[f32; 2]>> = (0..=48)
        .map(|i| {
            let a = f64::from(i) / 48.0 * std::f64::consts::TAU;
            let p = centre + Vec3d::new(a.cos() * radius, 0.02, a.sin() * radius);
            camera
                .project(p, size[0], size[1])
                .map(|[x, y, _]| [x as f32, y as f32])
        })
        .collect();
    for pair in points.windows(2) {
        if let (Some(a), Some(b)) = (pair[0], pair[1]) {
            out.lines.push(overlay::Line {
                a,
                b,
                color: [255, 255, 255, 220],
                width: 1.5,
            });
        }
    }
    if let Some([x, y, _]) = camera.project(centre, size[0], size[1]) {
        out.discs.push(overlay::Disc {
            at: [x as f32, y as f32],
            radius: 3.0,
            color: [255, 255, 255, 220],
            filled: true,
        });
    }
}

/// The Place tool's choices: click or paint, what to place, and the brush.
fn place_options(ui: &mut Ui, level: &mut Level) {
    use euc_editor_world::placement::Source;
    use euc_editor_world::{LightKind, MeshShape};
    let place = &mut level.place;
    for (mode, label, tip) in [
        (
            PlaceMode::Click,
            "Click",
            "Each click places one where it lands",
        ),
        (
            PlaceMode::Paint,
            "Paint",
            "Drag to scatter many under the brush; one stroke is one undo step",
        ),
    ] {
        if widgets::chip(ui, label, place.mode == mode)
            .on_hover_text(tip)
            .clicked()
        {
            place.mode = mode;
        }
    }
    let mut choices: Vec<Source> = vec![
        Source::Primitive(MeshShape::Box),
        Source::Primitive(MeshShape::Sphere),
        Source::Primitive(MeshShape::Cylinder),
        Source::Primitive(MeshShape::Capsule),
        Source::Primitive(MeshShape::Plane),
        Source::Light(LightKind::Point),
        Source::Light(LightKind::Spot),
        Source::Marker("spawn".into()),
    ];
    if let Source::Mesh(_) | Source::Prefab(_) = &place.source {
        choices.insert(0, place.source.clone());
    }
    egui::ComboBox::from_id_salt("world_place_source")
        .selected_text(place.source.name())
        .width(120.0)
        .show_ui(ui, |ui| {
            for choice in choices {
                let label = choice.name();
                ui.selectable_value(&mut place.source, choice, label);
            }
        })
        .response
        .on_hover_text(
            "What to place. Click a mesh in Content to place it, or drag it into the view.",
        );
    if place.mode == PlaceMode::Paint {
        let paint = &mut place.paint;
        ui.add(
            egui::DragValue::new(&mut paint.radius)
                .range(0.1..=50.0)
                .speed(0.05)
                .prefix("radius ")
                .suffix(" m"),
        );
        ui.add(
            egui::DragValue::new(&mut paint.density)
                .range(0.01..=20.0)
                .speed(0.01)
                .prefix("density ")
                .suffix("/m²"),
        );
        ui.add(
            egui::DragValue::new(&mut paint.spacing)
                .range(0.0..=20.0)
                .speed(0.02)
                .prefix("spacing ")
                .suffix(" m"),
        );
        if widgets::chip(ui, "Random turn", paint.random_yaw).clicked() {
            paint.random_yaw = !paint.random_yaw;
        }
        ui.add(
            egui::DragValue::new(&mut paint.scale[0])
                .range(0.05..=10.0)
                .speed(0.01)
                .prefix("scale "),
        );
        ui.add(
            egui::DragValue::new(&mut paint.scale[1])
                .range(0.05..=10.0)
                .speed(0.01)
                .prefix("to "),
        );
        if widgets::chip(ui, "Align to normal", paint.align_to_normal).clicked() {
            paint.align_to_normal = !paint.align_to_normal;
        }
    }
}
