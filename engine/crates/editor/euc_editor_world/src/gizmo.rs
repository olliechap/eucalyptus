//! Transform gizmos: move, rotate and scale handles, in f64 so a drag ten thousand kilometres
//! from the origin moves exactly as one beside it.
//!
//! A [`Gizmo`] sits on the pivot (the primary selected actor) with world or local axes; scale
//! always uses the pivot's own axes. [`Gizmo::hit`] finds the handle under the pointer and
//! [`Gizmo::draw`] gives the overlay lines. A [`Drag`] remembers what was grabbed and where
//! every dragged actor started, and [`Drag::update`] gives their new world transforms for the
//! pointer, snapping to the grid, angle and scale steps, to surfaces through the physics query
//! world, or to a number typed while dragging. The studio previews those transforms and commits
//! them as one edit when the button comes up, so one drag is one undo step.

use crate::camera::Camera;
use crate::math::{snap_to, Quatd, Ray, Vec3d, Xform};
use crate::overlay::{Disc, Label, Line, Overlay, Rgba};
use crate::settings::{SnapSettings, Units};

/// What the handles do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoMode {
    Translate,
    Rotate,
    Scale,
}

/// One handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Along (or, rotating, about) one axis: 0 is X, 1 is Y, 2 is Z.
    Axis(usize),
    /// In the plane across one axis, named by that axis.
    Plane(usize),
    /// In the view plane: moves freely (onto surfaces with surface snap), turns about the view
    /// direction, or scales every axis.
    Screen,
}

/// How long the axis handles are on screen, in points.
pub const SIZE_PX: f64 = 90.0;
/// How near a handle the pointer must be, in points.
const GRAB_PX: f64 = 8.0;

pub const X_COLOR: Rgba = [230, 72, 72, 255];
pub const Y_COLOR: Rgba = [120, 200, 80, 255];
pub const Z_COLOR: Rgba = [72, 132, 240, 255];
pub const HOT: Rgba = [255, 214, 64, 255];
pub const SCREEN_COLOR: Rgba = [230, 230, 230, 255];

fn axis_color(axis: usize) -> Rgba {
    match axis {
        0 => X_COLOR,
        1 => Y_COLOR,
        _ => Z_COLOR,
    }
}

/// A gizmo on a pivot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gizmo {
    pub mode: GizmoMode,
    pub origin: Vec3d,
    /// The handles' axes: the world's, or the pivot's own.
    pub axes: Quatd,
}

/// The view a gizmo is seen in: the camera and the view's size in points.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    pub camera: &'a Camera,
    pub size: [f64; 2],
}

impl View<'_> {
    fn project(&self, p: Vec3d) -> Option<[f64; 2]> {
        self.camera
            .project(p, self.size[0], self.size[1])
            .map(|[x, y, _]| [x, y])
    }

    fn ray(&self, point: [f64; 2]) -> Ray {
        self.camera
            .ray(point[0], point[1], self.size[0], self.size[1])
    }
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 < 1e-9 {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0);
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

