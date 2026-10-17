//! The transform tools in the viewport: the gizmo on the selection, a drag with snapping and
//! typed numbers, and the drag committed as one edit.
//!
//! While the button is down the dragged actors move in the document directly, outside any
//! transaction, so the viewport, overlay and inspector follow. On release they go back to where
//! they started and the final transforms run as one `world.edit`, so one drag is one undo step.
//! Escape puts them back and ends the drag without an edit.

use std::collections::BTreeSet;

use egui::{Key, Ui};
use mer_editor_core::{TxStore, TxTarget};
use mer_editor_world::gizmo::{Drag, DragInput, DragResult, Gizmo, GizmoMode, Handle, View};
use mer_editor_world::overlay::local_bounds;
use mer_editor_world::physics::LevelPhysics;
use mer_editor_world::placement::{self, Stroke};
use mer_editor_world::{
    edit, Ray, Vec3d, WorldDocument, WorldEdit, WorldEditorSettings, Xform, TRANSFORM,
};

use super::level::{Level, PlaceMode, Tool};

/// A drag in progress, with what it needs between frames.
pub struct ToolDrag {
    pub drag: Drag,
    /// The query world without the dragged actors, for surface snap.
    physics: Option<LevelPhysics>,
    /// How far the pivot's origin sits above its bottom.
    lift: f64,
    pub last: Option<DragResult>,
}

/// What the tool did this frame.
#[derive(Default)]
pub struct Outcome {
    /// The pointer press belonged to the gizmo; selection leaves it alone.
    pub consumed: bool,
    pub gizmo: Option<Gizmo>,
    pub hot: Option<Handle>,
    /// What to show beside the pointer.
    pub readout: Option<String>,
    /// The finished drag, to run as one edit.
    pub commit: Option<WorldEdit>,
    /// The Place tool's brush on the surface under the pointer: centre and radius.
    pub brush: Option<(Vec3d, f64)>,
    /// Something that did not work, to say in a toast.
    pub problem: Option<String>,
}

/// Snapping for this level: the settings, with the viewport's switches.
pub fn snap(level: &Level, settings: &WorldEditorSettings) -> mer_editor_world::SnapSettings {
    let mut snap = settings.snap;
    if let Some(surface) = level.surface {
        snap.surface = surface;
    }
    if let Some(align) = level.align {
        snap.align_to_normal = align;
    }
    snap
}

/// The gizmo for the tool and selection: on the last selected actor that is not locked.
pub fn gizmo(level: &Level, selected: &[u64]) -> Option<(Gizmo, Xform, Vec<u64>)> {
    let mode = match level.tool {
        Tool::Select => return None,
        Tool::Move => GizmoMode::Translate,
        Tool::Rotate => GizmoMode::Rotate,
        Tool::Scale => GizmoMode::Scale,
        Tool::Place => return None,
    };
    let movable: Vec<u64> = edit::roots_of(&level.doc, selected)
        .into_iter()
        .filter(|g| level.pickable(*g))
        .collect();
    let pivot_guid = selected
        .iter()
        .rev()
        .map(|g| {
            level
                .doc
                .actor(*g)
                .and_then(|a| a.member)
                .map_or(*g, |m| m.root)
        })
        .find(|g| movable.contains(g))?;
    let pivot = level.doc.world_xform(pivot_guid);
    // The pivot first, so the drag's start lists it first.
    let mut ordered = vec![pivot_guid];
    ordered.extend(movable.into_iter().filter(|g| *g != pivot_guid));
    Some((Gizmo::new(mode, &pivot, level.local), pivot, ordered))
}

