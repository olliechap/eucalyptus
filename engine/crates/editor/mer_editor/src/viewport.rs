//! Pictures of assets as egui textures: the World view and the Content thumbnails.
//! Meshes are drawn by the CPU preview renderer in `mer_renderer` until the GPU renderer
//! draws into the studio.

use std::collections::HashMap;
use std::path::Path;
use std::time::SystemTime;

use egui::{
    pos2, vec2, Align2, Color32, ColorImage, Context, Mesh, Pos2, Rect, Response, Sense, Stroke,
    TextureHandle, TextureOptions, Ui,
};
use mer_asset_pipeline::{decode_png, decode_wav, mesh_bounds, AssetKind, SourceLoader};
use mer_io::{DirMount, Vfs};
use mer_math::Vec3;
use mer_renderer::{draw_mesh, fit_unit_box, MeshCamera, MeshLight, MESH_CLEAR};

use crate::project::Asset;
use crate::theme::{self, size, Palette};

/// A mesh ready to draw, at its real size and fitted into the unit box.
#[derive(Clone, Debug)]
pub struct LoadedMesh {
    pub path: String,
    pub name: String,
    /// In the file's units: metres, for glTF.
    pub positions: Vec<[f32; 3]>,
    /// Scaled and centred into the 0..1 box the preview camera looks at, so any mesh fills a
    /// preview the same way.
    pub fitted: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub vertices: usize,
    pub triangles: usize,
    /// In the file's units.
    pub bounds: Option<([f32; 3], [f32; 3])>,
}

impl LoadedMesh {
    /// Width (x), height (y) and depth (z) in the file's units.
    pub fn size(&self) -> Option<[f32; 3]> {
        let (min, max) = self.bounds?;
        Some([max[0] - min[0], max[1] - min[1], max[2] - min[2]])
    }

    /// The points to draw, the centre of their box and its largest side.
    fn frame(&self, scale: Scale) -> (&[[f32; 3]], Vec3, f32) {
        match (scale, self.bounds) {
            (Scale::Real, Some((min, max))) => {
                let center = Vec3::new(
                    (min[0] + max[0]) * 0.5,
                    (min[1] + max[1]) * 0.5,
                    (min[2] + max[2]) * 0.5,
                );
                let extent = (0..3)
                    .map(|axis| max[axis] - min[axis])
                    .fold(1e-4, f32::max);
                (&self.positions, center, extent)
            }
            _ => (&self.fitted, Vec3::new(0.5, 0.5, 0.5), 1.0),
        }
    }
}

/// Loads a glTF mesh by its path relative to `root`.
pub fn load_mesh(root: &Path, path: &str) -> Result<LoadedMesh, String> {
    let vfs = Vfs::new();
    vfs.mount(Box::new(DirMount::new(root)), 0);
    let (_, mesh) = SourceLoader::new()
        .load_mesh(&vfs, path)
        .map_err(|err| err.to_string())?;
    Ok(LoadedMesh {
        path: path.to_string(),
        name: mesh.name.clone(),
        vertices: mesh.positions.len(),
        triangles: mesh.triangle_count(),
        bounds: mesh_bounds(&mesh.positions),
        fitted: fit_unit_box(&mesh.positions),
        positions: mesh.positions,
        indices: mesh.indices,
    })
}

/// A length in metres the way people say it: `2.4 m`, `30 cm`, `4 mm`.
pub fn metres(value: f32) -> String {
    let trim = |text: String| {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            text
        }
    };
    let size = value.abs();
    if size == 0.0 {
        "0 m".to_string()
    } else if size >= 100.0 {
        format!("{value:.0} m")
    } else if size >= 1.0 {
        format!("{} m", trim(format!("{value:.2}")))
    } else if size >= 0.01 {
        format!("{} cm", trim(format!("{:.1}", value * 100.0)))
    } else {
        format!("{} mm", trim(format!("{:.2}", value * 1000.0)))
    }
}

/// "2.4 m wide, 1.2 m tall, 30 cm deep".
pub fn size_words(size: [f32; 3]) -> String {
    format!(
        "{} wide, {} tall, {} deep",
        metres(size[0]),
        metres(size[1]),
        metres(size[2])
    )
}