fn inside_quad(p: [f64; 2], quad: &[[f64; 2]; 4]) -> bool {
    let mut sign = 0.0;
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if cross.abs() < 1e-12 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// The signed angle from `a` to `b` about `n`.
fn signed_angle(a: Vec3d, b: Vec3d, n: Vec3d) -> f64 {
    n.normalize_or_zero().dot(a.cross(b)).atan2(a.dot(b))
}

impl Gizmo {
    /// A gizmo on `pivot`. Scale always uses the pivot's own axes.
    pub fn new(mode: GizmoMode, pivot: &Xform, local: bool) -> Self {
        let axes = if local || mode == GizmoMode::Scale {
            pivot.rotation
        } else {
            Quatd::IDENTITY
        };
        Self {
            mode,
            origin: pivot.position,
            axes,
        }
    }

    pub fn axis(&self, i: usize) -> Vec3d {
        self.axes.rotate(Vec3d::axis(i))
    }

    /// The handles' world length: [`SIZE_PX`] on screen at the origin's depth.
    pub fn length(&self, view: &View<'_>) -> f64 {
        let depth = (self.origin - view.camera.position).dot(view.camera.forward());
        view.camera.metres_per_pixel(depth, view.size[1]) * SIZE_PX
    }

    fn plane_quad(&self, view: &View<'_>, normal: usize) -> Option<[[f64; 2]; 4]> {
        let len = self.length(view);
        let (u, v) = ((normal + 1) % 3, (normal + 2) % 3);
        let (a, b) = (self.axis(u) * len, self.axis(v) * len);
        let corner = |s: f64, t: f64| view.project(self.origin + a * s + b * t);
        Some([
            corner(0.22, 0.22)?,
            corner(0.42, 0.22)?,
            corner(0.42, 0.42)?,
            corner(0.22, 0.42)?,
        ])
    }

    fn ring(&self, view: &View<'_>, axis: usize) -> Vec<[f64; 2]> {
        let len = self.length(view);
        let (u, v) = (self.axis((axis + 1) % 3), self.axis((axis + 2) % 3));
        (0..=64)
            .filter_map(|i| {
                let a = i as f64 / 64.0 * std::f64::consts::TAU;
                view.project(self.origin + (u * a.cos() + v * a.sin()) * len)
            })
            .collect()
    }

    /// The handle under `point` (in points from the view's corner), nearest first.
    pub fn hit(&self, view: &View<'_>, point: [f64; 2]) -> Option<Handle> {
        let o = view.project(self.origin)?;
        let len = self.length(view);
        let mut best: Option<(f64, Handle)> = None;
        let mut consider = |d: f64, handle: Handle| {
            if d <= GRAB_PX && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, handle));
            }
        };
        match self.mode {
            GizmoMode::Translate | GizmoMode::Scale => {
                if dist(point, o) <= 10.0 {
                    return Some(Handle::Screen);
                }
                for normal in 0..3 {
                    if let Some(quad) = self.plane_quad(view, normal) {
                        if inside_quad(point, &quad) {
                            return Some(Handle::Plane(normal));
                        }
                    }
                }
                for axis in 0..3 {
                    let Some(end) = view.project(self.origin + self.axis(axis) * len) else {
                        continue;
                    };
                    if dist(o, end) < 12.0 {
                        continue;
                    }
                    let start = [o[0] + (end[0] - o[0]) * 0.2, o[1] + (end[1] - o[1]) * 0.2];
                    consider(segment_distance(point, start, end), Handle::Axis(axis));
                }
            }
            GizmoMode::Rotate => {
                let screen_r = SIZE_PX * 1.18;
                consider((dist(point, o) - screen_r).abs(), Handle::Screen);
                for axis in 0..3 {
                    let ring = self.ring(view, axis);
                    let d = ring
                        .windows(2)
                        .map(|w| segment_distance(point, w[0], w[1]))
                        .fold(f64::INFINITY, f64::min);
                    consider(d, Handle::Axis(axis));
                }
            }
        }
        best.map(|(_, handle)| handle)
    }

    /// The handles as overlay lines, `hot` highlighted.
    pub fn draw(&self, view: &View<'_>, hot: Option<Handle>, out: &mut Overlay) {
        let Some(o) = view.project(self.origin) else {
            return;
        };
        let len = self.length(view);
        let f = |p: [f64; 2]| [p[0] as f32, p[1] as f32];
        let pick = |handle: Handle, color: Rgba| if hot == Some(handle) { HOT } else { color };
        match self.mode {
            GizmoMode::Translate | GizmoMode::Scale => {
                for normal in 0..3 {
                    if let Some(quad) = self.plane_quad(view, normal) {
                        let color = pick(Handle::Plane(normal), axis_color(normal));
                        for i in 0..4 {
                            out.lines.push(Line {
                                a: f(quad[i]),
                                b: f(quad[(i + 1) % 4]),
                                color,
                                width: 1.5,
                            });
                        }
                    }
                }
                for axis in 0..3 {
                    let tip = self.origin + self.axis(axis) * len;
                    let Some(end) = view.project(tip) else {
                        continue;
                    };
                    if dist(o, end) < 12.0 {
                        continue;
                    }
                    let color = pick(Handle::Axis(axis), axis_color(axis));
                    out.lines.push(Line {
                        a: f(o),
                        b: f(end),
                        color,
                        width: 2.5,
                    });
                    if self.mode == GizmoMode::Translate {
                        // An arrow head across the axis on screen.
                        let d = [end[0] - o[0], end[1] - o[1]];
                        let n = (d[0].hypot(d[1])).max(1e-6);
                        let (ux, uy) = (d[0] / n, d[1] / n);
                        for side in [-1.0, 1.0] {
                            let back = [
                                end[0] - ux * 11.0 + uy * 5.0 * side,
                                end[1] - uy * 11.0 - ux * 5.0 * side,
                            ];
                            out.lines.push(Line {
                                a: f(end),
                                b: f(back),
                                color,
                                width: 2.5,
                            });
                        }
                    } else {
                        out.discs.push(Disc {
                            at: f(end),
                            radius: 4.5,
                            color,
                            filled: true,
                        });
                    }
                    out.labels.push(Label {
                        at: [end[0] as f32 + 4.0, end[1] as f32 - 2.0],
                        text: ["X", "Y", "Z"][axis].into(),
                        color,
                    });
                }
                out.discs.push(Disc {
                    at: f(o),
                    radius: 6.0,
                    color: pick(Handle::Screen, SCREEN_COLOR),
                    filled: self.mode == GizmoMode::Scale,
                });
            }
            GizmoMode::Rotate => {
                for axis in 0..3 {
                    let color = pick(Handle::Axis(axis), axis_color(axis));
                    let ring = self.ring(view, axis);
                    for w in ring.windows(2) {
                        out.lines.push(Line {
                            a: f(w[0]),
                            b: f(w[1]),
                            color,
                            width: 2.0,
                        });
                    }
                }
                out.discs.push(Disc {
                    at: f(o),
                    radius: (SIZE_PX * 1.18) as f32,
                    color: pick(Handle::Screen, SCREEN_COLOR),
                    filled: false,
                });
            }
        }
    }
}