/// Writes world transforms straight into the document, outside any transaction.
fn preview(doc: &mut WorldDocument, xforms: &[(u64, Xform)]) {
    for (guid, world) in xforms {
        let local = doc.local_for(*guid, world);
        let target = TxTarget::Entity {
            entity: *guid,
            component: TRANSFORM.into(),
        };
        if let Err(error) = TxStore::write(doc, &target, local.to_value()) {
            tracing::warn!(target: "mer.editor", %error, "A gizmo preview did not apply");
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    ui: &Ui,
    response: &egui::Response,
    level: &mut Level,
    held: &mut Option<ToolDrag>,
    settings: &WorldEditorSettings,
    selected: &[u64],
    navigating: bool,
) -> Outcome {
    let mut out = Outcome::default();
    let area = response.rect;
    let size = [f64::from(area.width()), f64::from(area.height())];
    let rel = |p: egui::Pos2| [f64::from(p.x - area.left()), f64::from(p.y - area.top())];
    let pointer = ui.input(|i| i.pointer.latest_pos()).map(rel);
    let snap = snap(level, settings);
    let (ctrl, alt, primary_down) = ui.input(|i| {
        (
            i.modifiers.command,
            i.modifiers.alt,
            i.pointer.primary_down(),
        )
    });
    let snapping = level.snapping != ctrl;

    // A drag in progress: keys, then the pointer, then the release.
    if let Some(tool) = held.as_mut() {
        out.consumed = true;
        let (escape, typed): (bool, Vec<char>) = ui.input(|i| {
            let mut typed = Vec::new();
            for event in &i.events {
                match event {
                    egui::Event::Text(text) => typed.extend(text.chars()),
                    egui::Event::Key {
                        key: Key::Backspace,
                        pressed: true,
                        ..
                    } => typed.push('\u{8}'),
                    _ => {}
                }
            }
            (i.key_pressed(Key::Escape), typed)
        });
        if escape {
            preview(&mut level.doc, &tool.drag.start);
            *held = None;
            return out;
        }
        for c in typed {
            tool.drag.type_char(c);
        }
        let camera = level.camera;
        let physics = tool.physics.as_ref();
        let surface = |ray: &Ray| {
            physics?
                .raycast(ray, 1.0e5)
                .map(|hit| (hit.position, hit.normal))
        };
        let input = DragInput {
            view: View {
                camera: &camera,
                size,
            },
            point: pointer.unwrap_or(tool.drag.from),
            snap,
            snapping,
            surface: Some(&surface),
            lift: tool.lift,
            units: settings.units,
        };
        if let Some(result) = tool.drag.update(&input) {
            preview(&mut level.doc, &result.xforms);
            tool.last = Some(result);
        }
        out.hot = Some(tool.drag.handle);
        out.gizmo = Some(Gizmo {
            origin: tool
                .last
                .as_ref()
                .and_then(|r| r.xforms.first())
                .map_or(tool.drag.gizmo.origin, |(_, xf)| xf.position),
            ..tool.drag.gizmo
        });
        out.readout = tool.last.as_ref().map(|r| {
            if tool.drag.typed.is_empty() {
                format!("{}  ·  type a number for an exact value", r.text)
            } else {
                format!("{}  ·  typed {}", r.text, tool.drag.typed)
            }
        });
        if !primary_down {
            // Back to the start, then the whole drag as one edit.
            preview(&mut level.doc, &tool.drag.start);
            if let Some(result) = tool.last.take() {
                let moved = result
                    .xforms
                    .iter()
                    .zip(&tool.drag.start)
                    .any(|((_, a), (_, b))| a != b);
                if moved {
                    let what = match tool.drag.gizmo.mode {
                        GizmoMode::Translate => "Move",
                        GizmoMode::Rotate => "Rotate",
                        GizmoMode::Scale => "Scale",
                    };
                    let label = match result.xforms.as_slice() {
                        [(guid, _)] => format!(
                            "{what} {}",
                            level.doc.actor(*guid).map_or("actor", |a| a.name.as_str())
                        ),
                        all => format!("{what} {} actors", all.len()),
                    };
                    out.commit = Some(edit::set_world_transforms(
                        &level.doc,
                        &label,
                        &result.xforms,
                    ));
                }
            }
            *held = None;
        }
        return out;
    }

    let Some((gizmo, pivot, movable)) = gizmo(level, selected) else {
        return out;
    };
    out.gizmo = Some(gizmo);
    if navigating || alt {
        return out;
    }
    let camera = level.camera;
    let view = View {
        camera: &camera,
        size,
    };
    let hover = response
        .hover_pos()
        .map(rel)
        .and_then(|p| gizmo.hit(&view, p));
    let press = ui.input(|i| i.pointer.press_origin()).map(rel);
    let pressed_on = press.and_then(|p| gizmo.hit(&view, p));
    out.hot = hover;
    if (response.clicked() || response.drag_started()) && pressed_on.is_some() {
        out.consumed = true;
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        if let (Some(handle), Some(at)) = (pressed_on, press) {
            let start: Vec<(u64, Xform)> = movable
                .iter()
                .map(|g| (*g, level.doc.world_xform(*g)))
                .collect();
            let skip: BTreeSet<u64> = movable
                .iter()
                .flat_map(|g| {
                    let mut all = level.doc.descendants(*g);
                    all.push(*g);
                    all
                })
                .collect();
            let physics = (gizmo.mode == GizmoMode::Translate && handle == Handle::Screen)
                .then(|| level.query_world(&skip))
                .flatten();
            let lift = local_bounds(&level.doc, movable[0], level.viewport())
                .map_or(0.0, |(lo, _)| -lo.y * pivot.scale.y);
            let input = DragInput {
                view,
                point: at,
                snap,
                snapping,
                surface: None,
                lift,
                units: settings.units,
            };
            if let Some(drag) = Drag::begin(gizmo, handle, &input, pivot, start) {
                *held = Some(ToolDrag {
                    drag,
                    physics,
                    lift,
                    last: None,
                });
                out.consumed = true;
            }
        }
    }
    out
}

/// A paint stroke in progress.
pub struct PaintStroke {
    stroke: Stroke,
    physics: Option<LevelPhysics>,
    last: Option<Vec3d>,
    /// What the preview added to the document, outside any transaction.
    shown: Vec<u64>,
}

fn unshow(doc: &mut WorldDocument, shown: &[u64]) {
    if shown.is_empty() {
        return;
    }
    if let Err(error) = TxStore::despawn(doc, shown) {
        tracing::warn!(target: "mer.editor", %error, "A paint preview did not clear");
    }
}

fn show_actors(doc: &mut WorldDocument, actors: &[mer_editor_world::Actor]) -> Vec<u64> {
    let guids: Vec<u64> = actors.iter().map(|a| a.guid).collect();
    let values = actors.iter().map(|a| a.to_value(true)).collect();
    match TxStore::spawn(doc, &guids, &mer_reflect::Value::List(values)) {
        Ok(()) => guids,
        Err(error) => {
            tracing::warn!(target: "mer.editor", %error, "A paint preview did not show");
            Vec::new()
        }
    }
}

/// The Place tool: a click places one actor where it lands; a drag paints many under the
/// brush, previewed as it goes and committed as one edit on release.
pub fn place(
    ui: &Ui,
    response: &egui::Response,
    level: &mut Level,
    held: &mut Option<PaintStroke>,
    settings: &WorldEditorSettings,
    navigating: bool,
) -> Outcome {
    let mut out = Outcome::default();
    let area = response.rect;
    let size = [f64::from(area.width()), f64::from(area.height())];
    let rel = |p: egui::Pos2| [f64::from(p.x - area.left()), f64::from(p.y - area.top())];
    let (alt, primary_down, escape, latest) = ui.input(|i| {
        (
            i.modifiers.alt,
            i.pointer.primary_down(),
            i.key_pressed(Key::Escape),
            i.pointer.latest_pos(),
        )
    });
    let camera = level.camera;
    let ray_at = |p: [f64; 2]| camera.ray(p[0], p[1], size[0], size[1]);
    let paint = level.place.paint;
    if let Some(stroke) = held.as_mut() {
        out.consumed = true;
        if escape {
            unshow(&mut level.doc, &stroke.shown);
            *held = None;
            return out;
        }
        let physics = stroke.physics.as_ref();
        let surface = |ray: &Ray| physics?.raycast(ray, 1.0e5).map(|h| (h.position, h.normal));
        if let Some(point) = latest
            .map(rel)
            .and_then(|p| surface(&ray_at(p)))
            .map(|h| h.0)
        {
            out.brush = Some((point, paint.radius));
            let gap = (paint.spacing * 0.5).max(paint.radius * 0.25);
            if stroke.last.is_none_or(|l| l.distance(point) >= gap) {
                let added = stroke.stroke.dab(point, &surface);
                let shown = show_actors(&mut level.doc, &added);
                stroke.shown.extend(shown);
                stroke.last = Some(point);
            }
        }
        out.readout = Some(format!(
            "{} placed · Escape cancels",
            stroke.stroke.placed.len()
        ));
        if !primary_down {
            unshow(&mut level.doc, &stroke.shown);
            if !stroke.stroke.placed.is_empty() {
                out.commit = Some(stroke.stroke.finish());
            }
            *held = None;
        }
        return out;
    }
    if navigating || alt {
        return out;
    }
    level.physics(&BTreeSet::new());
    let hover = response.hover_pos().map(rel);
    let hit = hover.and_then(|p| {
        level
            .physics_ref()?
            .raycast(&ray_at(p), 1.0e5)
            .map(|h| (h.position, h.normal))
    });
    let source = level.place.source.clone();
    match level.place.mode {
        PlaceMode::Click => {
            out.brush = hit.map(|(p, _)| (p, 0.25));
            if response.clicked_by(egui::PointerButton::Primary) {
                out.consumed = true;
                if let Some(p) = hover {
                    let align = snap(level, settings).align_to_normal;
                    match placement::place(
                        &level.doc,
                        level.physics_ref(),
                        &source,
                        &ray_at(p),
                        align,
                    ) {
                        Ok(planned) => out.commit = Some(planned),
                        Err(error) => out.problem = Some(error.to_string()),
                    }
                }
            }
        }
        PlaceMode::Paint => {
            out.brush = hit.map(|(p, _)| (p, paint.radius));
            if matches!(source, placement::Source::Prefab(_)) {
                if response.clicked() || response.drag_started() {
                    out.consumed = true;
                    out.problem = Some("Prefabs place one at a time: use Click.".into());
                }
                return out;
            }
            let starts = response.drag_started_by(egui::PointerButton::Primary)
                || response.clicked_by(egui::PointerButton::Primary);
            if starts {
                out.consumed = true;
                let seed = level.doc.generation().wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5eed;
                let mut stroke = PaintStroke {
                    stroke: Stroke::new(&level.doc, source, paint, seed),
                    physics: level.query_world(&BTreeSet::new()),
                    last: None,
                    shown: Vec::new(),
                };
                if response.clicked() {
                    // A click is a single dab.
                    let physics = stroke.physics.as_ref();
                    let surface =
                        |ray: &Ray| physics?.raycast(ray, 1.0e5).map(|h| (h.position, h.normal));
                    if let Some((point, _)) = hit {
                        stroke.stroke.dab(point, &surface);
                    }
                    if !stroke.stroke.placed.is_empty() {
                        out.commit = Some(stroke.stroke.finish());
                    }
                } else {
                    *held = Some(stroke);
                }
            }
        }
    }
    out
}