/// A round grid step near `wanted`: 1, 2 or 5 times a power of ten.
pub fn nice_step(wanted: f32) -> f32 {
    let wanted = wanted.max(1e-4);
    let power = 10f32.powf(wanted.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * power)
        .find(|step| *step >= wanted)
        .unwrap_or(10.0 * power)
}

/// Where the orbit camera sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
    /// In multiples of the mesh's largest side, so every mesh starts framed the same way.
    pub distance: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.9,
        }
    }
}

impl Orbit {
    /// The camera around the unit box.
    pub fn camera(&self) -> MeshCamera {
        MeshCamera::orbit(self.yaw, self.pitch).with_distance(self.distance)
    }

    /// The camera around a box centred on `target` whose largest side is `extent`.
    fn camera_on(&self, target: Vec3, extent: f32) -> MeshCamera {
        let home = MeshCamera::orbit(self.yaw, self.pitch);
        let back = (home.eye - home.target).normalize_or_zero();
        MeshCamera {
            eye: target + back * (self.distance * extent),
            target,
            ..home
        }
    }
}

/// How large the mesh is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    /// Scaled to fill the view; the grid has no units.
    #[default]
    Fit,
    /// At its size in metres, on a grid labelled in metres.
    Real,
}

/// Which way the view looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Projection {
    /// An orbit camera with perspective.
    #[default]
    Orbit,
    /// Side-on and orthographic, X to the right and Y up, for 2D games.
    Side,
}

/// The 2D view: the point at its centre and the height it shows, in the mesh's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideView {
    pub center: [f32; 2],
    pub height: f32,
}

/// How much the 2D view flattens depth before drawing. The CPU renderer only draws in
/// perspective; with depth squashed to a thousandth, perspective changes sizes by under
/// 0.1%, so the picture is orthographic to the pixel.
const SQUASH: f32 = 1e-3;
/// The renderer's field of view.
const FOV: f32 = 0.9;

/// What the texture shows, to redraw only when it changes.
#[derive(Clone, Debug, PartialEq)]
struct DrawKey {
    path: String,
    projection: Projection,
    scale: Scale,
    camera: [f32; 3],
    size: [u32; 2],
}

/// Draws `positions` with transparent background pixels, so the studio's backdrop shows
/// through.
fn render(
    positions: &[[f32; 3]],
    indices: &[u32],
    camera: MeshCamera,
    size: [u32; 2],
) -> ColorImage {
    // A key light far above and behind the camera, a little to the left: the top is brightest,
    // the left face next, the right face darkest. Being far away makes it act like the sun, so
    // every triangle of a flat face gets the same shade.
    let back = (camera.eye - camera.target).normalize_or_zero();
    let left = back.cross(Vec3::Y).normalize_or_zero();
    let light = MeshLight {
        position: camera.target + (back + Vec3::Y + left * 0.4) * 500.0,
    };
    let frame = draw_mesh(positions, indices, camera, light, size[0], size[1]);
    let mut rgba = frame.rgba;
    for pixel in rgba.as_chunks_mut::<4>().0 {
        if *pixel == MESH_CLEAR {
            *pixel = [0, 0, 0, 0];
        }
    }
    ColorImage::from_rgba_unmultiplied([size[0] as usize, size[1] as usize], &rgba)
}

/// The 2D camera: at -Z looking along +Z, so X runs right and Y up, one unit tall at z = 0.
fn side_camera() -> MeshCamera {
    let distance = 0.5 / (FOV * 0.5).tan();
    MeshCamera {
        eye: Vec3::new(0.0, 0.0, -distance),
        target: Vec3::ZERO,
        up: Vec3::Y,
        fov_y: FOV,
    }
}

/// Moves `positions` into the 2D camera's space: `view` centred, one view-height tall, depth
/// squashed flat around `depth`.
fn side_positions(positions: &[[f32; 3]], view: SideView, depth: f32) -> Vec<[f32; 3]> {
    let scale = 1.0 / view.height.max(1e-6);
    positions
        .iter()
        .map(|p| {
            [
                (p[0] - view.center[0]) * scale,
                (p[1] - view.center[1]) * scale,
                (p[2] - depth) * scale * SQUASH,
            ]
        })
        .collect()
}