/// What a drag grabbed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// The parameter along the axis line.
    Line(f64),
    /// The point in the handle's plane.
    Point(Vec3d),
    /// Rotating: the vector from the origin in the ring's plane, when the plane is not edge-on.
    Ring(Option<Vec3d>),
    /// The pointer only.
    Screen,
}

/// Casts a ray at the level's surfaces: the point it lands on and the surface's normal.
pub type SurfaceQuery<'a> = dyn Fn(&Ray) -> Option<(Vec3d, Vec3d)> + 'a;

/// Where the snapping and surface options come from for one update.
#[derive(Clone, Copy)]
pub struct DragInput<'a> {
    pub view: View<'a>,
    /// The pointer, in points from the view's corner.
    pub point: [f64; 2],
    pub snap: SnapSettings,
    /// Grid, angle and scale snapping on (the toolbar switch, inverted while Ctrl is held).
    pub snapping: bool,
    /// What the screen handle lands on with surface snap: a point and its normal. The studio
    /// casts the ray through the level's query world, skipping the dragged actors.
    pub surface: Option<&'a SurfaceQuery<'a>>,
    /// How far the pivot's origin sits above its bottom, so a surface drag rests it on top.
    pub lift: f64,
    pub units: Units,
}

/// A drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub handle: Handle,
    pub gizmo: Gizmo,
    grab: Grab,
    /// Where the drag began, in points.
    pub from: [f64; 2],
    /// The pivot's world transform when the drag began.
    pub pivot: Xform,
    /// Every dragged actor's world transform when the drag began.
    pub start: Vec<(u64, Xform)>,
    /// A number typed while dragging: metres, degrees or a factor along the handle.
    pub typed: String,
}

/// A drag's result: the new world transforms and what to show beside the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct DragResult {
    pub xforms: Vec<(u64, Xform)>,
    pub text: String,
    /// The surface the screen handle landed on, if any.
    pub surface: Option<(Vec3d, Vec3d)>,
}

