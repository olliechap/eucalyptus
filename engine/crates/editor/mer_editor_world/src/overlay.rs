//! The viewport overlay: grid, light and marker icons, selection boxes, the wireframe and
//! collision views, drawn as screen-space lines over the rendered frame.
//!
//! The overlay is built on the CPU from the level and the camera and painted by the studio, so
//! it needs no render pass of its own. Lines that should hide behind geometry (the grid, the
//! wireframe) are cut into short pieces and each piece is tested against the frame's depth
//! readback; gizmos and selection draw on top.

use std::collections::BTreeSet;

use crate::camera::Camera;
use crate::component::{Collider, ColliderShape, Light, LightKind, Marker, StaticMesh};
use crate::component::{COLLIDER, LIGHT, MARKER, STATIC_MESH};
use crate::document::WorldDocument;
use crate::math::{Vec3d, Xform};
use crate::viewport::{light_direction, Frame, LevelViewport, ViewMode};

/// RGBA, not premultiplied.
pub type Rgba = [u8; 4];

pub const SELECTED: Rgba = [255, 170, 40, 255];
pub const GRID: Rgba = [255, 255, 255, 40];
pub const GRID_MAJOR: Rgba = [255, 255, 255, 80];
pub const LIGHT_ICON: Rgba = [255, 220, 120, 230];
pub const MARKER_ICON: Rgba = [120, 210, 255, 230];
pub const WIRE: Rgba = [170, 200, 255, 200];

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub color: Rgba,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disc {
    pub at: [f32; 2],
    pub radius: f32,
    pub color: Rgba,
    pub filled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub at: [f32; 2],
    pub text: String,
    pub color: Rgba,
}

/// Everything to paint, in screen pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    pub lines: Vec<Line>,
    pub discs: Vec<Disc>,
    pub labels: Vec<Label>,
}

/// What the overlay is drawn for.
pub struct OverlayInput<'a> {
    pub camera: &'a Camera,
    pub width: f64,
    pub height: f64,
    pub mode: ViewMode,
    pub frame: Option<&'a Frame>,
    pub viewport: Option<&'a LevelViewport>,
    pub selected: &'a BTreeSet<u64>,
    pub hidden: &'a BTreeSet<u64>,
    pub grid: bool,
}

fn v3(p: [f32; 3]) -> Vec3d {
    Vec3d::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
}

/// A grid spacing that keeps lines a sensible distance apart at `distance` metres.
pub fn grid_step(distance: f64) -> f64 {
    let raw = (distance.abs().max(0.5) / 12.0).log10().floor();
    10f64.powf(raw).max(0.1)
}

/// A colour from a surface tag, the same for the same tag.
pub fn surface_color(tag: &str) -> Rgba {
    if tag.is_empty() {
        return [200, 200, 200, 220];
    }
    let mut h: u32 = 2166136261;
    for b in tag.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    let hue = (h % 360) as f32 / 60.0;
    let x = 1.0 - (hue % 2.0 - 1.0).abs();
    let (r, g, b) = match hue as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    let c = |v: f32| (90.0 + v * 165.0) as u8;
    [c(r), c(g), c(b), 230]
}

struct Painter<'a> {
    input: &'a OverlayInput<'a>,
    out: Overlay,
}