/// The World view: a backdrop, a grid, the mesh and an axis gizmo. In the orbit view, drag
/// to orbit and scroll to zoom; in the 2D view, drag to pan and scroll to zoom.
#[derive(Default)]
pub struct MeshView {
    pub orbit: Orbit,
    pub projection: Projection,
    pub scale: Scale,
    /// `None` frames the mesh on the next draw.
    pub side: Option<SideView>,
    /// The mesh and scale `side` was framed for.
    side_for: Option<(String, Scale)>,
    texture: Option<TextureHandle>,
    drawn: Option<DrawKey>,
    /// What one grid square measures, for the overlay.
    pub grid_step: Option<f32>,
    /// Physical pixels per mesh unit in the 2D view.
    pub pixels_per_unit: Option<f32>,
}

impl MeshView {
    /// Back to the starting view.
    pub fn reset(&mut self) {
        self.orbit = Orbit::default();
        self.side = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        mesh: Option<&LoadedMesh>,
        p: &Palette,
    ) -> Response {
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let (top, bottom) = if p.dark {
            (Color32::from_rgb(30, 34, 32), Color32::from_rgb(16, 18, 17))
        } else {
            (
                Color32::from_rgb(236, 239, 236),
                Color32::from_rgb(214, 219, 215),
            )
        };
        painter.add(gradient(rect, top, bottom));
        let pixels = ui.ctx().pixels_per_point();
        let size = [
            (rect.width() * pixels).clamp(16.0, 2400.0) as u32,
            (rect.height() * pixels).clamp(16.0, 1600.0) as u32,
        ];
        match self.projection {
            Projection::Orbit => self.show_orbit(ui, &painter, &response, rect, mesh, size, p),
            Projection::Side => self.show_side(ui, &painter, &response, rect, mesh, size, p),
        }
        response
    }