impl Drag {
    /// Starts dragging `handle` of `gizmo` at `input.point`.
    pub fn begin(
        gizmo: Gizmo,
        handle: Handle,
        input: &DragInput<'_>,
        pivot: Xform,
        start: Vec<(u64, Xform)>,
    ) -> Option<Drag> {
        let ray = input.view.ray(input.point);
        let grab = match (gizmo.mode, handle) {
            (GizmoMode::Rotate, Handle::Axis(axis)) => {
                let n = gizmo.axis(axis);
                Grab::Ring(Self::ring_vector(&ray, gizmo.origin, n))
            }
            (GizmoMode::Rotate, _) | (_, Handle::Screen) if gizmo.mode != GizmoMode::Translate => {
                Grab::Screen
            }
            (_, Handle::Axis(axis)) => {
                Grab::Line(ray.closest_on_line(gizmo.origin, gizmo.axis(axis))?)
            }
            (_, Handle::Plane(normal)) => {
                Grab::Point(ray.at(ray.plane_hit(gizmo.origin, gizmo.axis(normal))?))
            }
            (_, Handle::Screen) => {
                let n = input.view.camera.forward();
                Grab::Point(ray.at(ray.plane_hit(gizmo.origin, n)?))
            }
        };
        Some(Drag {
            handle,
            gizmo,
            grab,
            from: input.point,
            pivot,
            start,
            typed: String::new(),
        })
    }

    fn ring_vector(ray: &Ray, origin: Vec3d, n: Vec3d) -> Option<Vec3d> {
        if ray.dir.normalize_or_zero().dot(n).abs() < 0.12 {
            return None;
        }
        let t = ray.plane_hit(origin, n)?;
        let v = ray.at(t) - origin;
        (v.length() > 1e-9).then_some(v)
    }

    /// The typed number, once it reads as one.
    pub fn typed_value(&self) -> Option<f64> {
        self.typed
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    }

    /// Takes a key typed while dragging: digits, `.`, `-` and Backspace build the number.
    pub fn type_char(&mut self, c: char) {
        match c {
            '0'..='9' | '.' => self.typed.push(c),
            '-' if self.typed.is_empty() => self.typed.push(c),
            '\u{8}' => {
                self.typed.pop();
            }
            _ => {}
        }
    }

    /// The transforms for the pointer at `input.point`, or for the typed number.
    pub fn update(&self, input: &DragInput<'_>) -> Option<DragResult> {
        match self.gizmo.mode {
            GizmoMode::Translate => self.translate(input),
            GizmoMode::Rotate => self.rotate(input),
            GizmoMode::Scale => self.scale(input),
        }
    }

    fn world_axes(&self) -> bool {
        self.gizmo.axes.angle_to(Quatd::IDENTITY) < 1e-9
    }

    fn translate(&self, input: &DragInput<'_>) -> Option<DragResult> {
        let ray = input.view.ray(input.point);
        let g = &self.gizmo;
        let grid = if input.snapping {
            input.snap.grid_m
        } else {
            0.0
        };
        let typed = self.typed_value();
        let mut turn = Quatd::IDENTITY;
        let mut landed = None;
        let delta = match (self.handle, self.grab) {
            (Handle::Axis(axis), Grab::Line(s0)) => {
                let dir = g.axis(axis);
                let mut d = match typed {
                    Some(v) => v,
                    None => ray.closest_on_line(g.origin, dir)? - s0,
                };
                if typed.is_none() && grid > 0.0 {
                    d = if self.world_axes() {
                        let p = self.pivot.position.component(axis);
                        snap_to(p + d, grid) - p
                    } else {
                        snap_to(d, grid)
                    };
                }
                dir * d
            }
            (Handle::Screen, _) if input.snap.surface && input.surface.is_some() => {
                let surface = input.surface?;
                let (point, normal) = surface(&ray)?;
                landed = Some((point, normal));
                let up = if input.snap.align_to_normal {
                    turn = Quatd::from_to(self.pivot.rotation.rotate(Vec3d::Y), normal);
                    normal
                } else {
                    Vec3d::Y
                };
                let mut target = point + up.normalize_or_zero() * input.lift;
                if grid > 0.0 && !input.snap.align_to_normal {
                    target.x = snap_to(target.x, grid);
                    target.z = snap_to(target.z, grid);
                }
                target - self.pivot.position
            }
            (handle, Grab::Point(p0)) => {
                let normal = match handle {
                    Handle::Plane(n) => g.axis(n),
                    _ => input.view.camera.forward(),
                };
                let p = ray.at(ray.plane_hit(g.origin, normal)?);
                let mut d = p - p0;
                // Keep the move in the plane exactly.
                let n = normal.normalize_or_zero();
                d = d - n * d.dot(n);
                if grid > 0.0 {
                    if self.world_axes() || handle == Handle::Screen {
                        let target = self.pivot.position + d;
                        let snapped = Vec3d::new(
                            snap_to(target.x, grid),
                            snap_to(target.y, grid),
                            snap_to(target.z, grid),
                        );
                        d = snapped - self.pivot.position;
                        if let Handle::Plane(axis) = handle {
                            d = d.with_component(axis, 0.0);
                        }
                    } else {
                        let local = g.axes.conjugate().rotate(d);
                        d = g.axes.rotate(Vec3d::new(
                            snap_to(local.x, grid),
                            snap_to(local.y, grid),
                            snap_to(local.z, grid),
                        ));
                    }
                }
                d
            }
            _ => return None,
        };
        let pivot_to = self.pivot.position + delta;
        let xforms = self
            .start
            .iter()
            .map(|(guid, xf)| {
                let offset = turn.rotate(xf.position - self.pivot.position);
                (
                    *guid,
                    Xform {
                        position: pivot_to + offset,
                        rotation: (turn * xf.rotation).normalize(),
                        scale: xf.scale,
                    },
                )
            })
            .collect();
        let text = match self.handle {
            Handle::Axis(axis) => format!(
                "{} {}{}",
                ["X", "Y", "Z"][axis],
                if delta.dot(g.axis(axis)) >= 0.0 {
                    "+"
                } else {
                    "−"
                },
                input.units.format(delta.length())
            ),
            _ if landed.is_some() => format!("On surface · {}", input.units.format(delta.length())),
            _ => format!("Moved {}", input.units.format(delta.length())),
        };
        Some(DragResult {
            xforms,
            text,
            surface: landed,
        })
    }

