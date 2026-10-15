//! A 2D camera, a sprite batch, and a perspective mesh view.
//!
//! `draw_mesh` paints positions and indices from `load_mesh` into an RGBA image.
//! `MeshCamera::orbit` turns that view around the box. One point light shades
//! the faces; moving it changes which face is bright. GPU deferred shading,
//! a visibility buffer, and device barriers are still to do.

#![forbid(unsafe_code)]

use mer_materials::SPRITE_WGSL;
use mer_math::{Vec2, Vec3};
use mer_rhi::{SpriteDraw, SpriteVertex};

#[derive(Clone, Copy, Debug)]
pub struct Camera2d {
    pub center: Vec2,
    pub height: f32,
    pub viewport: (u32, u32),
}

impl Camera2d {
    pub fn world_to_ndc(self, point: Vec2) -> Vec2 {
        let aspect = self.viewport.0.max(1) as f32 / self.viewport.1.max(1) as f32;
        let half_h = self.height.max(f32::EPSILON) * 0.5;
        let half_w = half_h * aspect;
        Vec2::new(
            (point.x - self.center.x) / half_w,
            (point.y - self.center.y) / half_h,
        )
    }
}

#[derive(Clone, Debug)]
pub struct Sprite {
    pub pos: Vec2,
    pub size: Vec2,
    pub uv: [f32; 4],
    pub color: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct SpriteBatch {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub sprites: Vec<Sprite>,
}

impl SpriteBatch {
    pub fn to_draw(&self, camera: Camera2d) -> SpriteDraw {
        let mut vertices = Vec::with_capacity(self.sprites.len() * 6);
        for sprite in &self.sprites {
            let half = sprite.size * 0.5;
            let corners = [
                Vec2::new(sprite.pos.x - half.x, sprite.pos.y - half.y),
                Vec2::new(sprite.pos.x + half.x, sprite.pos.y - half.y),
                Vec2::new(sprite.pos.x + half.x, sprite.pos.y + half.y),
                Vec2::new(sprite.pos.x - half.x, sprite.pos.y + half.y),
            ];
            let uvs = [
                [sprite.uv[0], sprite.uv[3]],
                [sprite.uv[2], sprite.uv[3]],
                [sprite.uv[2], sprite.uv[1]],
                [sprite.uv[0], sprite.uv[1]],
            ];
            let ndc: Vec<Vec2> = corners
                .into_iter()
                .map(|corner| camera.world_to_ndc(corner))
                .collect();
            let tri = [0, 1, 2, 0, 2, 3];
            for index in tri {
                vertices.push(SpriteVertex {
                    pos: [ndc[index].x, ndc[index].y],
                    uv: uvs[index],
                    color: sprite.color,
                });
            }
        }
        SpriteDraw {
            width: self.width,
            height: self.height,
            rgba: self.rgba.clone(),
            vertices,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphPass {
    Sprite,
    Text,
    Post,
    Geometry,
    Lighting,
}

#[derive(Clone, Debug)]
pub struct RenderGraph {
    passes: Vec<GraphPass>,
}

impl RenderGraph {
    pub fn standard_2d() -> Self {
        Self {
            passes: vec![GraphPass::Sprite, GraphPass::Text, GraphPass::Post],
        }
    }

    pub fn deferred() -> Self {
        Self {
            passes: vec![GraphPass::Geometry, GraphPass::Lighting, GraphPass::Post],
        }
    }

    pub fn passes(&self) -> &[GraphPass] {
        &self.passes
    }

    pub fn sprite_shader(&self) -> &'static str {
        SPRITE_WGSL
    }

    pub fn run_post(&self, pixels: &mut [u8], width: u32, height: u32) {
        if self.passes.contains(&GraphPass::Post) {
            mer_post::glow(pixels, width, height, 1);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Transient {
    pub name: &'static str,
    pub bytes: u64,
    pub first_pass: u32,
    pub last_pass: u32,
}

/// Assigns a slot to each transient. Ranges that do not overlap share a slot.
pub fn alias_slots(resources: &[Transient]) -> Vec<u32> {
    let mut slots: Vec<(u32, u32, u32)> = Vec::new();
    let mut assigned = Vec::with_capacity(resources.len());
    for resource in resources {
        let slot = slots.iter().position(|(_, first, last)| {
            resource.last_pass < *first || resource.first_pass > *last
        });
        let index = match slot {
            Some(index) => {
                let entry = &mut slots[index];
                entry.1 = entry.1.min(resource.first_pass);
                entry.2 = entry.2.max(resource.last_pass);
                index as u32
            }
            None => {
                let index = slots.len() as u32;
                slots.push((index, resource.first_pass, resource.last_pass));
                index
            }
        };
        assigned.push(index);
    }
    assigned
}

/// Clear colour of [`draw_mesh`]. Slightly lifted from the studio canvas.
pub const MESH_CLEAR: [u8; 4] = [18, 19, 22, 255];

/// Looks at the engine unit box, which sits in 0..1 on each axis.
#[derive(Clone, Copy, Debug)]
pub struct MeshCamera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y: f32,
}

impl MeshCamera {
    pub fn on_unit_box() -> Self {
        Self {
            eye: Vec3::new(2.2, 1.7, 2.5),
            target: Vec3::new(0.5, 0.5, 0.5),
            up: Vec3::Y,
            fov_y: 0.9,
        }
    }

    /// Turn around the unit box. `yaw` and `pitch` are radians added to the
    /// home offset, so `(0, 0)` matches [`Self::on_unit_box`]. The home eye
    /// sits in front of the +Z face. A yaw of π/2 puts it in front of +X.
    /// Pitch stays inside ±1.2 so the camera does not roll over the box.
    pub fn orbit(yaw: f32, pitch: f32) -> Self {
        let home = Self::on_unit_box();
        let offset = home.eye - home.target;
        let radius = offset.length();
        let horizontal = (offset.x * offset.x + offset.z * offset.z).sqrt();
        let yaw = offset.x.atan2(offset.z) + yaw;
        let pitch = (offset.y.atan2(horizontal) + pitch).clamp(-1.2, 1.2);
        let hyp = radius * pitch.cos();
        Self {
            eye: home.target + Vec3::new(hyp * yaw.sin(), radius * pitch.sin(), hyp * yaw.cos()),
            target: home.target,
            up: home.up,
            fov_y: home.fov_y,
        }
    }

    /// The same view from `distance` away from the target.
    pub fn with_distance(self, distance: f32) -> Self {
        let back = (self.eye - self.target).normalize_or_zero();
        Self {
            eye: self.target + back * distance.max(0.1),
            ..self
        }
    }

    /// Where `point` lands in a `width` by `height` frame from [`draw_mesh`], in pixels from
    /// the top left. `None` when the point is behind the camera.
    pub fn project(&self, point: Vec3, width: u32, height: u32) -> Option<[f32; 2]> {
        let (right, up, forward) = self.basis();
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        let scale = (self.fov_y * 0.5).tan().max(0.05);
        project(
            point, self.eye, right, up, forward, scale, aspect, width, height,
        )
        .map(|(x, y, _)| [x, y])
    }

    fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let forward = (self.target - self.eye).normalize_or_zero();
        let right = self.up.cross(forward).normalize_or_zero();
        (right, forward.cross(right), forward)
    }
}

/// Scales and centres `positions` into the 0..1 box that [`MeshCamera::on_unit_box`] looks at,
/// so any mesh fills a preview the same way.
pub fn fit_unit_box(positions: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let Some(first) = positions.first() else {
        return Vec::new();
    };
    let (mut min, mut max) = (*first, *first);
    for point in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(point[axis]);
            max[axis] = max[axis].max(point[axis]);
        }
    }
    let largest = (0..3)
        .map(|axis| max[axis] - min[axis])
        .fold(f32::EPSILON, f32::max);
    positions
        .iter()
        .map(|point| {
            let mut fitted = [0.0; 3];
            for axis in 0..3 {
                let center = (min[axis] + max[axis]) * 0.5;
                fitted[axis] = (point[axis] - center) / largest + 0.5;
            }
            fitted
        })
        .collect()
}

/// A point light. The face that points at it is the bright one.
#[derive(Clone, Copy, Debug)]
pub struct MeshLight {
    pub position: Vec3,
}

impl MeshLight {
    /// In front of the unit box, above its centre, so the +Z face is bright.
    pub fn in_front_of_unit_box() -> Self {
        Self {
            position: Vec3::new(0.5, 1.6, 2.2),
        }
    }
}

/// Lambert shade at `point` for a face with `normal`. Unlit faces stay at 0.18
/// so the box is still visible. Lit faces rise toward 1.
pub fn mesh_shade(normal: Vec3, point: Vec3, light: MeshLight) -> f32 {
    let toward = (light.position - point).normalize_or_zero();
    0.18 + 0.82 * normal.dot(toward).max(0.0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Warm mark painted where the editor light sits in the view.
const LIGHT_MARK: [u8; 4] = [236, 186, 96, 255];

/// Perspective draw of a triangle mesh. Indices address `positions`. An empty
/// index list treats `positions` as a triangle list. Depth keeps the near face.
/// `light` is one point light; the face pointing at it is brightest.
pub fn draw_mesh(
    positions: &[[f32; 3]],
    indices: &[u32],
    camera: MeshCamera,
    light: MeshLight,
    width: u32,
    height: u32,
) -> MeshFrame {
    let width = width.max(1);
    let height = height.max(1);
    let mut rgba = MESH_CLEAR.repeat((width * height) as usize);
    let mut depth = vec![f32::MAX; (width * height) as usize];
    let (right, up, forward) = camera.basis();
    let aspect = width as f32 / height as f32;
    let scale = (camera.fov_y * 0.5).tan().max(0.05);
    let index_count = if indices.is_empty() {
        positions.len() / 3 * 3
    } else {
        indices.len() / 3 * 3
    };
    for tri in 0..(index_count / 3) {
        let ids = if indices.is_empty() {
            [tri * 3, tri * 3 + 1, tri * 3 + 2]
        } else {
            [
                indices[tri * 3] as usize,
                indices[tri * 3 + 1] as usize,
                indices[tri * 3 + 2] as usize,
            ]
        };
        let Some(corners) = ids
            .into_iter()
            .map(|id| positions.get(id).copied())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let world = [
            Vec3::new(corners[0][0], corners[0][1], corners[0][2]),
            Vec3::new(corners[1][0], corners[1][1], corners[1][2]),
            Vec3::new(corners[2][0], corners[2][1], corners[2][2]),
        ];
        let projected = world.map(|point| {
            project(
                point, camera.eye, right, up, forward, scale, aspect, width, height,
            )
        });
        let (Some(a), Some(b), Some(c)) = (projected[0], projected[1], projected[2]) else {
            continue;
        };
        let normal = (world[1] - world[0])
            .cross(world[2] - world[0])
            .normalize_or_zero();
        let centroid = (world[0] + world[1] + world[2]) * (1.0 / 3.0);
        let shade = mesh_shade(normal, centroid, light);
        let color = [
            (214.0 * shade) as u8,
            (218.0 * shade) as u8,
            (224.0 * shade) as u8,
            255,
        ];
        fill_triangle(&mut rgba, &mut depth, width, height, a, b, c, color);
    }
    if let Some((x, y, _)) = project(
        light.position,
        camera.eye,
        right,
        up,
        forward,
        scale,
        aspect,
        width,
        height,
    ) {
        paint_light(&mut rgba, width, height, x, y);
    }
    MeshFrame {
        width,
        height,
        rgba,
    }
}

#[allow(clippy::too_many_arguments)]
fn project(
    point: Vec3,
    eye: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    scale: f32,
    aspect: f32,
    width: u32,
    height: u32,
) -> Option<(f32, f32, f32)> {
    let rel = point - eye;
    let x = rel.dot(right);
    let y = rel.dot(up);
    let z = rel.dot(forward);
    if z < 0.05 {
        return None;
    }
    let ndc_x = (x / z) / (scale * aspect);
    let ndc_y = (y / z) / scale;
    Some((
        (ndc_x * 0.5 + 0.5) * width as f32,
        (0.5 - ndc_y * 0.5) * height as f32,
        z,
    ))
}

#[allow(clippy::too_many_arguments)]
fn fill_triangle(
    rgba: &mut [u8],
    depth: &mut [f32],
    width: u32,
    height: u32,
    a: (f32, f32, f32),
    b: (f32, f32, f32),
    c: (f32, f32, f32),
    color: [u8; 4],
) {
    let area = edge(a.0, a.1, b.0, b.1, c.0, c.1);
    if area.abs() < 1e-4 {
        return;
    }
    let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
    let max_x = a.0.max(b.0).max(c.0).ceil().min(width as f32 - 1.0) as i32;
    let min_y = a.1.min(b.1).min(c.1).floor().max(0.0) as i32;
    let max_y = a.1.max(b.1).max(c.1).ceil().min(height as f32 - 1.0) as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let w0 = edge(b.0, b.1, c.0, c.1, px, py);
            let w1 = edge(c.0, c.1, a.0, a.1, px, py);
            let w2 = edge(a.0, a.1, b.0, b.1, px, py);
            let inside = if area > 0.0 {
                w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0
            } else {
                w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0
            };
            if !inside {
                continue;
            }
            let z = (w0 * a.2 + w1 * b.2 + w2 * c.2) / area;
            let index = (y as u32 * width + x as u32) as usize;
            if z < depth[index] {
                depth[index] = z;
                let at = index * 4;
                rgba[at..at + 4].copy_from_slice(&color);
            }
        }
    }
}

fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

fn paint_light(rgba: &mut [u8], width: u32, height: u32, x: f32, y: f32) {
    let cx = x.round() as i32;
    let cy = y.round() as i32;
    for dy in -3..=3 {
        for dx in -3..=3 {
            if dx * dx + dy * dy > 10 {
                continue;
            }
            let px = cx + dx;
            let py = cy + dy;
            if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                continue;
            }
            let at = ((py as u32 * width + px as u32) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&LIGHT_MARK);
        }
    }
}

pub fn layout_text(text: &str, origin: Vec2, scale: f32) -> Vec<Sprite> {
    text.chars()
        .enumerate()
        .map(|(index, _)| Sprite {
            pos: Vec2::new(origin.x + index as f32 * scale, origin.y),
            size: Vec2::new(scale, scale),
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0, 1.0, 1.0, 1.0],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_maps_the_center_and_a_full_frame_sprite_covers_ndc() {
        let camera = Camera2d {
            center: Vec2::ZERO,
            height: 2.0,
            viewport: (2, 2),
        };
        let origin = camera.world_to_ndc(Vec2::ZERO);
        assert!(origin.x.abs() < 1e-5 && origin.y.abs() < 1e-5);
        let batch = SpriteBatch {
            width: 1,
            height: 1,
            rgba: vec![255, 255, 255, 255],
            sprites: vec![Sprite {
                pos: Vec2::ZERO,
                size: Vec2::new(2.0, 2.0),
                uv: [0.0, 0.0, 1.0, 1.0],
                color: [1.0, 1.0, 1.0, 1.0],
            }],
        };
        let draw = batch.to_draw(camera);
        assert_eq!(draw.vertices.len(), 6);
        assert!(draw
            .vertices
            .iter()
            .all(|vertex| vertex.pos[0].abs() <= 1.0 + 1e-4));
        match mer_rhi::render_sprites_offscreen(&draw, 4, 4) {
            Ok(pixels) => assert_eq!(&pixels[0..4], &[255, 255, 255, 255]),
            Err(mer_rhi::RhiError::NoAdapter) => {}
            Err(err) => panic!("sprite pass: {err}"),
        }
    }

    #[test]
    fn graph_orders_text_and_aliases_transients() {
        let graph = RenderGraph::standard_2d();
        assert_eq!(
            graph.passes(),
            &[GraphPass::Sprite, GraphPass::Text, GraphPass::Post]
        );
        assert!(graph.sprite_shader().contains("fn vs"));
        let quads = layout_text("ab", Vec2::ZERO, 8.0);
        assert_eq!(quads.len(), 2);
        assert!((quads[1].pos.x - 8.0).abs() < 1e-4);
        let mut pixels = vec![0, 0, 0, 255, 255, 0, 0, 255];
        graph.run_post(&mut pixels, 2, 1);
        assert!(pixels[0] > 0);
        let slots = alias_slots(&[
            Transient {
                name: "a",
                bytes: 4,
                first_pass: 0,
                last_pass: 1,
            },
            Transient {
                name: "b",
                bytes: 4,
                first_pass: 2,
                last_pass: 3,
            },
            Transient {
                name: "c",
                bytes: 4,
                first_pass: 1,
                last_pass: 2,
            },
        ]);
        assert_eq!(slots[0], slots[1]);
        assert_ne!(slots[0], slots[2]);
        assert!(RenderGraph::deferred()
            .passes()
            .contains(&GraphPass::Lighting));
    }

    #[test]
    fn perspective_draw_paints_the_loaded_box() {
        let vfs = mer_io::Vfs::new();
        vfs.mount(
            Box::new(mer_io::DirMount::new(
                mer_asset_pipeline::engine_content_dir(),
            )),
            1,
        );
        let (_, mesh) = mer_asset_pipeline::SourceLoader::new()
            .load_mesh(&vfs, "meshes/box.gltf")
            .unwrap();
        assert_eq!(mesh.positions.len(), 8);
        assert_eq!(mesh.indices.len(), 36);
        let frame = draw_mesh(
            &mesh.positions,
            &mesh.indices,
            MeshCamera::on_unit_box(),
            MeshLight::in_front_of_unit_box(),
            96,
            72,
        );
        assert_eq!(frame.rgba.len(), 96 * 72 * 4);
        assert_eq!(&frame.rgba[..4], MESH_CLEAR);
        let mut lit = 0u32;
        let mut colors = std::collections::BTreeSet::new();
        for pixel in frame.rgba.as_chunks::<4>().0 {
            if *pixel != MESH_CLEAR {
                lit += 1;
                colors.insert([pixel[0], pixel[1], pixel[2]]);
            }
        }
        assert!(colors.len() >= 2, "faces: {colors:?}");
        assert!(lit > 80, "lit {lit}");
        assert!(lit < 96 * 72 / 2, "lit {lit}");
        let center = &frame.rgba[(36 * 96 + 48) * 4..(36 * 96 + 48) * 4 + 4];
        assert_ne!(center, MESH_CLEAR);
    }

    #[test]
    fn orbit_to_the_side_shows_a_different_face() {
        let home = MeshCamera::orbit(0.0, 0.0);
        let fixed = MeshCamera::on_unit_box();
        assert!((home.eye - fixed.eye).length() < 1e-4);
        let home_offset = home.eye - home.target;
        assert!(home_offset.z.abs() > home_offset.x.abs());

        let side = MeshCamera::orbit(std::f32::consts::FRAC_PI_2, 0.0);
        let side_offset = side.eye - side.target;
        assert!(side_offset.x > side_offset.z.abs());

        let vfs = mer_io::Vfs::new();
        vfs.mount(
            Box::new(mer_io::DirMount::new(
                mer_asset_pipeline::engine_content_dir(),
            )),
            1,
        );
        let (_, mesh) = mer_asset_pipeline::SourceLoader::new()
            .load_mesh(&vfs, "meshes/box.gltf")
            .unwrap();
        let light = MeshLight::in_front_of_unit_box();
        let front = draw_mesh(&mesh.positions, &mesh.indices, home, light, 96, 72);
        let turned = draw_mesh(&mesh.positions, &mesh.indices, side, light, 96, 72);
        assert_ne!(front.rgba, turned.rgba);
    }

    #[test]
    fn fitting_distance_and_projection_agree_with_the_drawing() {
        let fitted = fit_unit_box(&[[-2.0, 0.0, 0.0], [2.0, 1.0, 0.5]]);
        assert_eq!(fitted, [[0.0, 0.375, 0.4375], [1.0, 0.625, 0.5625]]);
        assert!(fit_unit_box(&[]).is_empty());

        let camera = MeshCamera::on_unit_box();
        let far = camera.with_distance(10.0);
        assert!(((far.eye - far.target).length() - 10.0).abs() < 1e-3);
        assert!(
            ((far.eye - far.target).normalize_or_zero()
                - (camera.eye - camera.target).normalize_or_zero())
            .length()
                < 1e-4
        );

        let center = camera.project(camera.target, 96, 72).unwrap();
        assert!((center[0] - 48.0).abs() < 0.5 && (center[1] - 36.0).abs() < 0.5);
        assert!(camera
            .project(camera.eye * 2.0 - camera.target, 96, 72)
            .is_none());
    }

    #[test]
    fn moving_the_light_changes_which_face_is_bright() {
        let z_light = MeshLight::in_front_of_unit_box();
        let z_face = Vec3::new(0.5, 0.5, 1.0);
        let x_face = Vec3::new(1.0, 0.5, 0.5);
        assert!(mesh_shade(Vec3::Z, z_face, z_light) > mesh_shade(Vec3::X, x_face, z_light));

        let around = Vec3::new(0.5, 0.5, 0.5);
        let offset = z_light.position - around;
        let yaw = offset.x.atan2(offset.z) + std::f32::consts::FRAC_PI_2;
        let horizontal = (offset.x * offset.x + offset.z * offset.z).sqrt();
        let x_light = MeshLight {
            position: around + Vec3::new(horizontal * yaw.sin(), offset.y, horizontal * yaw.cos()),
        };
        assert!(mesh_shade(Vec3::X, x_face, x_light) > mesh_shade(Vec3::Z, z_face, x_light));

        let vfs = mer_io::Vfs::new();
        vfs.mount(
            Box::new(mer_io::DirMount::new(
                mer_asset_pipeline::engine_content_dir(),
            )),
            1,
        );
        let (_, mesh) = mer_asset_pipeline::SourceLoader::new()
            .load_mesh(&vfs, "meshes/box.gltf")
            .unwrap();
        let camera = MeshCamera::on_unit_box();
        let from_z = draw_mesh(&mesh.positions, &mesh.indices, camera, z_light, 128, 96);
        let from_x = draw_mesh(&mesh.positions, &mesh.indices, camera, x_light, 128, 96);
        assert_ne!(from_z.rgba, from_x.rgba);
        let z_at_front = sample_luma(&from_z, camera, z_face);
        let x_at_front = sample_luma(&from_z, camera, x_face);
        let z_at_side = sample_luma(&from_x, camera, z_face);
        let x_at_side = sample_luma(&from_x, camera, x_face);
        assert!(
            z_at_front > x_at_front + 20,
            "front {z_at_front} side {x_at_front}"
        );
        assert!(
            x_at_side > z_at_side + 20,
            "front {z_at_side} side {x_at_side}"
        );
    }

    fn sample_luma(frame: &MeshFrame, camera: MeshCamera, point: Vec3) -> i32 {
        let forward = (camera.target - camera.eye).normalize_or_zero();
        let right = camera.up.cross(forward).normalize_or_zero();
        let up = forward.cross(right);
        let aspect = frame.width as f32 / frame.height as f32;
        let scale = (camera.fov_y * 0.5).tan().max(0.05);
        let (x, y, _) = project(
            point,
            camera.eye,
            right,
            up,
            forward,
            scale,
            aspect,
            frame.width,
            frame.height,
        )
        .unwrap();
        let px = (x as i32).clamp(0, frame.width as i32 - 1) as u32;
        let py = (y as i32).clamp(0, frame.height as i32 - 1) as u32;
        let at = ((py * frame.width + px) * 4) as usize;
        let pixel = &frame.rgba[at..at + 4];
        assert_ne!(pixel, LIGHT_MARK, "face sample landed on the light mark");
        pixel[0] as i32 + pixel[1] as i32 + pixel[2] as i32
    }
}