    #[allow(clippy::too_many_arguments)]
    fn show_orbit(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        response: &Response,
        rect: Rect,
        mesh: Option<&LoadedMesh>,
        size: [u32; 2],
        p: &Palette,
    ) {
        if response.dragged() {
            let delta = response.drag_delta();
            self.orbit.yaw -= delta.x * 0.008;
            self.orbit.pitch = (self.orbit.pitch + delta.y * 0.006).clamp(-0.35, 0.75);
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.orbit.distance =
                    (self.orbit.distance * (1.0 - scroll * 0.002)).clamp(1.2, 9.0);
            }
        }
        if response.double_clicked() {
            self.reset();
        }
        self.pixels_per_unit = None;
        let scale = if mesh.is_some_and(|mesh| mesh.bounds.is_some()) {
            self.scale
        } else {
            Scale::Fit
        };
        let (positions, center, extent) = match mesh {
            Some(mesh) => mesh.frame(scale),
            None => (&[][..], Vec3::new(0.5, 0.5, 0.5), 1.0),
        };
        let camera = self.orbit.camera_on(center, extent);
        let pixels = ui.ctx().pixels_per_point();
        let to_screen = |point: Vec3| -> Option<Pos2> {
            let [x, y] = camera.project(point, size[0], size[1])?;
            Some(rect.min + vec2(x / pixels, y / pixels))
        };
        match scale {
            Scale::Fit => {
                self.grid_step = None;
                draw_grid(painter, &to_screen, (0.5, 0.5), 0.5, false, p);
            }
            Scale::Real => {
                let step = nice_step(extent / 3.0);
                self.grid_step = Some(step);
                let snap = |value: f32| (value / step).round() * step;
                draw_grid(
                    painter,
                    &to_screen,
                    (snap(center.x), snap(center.z)),
                    step,
                    true,
                    p,
                );
            }
        }
        if let Some(mesh) = mesh {
            let key = DrawKey {
                path: mesh.path.clone(),
                projection: Projection::Orbit,
                scale,
                camera: [self.orbit.yaw, self.orbit.pitch, self.orbit.distance],
                size,
            };
            self.paint_mesh(ui, painter, rect, key, || {
                render(positions, &mesh.indices, camera, size)
            });
        }
        draw_gizmo(painter, rect, &camera, p);
    }

    #[allow(clippy::too_many_arguments)]
    fn show_side(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        response: &Response,
        rect: Rect,
        mesh: Option<&LoadedMesh>,
        size: [u32; 2],
        p: &Palette,
    ) {
        let scale = if mesh.is_some_and(|mesh| mesh.bounds.is_some()) {
            self.scale
        } else {
            Scale::Fit
        };
        let frame_for = mesh.map(|mesh| (mesh.path.clone(), scale));
        if self.side_for != frame_for {
            self.side_for = frame_for;
            self.side = None;
        }
        let (positions, center, extent) = match mesh {
            Some(mesh) => mesh.frame(scale),
            None => (&[][..], Vec3::new(0.5, 0.5, 0.5), 1.0),
        };
        let aspect = rect.width() / rect.height().max(1.0);
        let mut view = self.side.unwrap_or_else(|| {
            let (width, height) = match (scale, mesh.and_then(LoadedMesh::size)) {
                (Scale::Real, Some(size)) => (size[0], size[1]),
                _ => (1.0, 1.0),
            };
            SideView {
                center: [center.x, center.y],
                height: (height.max(width / aspect) * 1.25).max(extent * 0.05),
            }
        });
        let per_point = rect.height() / view.height;
        if response.dragged() {
            let delta = response.drag_delta();
            view.center[0] -= delta.x / per_point;
            view.center[1] += delta.y / per_point;
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll != 0.0 {
                // Zoom about the pointer, so what is under it stays under it.
                let pointer = response.hover_pos().unwrap_or(rect.center()) - rect.center();
                let before = [
                    view.center[0] + pointer.x / per_point,
                    view.center[1] - pointer.y / per_point,
                ];
                view.height =
                    (view.height * (1.0 - scroll * 0.002)).clamp(extent * 0.002, extent * 200.0);
                let per_point = rect.height() / view.height;
                view.center = [
                    before[0] - pointer.x / per_point,
                    before[1] + pointer.y / per_point,
                ];
            }
        }
        if response.double_clicked() {
            self.side = None;
            return;
        }
        self.side = Some(view);
        let per_point = rect.height() / view.height;
        self.pixels_per_unit = Some(per_point * ui.ctx().pixels_per_point());
        let to_screen = |x: f32, y: f32| {
            rect.center()
                + vec2(
                    (x - view.center[0]) * per_point,
                    (view.center[1] - y) * per_point,
                )
        };
        let step = nice_step(view.height / 6.0);
        self.grid_step = (scale == Scale::Real).then_some(step);
        draw_side_grid(
            painter,
            rect,
            view,
            step,
            scale == Scale::Real,
            &to_screen,
            p,
        );
        if let Some(mesh) = mesh {
            let key = DrawKey {
                path: mesh.path.clone(),
                projection: Projection::Side,
                scale,
                camera: [view.center[0], view.center[1], view.height],
                size,
            };
            self.paint_mesh(ui, painter, rect, key, || {
                let flat = side_positions(positions, view, center.z);
                render(&flat, &mesh.indices, side_camera(), size)
            });
        }
    }

    /// Paints the mesh texture, drawing it again when `key` changed.
    fn paint_mesh(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        rect: Rect,
        key: DrawKey,
        draw: impl FnOnce() -> ColorImage,
    ) {
        if self.drawn.as_ref() != Some(&key) || self.texture.is_none() {
            let image = draw();
            match &mut self.texture {
                Some(texture) => texture.set(image, TextureOptions::LINEAR),
                None => {
                    self.texture = Some(ui.ctx().load_texture(
                        "world-view",
                        image,
                        TextureOptions::LINEAR,
                    ))
                }
            }
            self.drawn = Some(key);
        }
        if let Some(texture) = &self.texture {
            painter.image(
                texture.id(),
                rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
}

fn gradient(rect: Rect, top: Color32, bottom: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    mesh
}

fn grid_color(p: &Palette) -> Color32 {
    if p.dark {
        Color32::from_white_alpha(40)
    } else {
        Color32::from_black_alpha(46)
    }
}

const X_AXIS: Color32 = Color32::from_rgb(214, 96, 96);
const Y_AXIS: Color32 = Color32::from_rgb(110, 190, 110);
const Z_AXIS: Color32 = Color32::from_rgb(96, 140, 230);

/// A ground grid on y = 0 around `center` (x, z), fading with distance. With `labels`, the
/// grid is in metres: the world's X and Z axes are coloured where they cross it and every
/// other line along X is labelled.
fn draw_grid(
    painter: &egui::Painter,
    to_screen: &dyn Fn(Vec3) -> Option<Pos2>,
    center: (f32, f32),
    step: f32,
    labels: bool,
    p: &Palette,
) {
    const HALF: i32 = 12;
    let base = grid_color(p);
    let reach = HALF as f32 * step;
    for line in -HALF..=HALF {
        let offset = line as f32 * step;
        let fade = 1.0 - (line.abs() as f32 / (HALF as f32 + 1.0));
        for along_x in [true, false] {
            // The line runs along X at z = center.z + offset, or along Z at x = center.x + offset.
            let across = if along_x { center.1 } else { center.0 } + offset;
            let axis = if labels {
                (across.abs() < step * 0.25).then_some(if along_x { X_AXIS } else { Z_AXIS })
            } else {
                (line == 0).then_some(if along_x { X_AXIS } else { Z_AXIS })
            };
            let stroke = match axis {
                Some(color) => Stroke::new(1.4, color.gamma_multiply(0.75)),
                None => Stroke::new(1.0, base.gamma_multiply(fade * fade)),
            };
            let point = |t: f32| {
                if along_x {
                    Vec3::new(center.0 + t, 0.0, across)
                } else {
                    Vec3::new(across, 0.0, center.1 + t)
                }
            };
            let segments = 24;
            for i in 0..segments {
                let a = -reach + 2.0 * reach * i as f32 / segments as f32;
                let b = -reach + 2.0 * reach * (i + 1) as f32 / segments as f32;
                let edge = (a.abs().max(b.abs()) / reach).clamp(0.0, 1.0);
                let stroke =
                    Stroke::new(stroke.width, stroke.color.gamma_multiply(1.0 - edge * edge));
                if let (Some(from), Some(to)) = (to_screen(point(a)), to_screen(point(b))) {
                    painter.line_segment([from, to], stroke);
                }
            }
        }
    }
    if labels {
        for line in (-6..=6).step_by(2) {
            let x = center.0 + line as f32 * step;
            if let Some(at) = to_screen(Vec3::new(x, 0.0, center.1)) {
                painter.text(
                    at + vec2(0.0, 4.0),
                    Align2::CENTER_TOP,
                    metres(x),
                    theme::body(size::TINY - 1.0),
                    p.text3,
                );
            }
        }
    }
}

/// The 2D grid, drawn in screen space: lines every `step`, the X and Y axes coloured, and
/// with `labels`, metre labels along the bottom and left edges like a ruler.
#[allow(clippy::too_many_arguments)]
fn draw_side_grid(
    painter: &egui::Painter,
    rect: Rect,
    view: SideView,
    step: f32,
    labels: bool,
    to_screen: &dyn Fn(f32, f32) -> Pos2,
    p: &Palette,
) {
    let base = grid_color(p);
    let half_w = view.height * rect.width() / rect.height().max(1.0) * 0.5;
    let half_h = view.height * 0.5;
    let first_x = ((view.center[0] - half_w) / step).floor() as i64;
    let last_x = ((view.center[0] + half_w) / step).ceil() as i64;
    let first_y = ((view.center[1] - half_h) / step).floor() as i64;
    let last_y = ((view.center[1] + half_h) / step).ceil() as i64;
    let font = theme::body(size::TINY - 1.0);
    for i in first_x..=last_x {
        let x = i as f32 * step;
        let at = to_screen(x, 0.0).x;
        let color = if i == 0 {
            Y_AXIS.gamma_multiply(0.7)
        } else {
            base
        };
        painter.vline(at, rect.y_range(), Stroke::new(1.0, color));
        if labels && i % 2 == 0 {
            painter.text(
                pos2(at + 3.0, rect.bottom() - 4.0),
                Align2::LEFT_BOTTOM,
                metres(x),
                font.clone(),
                p.text3,
            );
        }
    }
    for i in first_y..=last_y {
        let y = i as f32 * step;
        let at = to_screen(0.0, y).y;
        let color = if i == 0 {
            X_AXIS.gamma_multiply(0.7)
        } else {
            base
        };
        painter.hline(rect.x_range(), at, Stroke::new(1.0, color));
        if labels && i % 2 == 0 {
            painter.text(
                pos2(rect.left() + 6.0, at - 2.0),
                Align2::LEFT_BOTTOM,
                metres(y),
                font.clone(),
                p.text3,
            );
        }
    }
}

/// Which way X, Y and Z point, in the bottom-left corner.
fn draw_gizmo(painter: &egui::Painter, rect: Rect, camera: &MeshCamera, p: &Palette) {
    let center = rect.left_bottom() + vec2(44.0, -44.0);
    painter.circle_filled(center, 30.0, p.surface.gamma_multiply(0.7));
    let forward = (camera.target - camera.eye).normalize_or_zero();
    let right = camera.up.cross(forward).normalize_or_zero();
    let up = forward.cross(right);
    let mut axes = [
        (Vec3::X, "X", Color32::from_rgb(232, 104, 104)),
        (Vec3::Y, "Y", Color32::from_rgb(130, 214, 120)),
        (Vec3::Z, "Z", Color32::from_rgb(104, 150, 240)),
    ];
    // Far axes first, so near ones draw on top.
    axes.sort_by(|a, b| b.0.dot(forward).total_cmp(&a.0.dot(forward)));
    for (axis, label, color) in axes {
        let tip = center + vec2(axis.dot(right), -axis.dot(up)) * 21.0;
        painter.line_segment([center, tip], Stroke::new(2.0, color));
        painter.circle_filled(tip, 7.5, color);
        painter.text(
            tip,
            egui::Align2::CENTER_CENTER,
            label,
            crate::theme::strong(9.5),
            Color32::from_rgb(16, 18, 17),
        );
    }
}

/// A small picture of an asset.
#[derive(Clone)]
pub enum Thumb {
    Texture(TextureHandle),
    /// Peak levels for a waveform, 0..=1.
    Wave(Vec<f32>),
    /// Data files, and files that did not decode.
    None,
}

/// Thumbnails by path, rebuilt when a file changes.
#[derive(Default)]
pub struct Thumbnails {
    cache: HashMap<String, (Option<SystemTime>, Thumb)>,
}

impl Thumbnails {
    /// The thumbnail for `asset`. Builds at most `budget` new ones per frame and asks for
    /// another frame when it runs out.
    pub fn get(
        &mut self,
        ctx: &Context,
        root: &Path,
        asset: &Asset,
        budget: &mut u32,
    ) -> Option<Thumb> {
        if let Some((stamp, thumb)) = self.cache.get(&asset.path) {
            if *stamp == asset.modified {
                return Some(thumb.clone());
            }
        }
        if *budget == 0 {
            ctx.request_repaint();
            return None;
        }
        *budget -= 1;
        let thumb = build(ctx, root, asset);
        self.cache
            .insert(asset.path.clone(), (asset.modified, thumb.clone()));
        Some(thumb)
    }
}

fn build(ctx: &Context, root: &Path, asset: &Asset) -> Thumb {
    let full = root.join(&asset.path);
    let image = match asset.kind {
        AssetKind::Mesh => load_mesh(root, &asset.path).ok().map(|mesh| {
            render(
                &mesh.fitted,
                &mesh.indices,
                Orbit::default().camera().with_distance(2.5),
                [320, 240],
            )
        }),
        AssetKind::Image => std::fs::read(&full)
            .ok()
            .and_then(|bytes| decode_png(&bytes).ok())
            .map(|image| shrink(image.width, image.height, &image.rgba, 320)),
        AssetKind::Audio => {
            return std::fs::read(&full)
                .ok()
                .and_then(|bytes| decode_wav(&bytes).ok())
                .map_or(Thumb::None, |wav| Thumb::Wave(peaks(&wav.samples, 48)));
        }
        AssetKind::Data => None,
    };
    match image {
        Some(image) => Thumb::Texture(ctx.load_texture(
            format!("thumb:{}", asset.path),
            image,
            TextureOptions::LINEAR,
        )),
        None => Thumb::None,
    }
}

/// Nearest-neighbour shrink so the longest side is at most `max`.
fn shrink(width: u32, height: u32, rgba: &[u8], max: u32) -> ColorImage {
    let scale = (max as f32 / width.max(height) as f32).min(1.0);
    let (w, h) = (
        ((width as f32 * scale) as u32).max(1),
        ((height as f32 * scale) as u32).max(1),
    );
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let sx = (x * width / w).min(width - 1);
            let sy = (y * height / h).min(height - 1);
            let at = ((sy * width + sx) * 4) as usize;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &out)
}

/// The loudest sample in each of `bins` equal slices.
pub fn peaks(samples: &[f32], bins: usize) -> Vec<f32> {
    if samples.is_empty() {
        return vec![0.0; bins];
    }
    let per = samples.len().div_ceil(bins);
    samples
        .chunks(per)
        .map(|chunk| {
            chunk
                .iter()
                .fold(0.0f32, |peak, s| peak.max(s.abs()))
                .min(1.0)
        })
        .collect()
}

/// Paints a waveform from [`peaks`] into `rect`.
pub fn paint_wave(painter: &egui::Painter, rect: Rect, peaks: &[f32], color: Color32) {
    if peaks.is_empty() {
        return;
    }
    let step = rect.width() / peaks.len() as f32;
    for (i, peak) in peaks.iter().enumerate() {
        let x = rect.left() + step * (i as f32 + 0.5);
        let half = (peak * rect.height() * 0.45).max(1.0);
        painter.line_segment(
            [
                pos2(x, rect.center().y - half),
                pos2(x, rect.center().y + half),
            ],
            Stroke::new((step * 0.55).clamp(1.0, 4.0), color),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_renders_with_a_clear_background() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mesh = load_mesh(&root, "engine/content/meshes/box.gltf").unwrap();
        assert_eq!(mesh.triangles, 12);
        let image = render(
            &mesh.fitted,
            &mesh.indices,
            Orbit::default().camera(),
            [64, 48],
        );
        let clear = image.pixels.iter().filter(|px| px.a() == 0).count();
        assert!(
            clear > 0 && clear < 64 * 48,
            "some pixels are box, some backdrop"
        );
        assert_eq!(image.pixels[0].a(), 0, "the corner is backdrop");
        assert_eq!(
            mesh.size(),
            Some([1.0, 1.0, 1.0]),
            "the box is a metre cube"
        );
    }

    #[test]
    fn the_side_view_is_orthographic() {
        // A unit square face at z = 0 and the same square 5 view-heights behind it: drawn
        // side-on, both cover the same pixels to within a percent, as in an orthographic view.
        // In perspective the far one would be a fraction of the size.
        let square = |z: f32| {
            vec![
                [0.0, 0.0, z],
                [1.0, 0.0, z],
                [1.0, 1.0, z],
                [0.0, 0.0, z],
                [1.0, 1.0, z],
                [0.0, 1.0, z],
            ]
        };
        let view = SideView {
            center: [0.5, 0.5],
            height: 2.0,
        };
        let drawn = |z: f32| {
            let flat = side_positions(&square(z), view, 0.0);
            render(&flat, &[], side_camera(), [100, 100])
                .pixels
                .iter()
                .filter(|px| px.a() != 0)
                .count()
        };
        let (near, far) = (drawn(0.0), drawn(10.0));
        assert!(
            (near as i64 - far as i64).abs() * 100 <= near as i64,
            "{near} vs {far}"
        );
        // Half the view's height, squared: about a quarter of the pixels.
        assert!((2300..=2700).contains(&near), "{near}");
    }

    #[test]
    fn lengths_and_grid_steps_read_well() {
        assert_eq!(metres(2.4), "2.4 m");
        assert_eq!(metres(12.0), "12 m");
        assert_eq!(metres(0.3), "30 cm");
        assert_eq!(metres(0.025), "2.5 cm");
        assert_eq!(metres(0.004), "4 mm");
        assert_eq!(metres(0.0), "0 m");
        assert_eq!(metres(-1.5), "-1.5 m");
        assert_eq!(metres(250.0), "250 m");
        assert_eq!(
            size_words([2.4, 1.2, 0.3]),
            "2.4 m wide, 1.2 m tall, 30 cm deep"
        );
        assert_eq!(nice_step(0.3), 0.5);
        assert_eq!(nice_step(1.0), 1.0);
        assert_eq!(nice_step(1.1), 2.0);
        assert_eq!(nice_step(36.0), 50.0);
        assert!((nice_step(0.0012) - 0.002).abs() < 1e-6);
    }

    #[test]
    fn peaks_and_shrink_keep_their_shape() {
        assert_eq!(peaks(&[0.1, -0.9, 0.2, 0.3], 2), [0.9, 0.3]);
        assert_eq!(peaks(&[], 3), [0.0, 0.0, 0.0]);
        let image = shrink(4, 2, &[255; 32], 2);
        assert_eq!(image.size, [2, 1]);
    }
}
