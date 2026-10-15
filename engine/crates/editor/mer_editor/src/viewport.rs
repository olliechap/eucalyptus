//! Pictures of assets as egui textures: the orbit view in World and the Content thumbnails.
//! Meshes are drawn by the CPU preview renderer in `mer_renderer` until the GPU renderer
//! draws into the studio.

use std::collections::HashMap;
use std::path::Path;
use std::time::SystemTime;

use egui::{
    pos2, vec2, Color32, ColorImage, Context, Mesh, Pos2, Rect, Response, Sense, Stroke,
    TextureHandle, TextureOptions, Ui,
};
use mer_asset_pipeline::{decode_png, decode_wav, mesh_bounds, AssetKind, SourceLoader};
use mer_io::{DirMount, Vfs};
use mer_math::Vec3;
use mer_renderer::{draw_mesh, fit_unit_box, MeshCamera, MeshLight, MESH_CLEAR};

use crate::project::Asset;
use crate::theme::Palette;

/// A mesh ready to draw, fitted into the unit box the preview camera looks at.
#[derive(Clone, Debug)]
pub struct LoadedMesh {
    pub path: String,
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub vertices: usize,
    pub triangles: usize,
    /// In the file's own units.
    pub bounds: Option<([f32; 3], [f32; 3])>,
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
        positions: fit_unit_box(&mesh.positions),
        indices: mesh.indices,
    })
}

/// Where the orbit camera sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub yaw: f32,
    pub pitch: f32,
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
    pub fn camera(&self) -> MeshCamera {
        MeshCamera::orbit(self.yaw, self.pitch).with_distance(self.distance)
    }
}

/// Draws `mesh` with transparent background pixels, so the studio's backdrop shows through.
fn render(mesh: &LoadedMesh, camera: MeshCamera, size: [u32; 2]) -> ColorImage {
    // A key light far above and behind the camera, a little to the left: the top is brightest,
    // the left face next, the right face darkest. Being far away makes it act like the sun, so
    // every triangle of a flat face gets the same shade.
    let back = (camera.eye - camera.target).normalize_or_zero();
    let left = back.cross(Vec3::Y).normalize_or_zero();
    let light = MeshLight {
        position: camera.target + (back + Vec3::Y + left * 0.4) * 500.0,
    };
    let frame = draw_mesh(
        &mesh.positions,
        &mesh.indices,
        camera,
        light,
        size[0],
        size[1],
    );
    let mut rgba = frame.rgba;
    for pixel in rgba.as_chunks_mut::<4>().0 {
        if *pixel == MESH_CLEAR {
            *pixel = [0, 0, 0, 0];
        }
    }
    ColorImage::from_rgba_unmultiplied([size[0] as usize, size[1] as usize], &rgba)
}

/// The World view: a backdrop, a ground grid, the mesh, and an axis gizmo. Drag to orbit,
/// scroll to zoom.
#[derive(Default)]
pub struct MeshView {
    pub orbit: Orbit,
    texture: Option<TextureHandle>,
    drawn: Option<(String, Orbit, [u32; 2])>,
}

impl MeshView {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        mesh: Option<&LoadedMesh>,
        p: &Palette,
    ) -> Response {
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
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
            self.orbit = Orbit::default();
        }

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

        let camera = self.orbit.camera();
        let pixels = ui.ctx().pixels_per_point();
        let size = [
            (rect.width() * pixels).clamp(16.0, 2400.0) as u32,
            (rect.height() * pixels).clamp(16.0, 1600.0) as u32,
        ];
        let to_screen = |point: Vec3| -> Option<Pos2> {
            let [x, y] = camera.project(point, size[0], size[1])?;
            Some(rect.min + vec2(x / pixels, y / pixels))
        };
        draw_grid(&painter, &to_screen, p);

        if let Some(mesh) = mesh {
            let key = (mesh.path.clone(), self.orbit, size);
            if self.drawn.as_ref() != Some(&key) || self.texture.is_none() {
                let image = render(mesh, camera, size);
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
        draw_gizmo(&painter, rect, &camera, p);
        response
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

/// A ground grid on y = 0 around the unit box, fading with distance.
fn draw_grid(painter: &egui::Painter, to_screen: &dyn Fn(Vec3) -> Option<Pos2>, p: &Palette) {
    const HALF: i32 = 12;
    const STEP: f32 = 0.5;
    let base = if p.dark {
        Color32::from_white_alpha(40)
    } else {
        Color32::from_black_alpha(46)
    };
    for line in -HALF..=HALF {
        let offset = line as f32 * STEP;
        let fade = 1.0 - (line.abs() as f32 / (HALF as f32 + 1.0));
        let (color, width) = if line == 0 {
            (None, 1.4)
        } else {
            (Some(base.gamma_multiply(fade * fade)), 1.0)
        };
        let reach = HALF as f32 * STEP;
        for along_x in [true, false] {
            let point = |t: f32| {
                if along_x {
                    Vec3::new(0.5 + t, 0.0, 0.5 + offset)
                } else {
                    Vec3::new(0.5 + offset, 0.0, 0.5 + t)
                }
            };
            let axis = if along_x {
                Color32::from_rgb(214, 96, 96)
            } else {
                Color32::from_rgb(96, 140, 230)
            };
            let stroke = Stroke::new(width, color.unwrap_or(axis.gamma_multiply(0.75)));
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
                &mesh,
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
        let image = render(&mesh, Orbit::default().camera(), [64, 48]);
        let clear = image.pixels.iter().filter(|px| px.a() == 0).count();
        assert!(
            clear > 0 && clear < 64 * 48,
            "some pixels are box, some backdrop"
        );
        assert_eq!(image.pixels[0].a(), 0, "the corner is backdrop");
    }

    #[test]
    fn peaks_and_shrink_keep_their_shape() {
        assert_eq!(peaks(&[0.1, -0.9, 0.2, 0.3], 2), [0.9, 0.3]);
        assert_eq!(peaks(&[], 3), [0.0, 0.0, 0.0]);
        let image = shrink(4, 2, &[255; 32], 2);
        assert_eq!(image.size, [2, 1]);
    }
}