impl Painter<'_> {
    fn project(&self, p: Vec3d) -> Option<[f64; 3]> {
        self.input
            .camera
            .project(p, self.input.width, self.input.height)
    }

    /// True when `p` (at `depth`) is not behind what the frame drew at its pixel.
    fn visible(&self, x: f64, y: f64, depth: f64) -> bool {
        let Some(frame) = self.input.frame else {
            return true;
        };
        if frame.width == 0 || self.input.width <= 0.0 {
            return true;
        }
        let sx = x * f64::from(frame.width) / self.input.width;
        let sy = y * f64::from(frame.height) / self.input.height;
        if sx < 0.0 || sy < 0.0 {
            return true;
        }
        match frame.depth_at(sx as u32, sy as u32) {
            Some(d) => depth <= f64::from(d) * 1.01 + 0.02,
            None => true,
        }
    }

    /// A world-space segment, clipped to the near plane; `pieces` > 1 depth-tests each piece.
    fn segment(&mut self, a: Vec3d, b: Vec3d, color: Rgba, width: f32, pieces: usize) {
        let camera = self.input.camera;
        let near = 0.06;
        let fwd = camera.forward();
        let (da, db) = (
            (a - camera.position).dot(fwd),
            (b - camera.position).dot(fwd),
        );
        if da < near && db < near {
            return;
        }
        let (mut a, mut b) = (a, b);
        if da < near {
            a = a.lerp(b, (near - da) / (db - da));
        } else if db < near {
            b = b.lerp(a, (near - db) / (da - db));
        }
        let pieces = pieces.max(1);
        for i in 0..pieces {
            let p = a.lerp(b, i as f64 / pieces as f64);
            let q = a.lerp(b, (i + 1) as f64 / pieces as f64);
            let (Some(pp), Some(pq)) = (self.project(p), self.project(q)) else {
                continue;
            };
            if pieces > 1 {
                let mid = p.lerp(q, 0.5);
                if let Some(pm) = self.project(mid) {
                    if !self.visible(pm[0], pm[1], pm[2]) {
                        continue;
                    }
                }
            }
            self.out.lines.push(Line {
                a: [pp[0] as f32, pp[1] as f32],
                b: [pq[0] as f32, pq[1] as f32],
                color,
                width,
            });
        }
    }

    fn oriented_box(&mut self, xf: &Xform, lo: Vec3d, hi: Vec3d, color: Rgba, width: f32) {
        let corner = |i: usize| {
            Vec3d::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            )
        };
        let world: Vec<Vec3d> = (0..8).map(|i| xf.transform_point(corner(i))).collect();
        for (i, j) in [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ] {
            self.segment(world[i], world[j], color, width, 1);
        }
    }

    fn circle(&mut self, center: Vec3d, axis: Vec3d, radius: f64, color: Rgba, width: f32) {
        let u = axis.any_orthogonal().normalize_or_zero();
        let v = axis.normalize_or_zero().cross(u);
        let n = 32;
        for i in 0..n {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            let b = std::f64::consts::TAU * (i + 1) as f64 / n as f64;
            let p = center + (u * a.cos() + v * a.sin()) * radius;
            let q = center + (u * b.cos() + v * b.sin()) * radius;
            self.segment(p, q, color, width, 1);
        }
    }

    fn disc(&mut self, p: Vec3d, radius: f32, color: Rgba, filled: bool) -> Option<[f32; 2]> {
        let s = self.project(p)?;
        let at = [s[0] as f32, s[1] as f32];
        self.out.discs.push(Disc {
            at,
            radius,
            color,
            filled,
        });
        Some(at)
    }
}

/// The local bounds an actor draws or collides with, for selection boxes and focus.
pub fn local_bounds(
    doc: &WorldDocument,
    guid: u64,
    viewport: Option<&LevelViewport>,
) -> Option<(Vec3d, Vec3d)> {
    let actor = doc.actor(guid)?;
    if let Some(mesh) = actor
        .component(STATIC_MESH)
        .and_then(StaticMesh::from_value)
    {
        use crate::component::MeshShape;
        let (lo, hi) = match mesh.shape {
            MeshShape::Asset => viewport
                .and_then(|v| v.mesh_bounds().get(&mesh.asset).copied())
                .unwrap_or(([0.0; 3], [1.0; 3])),
            MeshShape::Plane => (
                [-mesh.size[0] * 0.5, 0.0, -mesh.size[2] * 0.5],
                [mesh.size[0] * 0.5, 0.0, mesh.size[2] * 0.5],
            ),
            MeshShape::Capsule | MeshShape::Cylinder => {
                let r = mesh.size[0].max(mesh.size[2]) * 0.5;
                ([-r, -mesh.size[1] * 0.5, -r], [r, mesh.size[1] * 0.5, r])
            }
            _ => (mesh.size.map(|v| -v * 0.5), mesh.size.map(|v| v * 0.5)),
        };
        return Some((Vec3d::from_array(lo), Vec3d::from_array(hi)));
    }
    if let Some(c) = actor.component(COLLIDER).and_then(Collider::from_value) {
        let o = Vec3d::from_array(c.offset);
        let h = Vec3d::from_array(c.size) * 0.5;
        return Some((o - h, o + h));
    }
    None
}