    fn rotate(&self, input: &DragInput<'_>) -> Option<DragResult> {
        let g = &self.gizmo;
        let ray = input.view.ray(input.point);
        let (axis, mut angle) = match (self.handle, self.grab) {
            (Handle::Axis(i), Grab::Ring(start)) => {
                let n = g.axis(i);
                let angle = match (start, Self::ring_vector(&ray, g.origin, n)) {
                    (Some(a), Some(b)) => signed_angle(a, b, n),
                    // Edge-on: sideways pointer travel turns it.
                    _ => ((input.point[0] - self.from[0]) - (input.point[1] - self.from[1])) * 0.01,
                };
                (n, angle)
            }
            _ => {
                let o = input.view.project(g.origin)?;
                let a0 = (self.from[1] - o[1]).atan2(self.from[0] - o[0]);
                let a1 = (input.point[1] - o[1]).atan2(input.point[0] - o[0]);
                // Clockwise on screen is clockwise about the view direction.
                (input.view.camera.forward(), a1 - a0)
            }
        };
        if let Some(degrees) = self.typed_value() {
            angle = degrees.to_radians();
        } else if input.snapping && input.snap.angle_deg > 0.0 {
            angle = snap_to(angle.to_degrees(), input.snap.angle_deg).to_radians();
        }
        let turn = Quatd::from_axis_angle(axis, angle);
        let xforms = self
            .start
            .iter()
            .map(|(guid, xf)| {
                (
                    *guid,
                    Xform {
                        position: self.pivot.position
                            + turn.rotate(xf.position - self.pivot.position),
                        rotation: (turn * xf.rotation).normalize(),
                        scale: xf.scale,
                    },
                )
            })
            .collect();
        Some(DragResult {
            xforms,
            text: format!("Turned {:.1}°", angle.to_degrees()),
            surface: None,
        })
    }

