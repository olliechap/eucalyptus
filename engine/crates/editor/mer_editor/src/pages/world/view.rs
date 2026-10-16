//! The Level tab of the viewport panel: the toolbar, the GPU-drawn level with its overlay, and
//! the camera.
//!
//! Camera: hold the right mouse button to look, with W A S D to fly and Q E down and up (Shift
//! is faster; the wheel changes speed while flying). Alt and the left button orbit, the middle
//! button pans, Alt and the right button or the wheel zoom. F frames the selection.

use std::collections::BTreeSet;

use egui::{pos2, vec2, Align, Align2, Color32, Key, Layout, Rect, Sense, Stroke, Ui, UiBuilder};
use mer_editor_world::overlay::{self, OverlayInput};
use mer_editor_world::{edit, FlyInput, LevelPath, Vec3d, ViewMode};

use super::level::{self, Gpu, Level, Tool};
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
        .width(200.0)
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
    ui.add_enabled_ui(dirty, |ui| {
        let save = widgets::button(ui, Tone::Secondary, Some(Icon::Check), "Save")
            .on_hover_text("Writes the actors that changed, one file each (Ctrl S)")
            .on_disabled_hover_text(
                "Nothing to save: no change since the level was opened or saved",
            );
        if save.clicked() {
            super::save_level(studio);
        }
        let revert = widgets::button(ui, Tone::Ghost, Some(Icon::Refresh), "Revert")
            .on_hover_text(
                "Opens the level again from disk, dropping the changes since the last save",
            )
            .on_disabled_hover_text(
                "Nothing to revert: no change since the level was opened or saved",
            );
        if revert.clicked() {
            super::revert_level(studio);
        }
    });
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    let mut save_sun = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let mut mode = level.mode;
        egui::ComboBox::from_id_salt("world_view_mode")
            .selected_text(mode.label())
            .width(110.0)
            .show_ui(ui, |ui| {
                for option in ViewMode::ALL {
                    ui.selectable_value(&mut mode, option, option.label());
                }
            })
            .response
            .on_hover_text("View mode (world_editor.view_mode)");
        level.mode = mode;
        ui.add_space(4.0);
        let response = widgets::button(ui, Tone::Ghost, Some(Icon::Contrast), "Lighting")
            .on_hover_text("Preview the sun and the night without changing the level");
        egui::Popup::menu(&response)
            .width(260.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(260.0);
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
    let selected: BTreeSet<u64> = level::selected(studio).into_iter().collect();
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    let response = ui.allocate_rect(area, Sense::click_and_drag());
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
    paint_overlay(&painter, area, &drawn);
    status(&painter, area, level, &settings);
    if let Some(error) = &level.error {
        painter.text(
            area.center_top() + vec2(0.0, 16.0),
            Align2::CENTER_TOP,
            error,
            theme::body(size::SMALL),
            p.danger,
        );
    }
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
    settings: &mer_editor_world::WorldEditorSettings,
) {
    let mut parts = vec![level.mode.label().to_string()];
    if let Some(viewport) = level.viewport() {
        let lit = viewport.lit_by();
        match lit.sun {
            Some((_, lux)) if lit.default_sun => parts.push(format!("editor sun {lux:.0} lux")),
            Some((_, lux)) => parts.push(format!("sun {lux:.0} lux")),
            None => parts.push("night".into()),
        }
        if lit.lamps > 0 {
            parts.push(format!("{} lamps", lit.lamps));
        }
    }
    parts.push(format!("{} actors", level.doc.len()));
    parts.push(format!(
        "camera {}",
        settings.units.format(level.camera.position.y)
    ));
    let text = parts.join(" · ");
    let hint = "Right drag + WASD to fly · Alt drag to orbit · middle drag to pan · wheel to zoom · F to frame";
    let bar = Rect::from_min_max(pos2(area.left(), area.bottom() - 26.0), area.max);
    painter.rect_filled(bar, 0, Color32::from_black_alpha(120));
    painter.text(
        pos2(bar.left() + 10.0, bar.center().y),
        Align2::LEFT_CENTER,
        text,
        theme::body(size::TINY),
        Color32::from_gray(225),
    );
    painter.text(
        pos2(bar.right() - 10.0, bar.center().y),
        Align2::RIGHT_CENTER,
        hint,
        theme::body(size::TINY),
        Color32::from_gray(170),
    );
}

/// Camera moves from the mouse and keys.
fn navigate(
    ui: &Ui,
    response: &egui::Response,
    level: &mut Level,
    settings: &mer_editor_world::WorldEditorSettings,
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
/// (Page Up and Page Down for up and down); Escape clears the selection.
pub fn shortcuts(ctx: &egui::Context, studio: &mut Studio) {
    if ctx.egui_wants_keyboard_input() || studio.finder.open {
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
        ] {
            if plain(key) {
                if let Some(level) = studio.world.level.as_mut() {
                    level.tool = tool;
                }
            }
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
            let items: Vec<(u64, mer_editor_world::Xform)> = edit::roots_of(&level.doc, &movable)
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
fn nudge_axes(camera: &mer_editor_world::Camera, dir: Vec3d) -> Vec3d {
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