/// Builds the overlay for one frame.
pub fn build(doc: &WorldDocument, input: &OverlayInput<'_>) -> Overlay {
    let mut p = Painter {
        input,
        out: Overlay::default(),
    };
    let camera = input.camera;
    // The ground grid around the point the camera looks at.
    if input.grid {
        let pivot = camera.pivot();
        let distance = camera
            .position
            .y
            .abs()
            .max(camera.pivot_distance.min(500.0));
        let step = grid_step(distance);
        let count = 20;
        let cx = (pivot.x / step).round() * step;
        let cz = (pivot.z / step).round() * step;
        let half = step * count as f64;
        for i in -count..=count {
            let major = ((cx / step).round() as i64 + i as i64) % 10 == 0;
            let color = if major { GRID_MAJOR } else { GRID };
            let x = cx + i as f64 * step;
            p.segment(
                Vec3d::new(x, 0.0, cz - half),
                Vec3d::new(x, 0.0, cz + half),
                color,
                1.0,
                24,
            );
            let major = ((cz / step).round() as i64 + i as i64) % 10 == 0;
            let color = if major { GRID_MAJOR } else { GRID };
            let z = cz + i as f64 * step;
            p.segment(
                Vec3d::new(cx - half, 0.0, z),
                Vec3d::new(cx + half, 0.0, z),
                color,
                1.0,
                24,
            );
        }
    }
    for actor in doc.actors() {
        if input.hidden.contains(&actor.guid) {
            continue;
        }
        let world = doc.world_xform(actor.guid);
        if input.mode == ViewMode::Wireframe {
            if let Some((edges, scale)) = input.viewport.and_then(|v| v.edges_of(actor.guid)) {
                let xf = Xform {
                    scale: world.scale.scale_by(Vec3d::from_array(scale)),
                    ..world
                };
                for [a, b] in edges.iter() {
                    let a = xf.transform_point(v3(*a));
                    let b = xf.transform_point(v3(*b));
                    p.segment(a, b, WIRE, 1.0, 1);
                }
            }
        }
        if input.mode == ViewMode::Collision {
            if let Some(c) = actor.component(COLLIDER).and_then(Collider::from_value) {
                let color = surface_color(&c.surface);
                let o = Vec3d::from_array(c.offset);
                let h = Vec3d::from_array(c.size) * 0.5;
                match c.shape {
                    ColliderShape::Box => p.oriented_box(&world, o - h, o + h, color, 1.5),
                    ColliderShape::Sphere | ColliderShape::Capsule | ColliderShape::Cylinder => {
                        let centre = world.transform_point(o);
                        let s = world.scale.max_abs();
                        let r = h.x.max(h.z) * s;
                        let up = world.rotation.rotate(Vec3d::Y);
                        let tall = if c.shape == ColliderShape::Sphere {
                            0.0
                        } else {
                            (h.y * s
                                - if c.shape == ColliderShape::Capsule {
                                    r
                                } else {
                                    0.0
                                })
                            .max(0.0)
                        };
                        for k in [-1.0, 1.0] {
                            p.circle(centre + up * (tall * k), up, r, color, 1.5);
                        }
                        p.circle(centre, up.any_orthogonal(), r + tall, color, 1.0);
                    }
                }
            }
        }
        if let Some(light) = actor.component(LIGHT).and_then(Light::from_value) {
            let dir = light_direction(&world);
            p.disc(world.position, 7.0, LIGHT_ICON, true);
            match light.kind {
                LightKind::Directional => p.segment(
                    world.position,
                    world.position + dir * 2.0,
                    LIGHT_ICON,
                    2.0,
                    1,
                ),
                LightKind::Point => {
                    if input.selected.contains(&actor.guid) {
                        p.circle(world.position, Vec3d::Y, light.range, LIGHT_ICON, 1.0);
                    }
                }
                LightKind::Spot => {
                    let reach = light.range.min(6.0);
                    let r = reach * (light.cone_deg.to_radians() * 0.5).tan();
                    let end = world.position + dir * reach;
                    p.circle(end, dir, r, LIGHT_ICON, 1.0);
                    let side = dir.any_orthogonal();
                    for k in [-1.0, 1.0] {
                        p.segment(world.position, end + side * (r * k), LIGHT_ICON, 1.0, 1);
                    }
                }
            }
        }
        if let Some(marker) = actor.component(MARKER).and_then(Marker::from_value) {
            p.circle(world.position, Vec3d::Y, marker.radius, MARKER_ICON, 1.5);
            if let Some(at) = p.disc(world.position, 4.0, MARKER_ICON, true) {
                p.out.labels.push(Label {
                    at: [at[0] + 8.0, at[1] - 8.0],
                    text: marker.kind.clone(),
                    color: MARKER_ICON,
                });
            }
        }
    }
    for guid in input.selected {
        if input.hidden.contains(guid) || doc.actor(*guid).is_none() {
            continue;
        }
        let world = doc.world_xform(*guid);
        match local_bounds(doc, *guid, input.viewport) {
            Some((lo, hi)) => {
                let pad = Vec3d::new(0.01, 0.01, 0.01);
                p.oriented_box(&world, lo - pad, hi + pad, SELECTED, 2.0)
            }
            None => {
                p.disc(world.position, 9.0, SELECTED, false);
            }
        }
    }
    p.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::Actor;
    use crate::component::{MeshShape, Transform};

    #[test]
    fn selection_boxes_and_icons_land_on_screen() {
        let mut doc = WorldDocument::new("/nowhere");
        doc.insert(
            Actor::new(1, "Crate")
                .with_transform(Transform::at([0.0, 0.5, 0.0]))
                .with(
                    STATIC_MESH,
                    StaticMesh::primitive(MeshShape::Box, [1.0; 3]).to_value(),
                ),
        );
        doc.insert(
            Actor::new(2, "Lamp")
                .with_transform(Transform::at([2.0, 2.0, 0.0]))
                .with(LIGHT, Light::default().to_value()),
        );
        let camera = Camera::looking_at(Vec3d::new(0.0, 3.0, 8.0), Vec3d::ZERO);
        let selected: BTreeSet<u64> = [1].into_iter().collect();
        let hidden = BTreeSet::new();
        let overlay = build(
            &doc,
            &OverlayInput {
                camera: &camera,
                width: 800.0,
                height: 600.0,
                mode: ViewMode::Lit,
                frame: None,
                viewport: None,
                selected: &selected,
                hidden: &hidden,
                grid: true,
            },
        );
        let boxes = overlay.lines.iter().filter(|l| l.color == SELECTED).count();
        assert_eq!(boxes, 12);
        assert!(overlay.discs.iter().any(|d| d.color == LIGHT_ICON));
        assert!(overlay
            .lines
            .iter()
            .any(|l| l.color == GRID || l.color == GRID_MAJOR));
        assert_eq!(grid_step(10.0), 0.1);
        assert_eq!(grid_step(120.0), 10.0);
    }
}