    fn scale(&self, input: &DragInput<'_>) -> Option<DragResult> {
        let g = &self.gizmo;
        let ray = input.view.ray(input.point);
        let ratio = |a: f64, b: f64| if a.abs() < 1e-9 { 1.0 } else { b / a };
        let (mut factor, axes): (f64, [bool; 3]) = match (self.handle, self.grab) {
            (Handle::Axis(i), Grab::Line(s0)) => {
                let s = ray.closest_on_line(g.origin, g.axis(i))?;
                let mut on = [false; 3];
                on[i] = true;
                (ratio(s0, s), on)
            }
            (Handle::Plane(n), Grab::Point(p0)) => {
                let p = ray.at(ray.plane_hit(g.origin, g.axis(n))?);
                let mut on = [true; 3];
                on[n] = false;
                (ratio((p0 - g.origin).length(), (p - g.origin).length()), on)
            }
            _ => {
                let o = input.view.project(g.origin)?;
                (ratio(dist(self.from, o), dist(input.point, o)), [true; 3])
            }
        };
        if let Some(typed) = self.typed_value() {
            factor = typed;
        }
        factor = factor.clamp(1e-3, 1e3);
        let step = if input.snapping {
            input.snap.scale_step
        } else {
            0.0
        };
        let mut f = Vec3d::ONE;
        for (i, on) in axes.iter().enumerate() {
            if !on {
                continue;
            }
            let base = self.pivot.scale.component(i);
            let mut k = factor;
            if step > 0.0 && self.typed_value().is_none() && base.abs() > 1e-12 {
                k = (snap_to(base * factor, step) / base).max(step / base.abs());
            }
            f = f.with_component(i, k);
        }
        let inv = g.axes.conjugate();
        let xforms = self
            .start
            .iter()
            .map(|(guid, xf)| {
                let local = inv.rotate(xf.position - g.origin).scale_by(f);
                (
                    *guid,
                    Xform {
                        position: g.origin + g.axes.rotate(local),
                        rotation: xf.rotation,
                        scale: scale_in_axes(xf, g.axes, f),
                    },
                )
            })
            .collect();
        let shown = axes
            .iter()
            .position(|on| *on)
            .map_or(1.0, |i| f.component(i));
        Some(DragResult {
            xforms,
            text: format!("Scaled ×{shown:.3}"),
            surface: None,
        })
    }
}

/// `xf`'s scale after scaling by `f` along `axes`: exact when its axes are the gizmo's or `f`
/// is uniform; otherwise each of its axes takes the factor of the gizmo axis nearest it.
fn scale_in_axes(xf: &Xform, axes: Quatd, f: Vec3d) -> Vec3d {
    if (f.x - f.y).abs() < 1e-12 && (f.y - f.z).abs() < 1e-12 {
        return xf.scale * f.x;
    }
    let mut out = xf.scale;
    for j in 0..3 {
        let own = xf.rotation.rotate(Vec3d::axis(j));
        let nearest = (0..3)
            .max_by(|a, b| {
                own.dot(axes.rotate(Vec3d::axis(*a)))
                    .abs()
                    .total_cmp(&own.dot(axes.rotate(Vec3d::axis(*b))).abs())
            })
            .unwrap_or(j);
        out = out.with_component(j, xf.scale.component(j) * f.component(nearest));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(view: View<'a>, point: [f64; 2]) -> DragInput<'a> {
        DragInput {
            view,
            point,
            snap: SnapSettings::default(),
            snapping: false,
            surface: None,
            lift: 0.0,
            units: Units::Metres,
        }
    }

    /// A tiny deterministic generator for the property tests.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.next()
        }
    }

    fn setup(origin: Vec3d) -> (Camera, Xform) {
        let camera = Camera::looking_at(origin + Vec3d::new(3.0, 2.5, 6.0), origin);
        (camera, Xform::at(origin))
    }

    #[test]
    fn handles_are_found_where_they_are_drawn() {
        let (camera, pivot) = setup(Vec3d::ZERO);
        let view = View {
            camera: &camera,
            size: [800.0, 600.0],
        };
        for mode in [GizmoMode::Translate, GizmoMode::Rotate, GizmoMode::Scale] {
            let gizmo = Gizmo::new(mode, &pivot, false);
            let mut drawn = Overlay::default();
            gizmo.draw(&view, None, &mut drawn);
            assert!(!drawn.lines.is_empty(), "{mode:?}");
            let len = gizmo.length(&view);
            for axis in 0..3 {
                let p = match mode {
                    GizmoMode::Rotate => {
                        let u = gizmo.axis((axis + 1) % 3);
                        let v = gizmo.axis((axis + 2) % 3);
                        view.project(
                            pivot.position
                                + (u * std::f64::consts::FRAC_1_SQRT_2
                                    + v * std::f64::consts::FRAC_1_SQRT_2)
                                    * len,
                        )
                    }
                    _ => view.project(pivot.position + gizmo.axis(axis) * len * 0.8),
                }
                .unwrap();
                assert_eq!(
                    gizmo.hit(&view, p),
                    Some(Handle::Axis(axis)),
                    "{mode:?} {axis}"
                );
            }
            let o = view.project(pivot.position).unwrap();
            if mode != GizmoMode::Rotate {
                assert_eq!(gizmo.hit(&view, o), Some(Handle::Screen));
                let corner = view
                    .project(pivot.position + (gizmo.axis(0) + gizmo.axis(2)) * len * 0.32)
                    .unwrap();
                assert_eq!(gizmo.hit(&view, corner), Some(Handle::Plane(1)), "{mode:?}");
            }
            assert_eq!(gizmo.hit(&view, [2.0, 2.0]), None);
        }
    }

    /// Far from the origin the drag is as exact as near it: an axis drag moves only along its
    /// axis, dragging back returns to the start, grid snapping lands on grid lines, and a turn
    /// and its opposite cancel.
    #[test]
    fn far_origin_drags_are_exact() {
        let mut rng = Rng(7);
        let mut ran = 0;
        for round in 0..200 {
            let scale = 10f64.powf(rng.range(0.0, 8.0));
            let origin = Vec3d::new(
                rng.range(-1.0, 1.0) * scale,
                rng.range(-1.0, 1.0) * scale.min(1e4),
                rng.range(-1.0, 1.0) * scale,
            );
            let (camera, pivot) = setup(origin);
            let view = View {
                camera: &camera,
                size: [800.0, 600.0],
            };
            let gizmo = Gizmo::new(GizmoMode::Translate, &pivot, false);
            let axis = round % 3;
            let len = gizmo.length(&view);
            let grab = view.project(origin + gizmo.axis(axis) * len * 0.7).unwrap();
            let start = vec![(1, pivot)];
            let drag =
                Drag::begin(gizmo, Handle::Axis(axis), &input(view, grab), pivot, start).unwrap();
            let moved = [
                grab[0] + rng.range(-200.0, 200.0),
                grab[1] + rng.range(-150.0, 150.0),
            ];
            let Some(out) = drag.update(&input(view, moved)) else {
                continue;
            };
            ran += 1;
            let p = out.xforms[0].1.position;
            for other in (0..3).filter(|o| *o != axis) {
                assert_eq!(
                    p.component(other),
                    origin.component(other),
                    "round {round}: axis {axis} drag moved {other} at {scale:e}"
                );
            }
            let back = drag.update(&input(view, grab)).unwrap().xforms[0]
                .1
                .position;
            assert!(
                back.distance(origin) <= 1e-6 + scale * 1e-15,
                "round {round}: back {back:?} vs {origin:?}"
            );
            // Grid snapping: the dragged component lands on a 1 mm grid line.
            let mut snapped = input(view, moved);
            snapped.snapping = true;
            snapped.snap.grid_m = 0.001;
            let p = drag.update(&snapped).unwrap().xforms[0]
                .1
                .position
                .component(axis);
            let cells = p / 0.001;
            assert!(
                (cells - cells.round()).abs() < 1e-3 || scale > 1e12,
                "round {round}: {p} is off the grid"
            );
            // Typed numbers are exact.
            let mut typed = drag.clone();
            for c in "0.125".chars() {
                typed.type_char(c);
            }
            let p = typed.update(&input(view, moved)).unwrap().xforms[0]
                .1
                .position;
            assert_eq!(p.component(axis), origin.component(axis) + 0.125);
        }
        assert!(ran > 180, "only {ran} of 200 drags gave a result");
    }

    #[test]
    fn rotation_snaps_and_cancels_far_away() {
        let origin = Vec3d::new(9.0e6, 120.0, -4.0e6);
        let (camera, pivot) = setup(origin);
        let view = View {
            camera: &camera,
            size: [800.0, 600.0],
        };
        let gizmo = Gizmo::new(GizmoMode::Rotate, &pivot, false);
        let child = Xform::at(origin + Vec3d::new(2.0, 0.0, 0.0));
        let len = gizmo.length(&view);
        let grab = view.project(origin + gizmo.axis(2) * len).unwrap();
        let grab = view
            .project(
                origin
                    + (gizmo.axis(0) * std::f64::consts::FRAC_1_SQRT_2
                        + gizmo.axis(2) * std::f64::consts::FRAC_1_SQRT_2)
                        * len,
            )
            .unwrap_or(grab);
        let drag = Drag::begin(
            gizmo,
            Handle::Axis(1),
            &input(view, grab),
            pivot,
            vec![(1, pivot), (2, child)],
        )
        .unwrap();
        let mut typed = drag.clone();
        for c in "90".chars() {
            typed.type_char(c);
        }
        let out = typed.update(&input(view, grab)).unwrap();
        let moved = out.xforms[1].1.position - origin;
        assert!(
            (moved - Vec3d::new(0.0, 0.0, -2.0)).length() < 1e-9,
            "{moved:?}"
        );
        let mut snapped = input(view, [grab[0] + 37.0, grab[1] + 11.0]);
        snapped.snapping = true;
        snapped.snap.angle_deg = 15.0;
        let out = drag.update(&snapped).unwrap();
        let angle = out.xforms[0]
            .1
            .rotation
            .angle_to(Quatd::IDENTITY)
            .to_degrees();
        let steps = angle / 15.0;
        assert!((steps - steps.round()).abs() < 1e-6, "{angle}");
        assert_eq!(
            drag.update(&input(view, grab)).unwrap().xforms[1]
                .1
                .position,
            child.position
        );
    }

    #[test]
    fn scale_moves_children_and_snaps_steps() {
        let (camera, pivot) = setup(Vec3d::new(5.0, 0.0, 5.0));
        let view = View {
            camera: &camera,
            size: [800.0, 600.0],
        };
        let gizmo = Gizmo::new(GizmoMode::Scale, &pivot, false);
        let child = Xform::at(pivot.position + Vec3d::new(1.0, 1.0, 0.0));
        let o = view.project(pivot.position).unwrap();
        let from = [o[0] + 40.0, o[1]];
        let drag = Drag::begin(
            gizmo,
            Handle::Screen,
            &input(view, from),
            pivot,
            vec![(1, pivot), (2, child)],
        )
        .unwrap();
        let out = drag.update(&input(view, [o[0] + 80.0, o[1]])).unwrap();
        assert!((out.xforms[0].1.scale - Vec3d::ONE * 2.0).length() < 1e-9);
        assert!(
            (out.xforms[1].1.position - (pivot.position + Vec3d::new(2.0, 2.0, 0.0))).length()
                < 1e-9
        );
        let mut snapped = input(view, [o[0] + 61.0, o[1]]);
        snapped.snapping = true;
        snapped.snap.scale_step = 0.25;
        let s = drag.update(&snapped).unwrap().xforms[0].1.scale.x;
        assert!((s - 1.5).abs() < 1e-9, "{s}");
    }

    #[test]
    fn the_screen_handle_lands_on_surfaces_and_aligns() {
        let (camera, pivot) = setup(Vec3d::ZERO);
        let view = View {
            camera: &camera,
            size: [800.0, 600.0],
        };
        let gizmo = Gizmo::new(GizmoMode::Translate, &pivot, false);
        let o = view.project(pivot.position).unwrap();
        let drag = Drag::begin(
            gizmo,
            Handle::Screen,
            &input(view, o),
            pivot,
            vec![(1, pivot)],
        )
        .unwrap();
        let slope = Vec3d::new(0.0, 1.0, 1.0).normalize_or_zero();
        let surface = move |ray: &Ray| -> Option<(Vec3d, Vec3d)> {
            let t = ray.plane_hit(Vec3d::new(0.0, -3.0, 0.0), slope)?;
            Some((ray.at(t), slope))
        };
        let mut on = input(view, [o[0] + 30.0, o[1] + 40.0]);
        on.snap.surface = true;
        on.snap.align_to_normal = true;
        on.surface = Some(&surface);
        on.lift = 0.5;
        let out = drag.update(&on).unwrap();
        let (hit, normal) = out.surface.unwrap();
        let xf = out.xforms[0].1;
        assert!((xf.position - (hit + normal * 0.5)).length() < 1e-9);
        assert!((xf.rotation.rotate(Vec3d::Y) - slope).length() < 1e-9);
    }
}
