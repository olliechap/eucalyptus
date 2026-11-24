//! The shared test scene of the visibility-buffer work (MAT-03, REND-06, GEOM-02): seven
//! instances that cover what a resolve must match a raster on. A static floor that crosses the
//! camera plane, a moving crate, a sphere without tangents, a two-sided sign seen from behind, a
//! skinned bar that bends between frames, a mirrored emissive cube and a fence. Feature
//! `test-scene` only; never in a shipping build.

use std::collections::BTreeMap;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_rhi::Device;

use crate::math::Mat4;
use crate::mesh::MeshData;
use crate::scene::{GpuScene, InstanceDesc, InstanceId, MaterialId, MaterialParams};
use crate::view::{View, ViewId};
use crate::RenderError;

/// The render size: not a multiple of 8, so the last tiles are partial.
pub const SHARED_SCENE_SIZE: (u32, u32) = (124, 92);

/// The scene's instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SceneRole {
    Floor,
    Crate,
    Sphere,
    Sign,
    Bender,
    Glow,
    Fence,
}

impl SceneRole {
    pub const ALL: [SceneRole; 7] = [
        SceneRole::Floor,
        SceneRole::Crate,
        SceneRole::Sphere,
        SceneRole::Sign,
        SceneRole::Bender,
        SceneRole::Glow,
        SceneRole::Fence,
    ];
}

/// The scene in one [`GpuScene`]: each role's instance and its default material.
pub struct SharedScene {
    roles: BTreeMap<SceneRole, (InstanceId, MaterialId)>,
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn degrees(d: f32) -> f32 {
    d.to_radians()
}

/// Position, rotation and scale of a role in frame `frame`.
fn pose_of(role: SceneRole, frame: u32) -> (WorldPos, Quat, Vec3) {
    let one = Vec3::ONE;
    let moved = frame > 0;
    match role {
        SceneRole::Floor => (WorldPos::ORIGIN, Quat::IDENTITY, one),
        SceneRole::Crate => {
            let (x, yaw) = if moved { (-1.15, 35.0) } else { (-1.2, 30.0) };
            (
                at(x, 0.5, 0.2),
                Quat::from_axis_angle(Vec3::Y, degrees(yaw)),
                one,
            )
        }
        SceneRole::Sphere => (at(1.3, 0.6, -0.4), Quat::IDENTITY, one),
        // Its front faces −z, so the camera sees its back.
        SceneRole::Sign => (
            at(0.3, 0.8, -1.5),
            Quat::from_axis_angle(Vec3::X, degrees(-90.0)),
            Vec3::new(1.2, 1.0, 0.8),
        ),
        SceneRole::Bender => (at(-0.3, 0.25, 1.0), Quat::IDENTITY, one),
        // Mirrored.
        SceneRole::Glow => (
            at(0.9, 0.25, 0.9),
            Quat::IDENTITY,
            Vec3::new(-1.0, 1.0, 1.0),
        ),
        // Faces the camera.
        SceneRole::Fence => (
            at(-1.9, 0.6, -0.8),
            Quat::from_axis_angle(Vec3::X, degrees(90.0)),
            one,
        ),
    }
}

fn mesh_of(role: SceneRole) -> MeshData {
    match role {
        SceneRole::Floor => {
            let mut floor = grid_plane(16.0, 32, 8.0);
            floor.uv1 = floor
                .uvs
                .iter()
                .map(|uv| [uv[0] * 0.5, uv[1] * 0.5])
                .collect();
            floor
        }
        SceneRole::Crate => MeshData::cube(0.5),
        SceneRole::Sphere => uv_sphere(0.6, 12, 24),
        SceneRole::Sign => grid_plane(1.0, 1, 1.0),
        SceneRole::Bender => bending_bar(1.2, 0.2, 8),
        SceneRole::Glow => MeshData::cube(0.25),
        SceneRole::Fence => grid_plane(1.0, 4, 1.0),
    }
}

fn material_of(role: SceneRole) -> MaterialParams {
    let colour = |r: f32, g: f32, b: f32, roughness: f32, metallic: f32| MaterialParams {
        base_color: [r, g, b, 1.0],
        roughness,
        metallic,
        ..MaterialParams::default()
    };
    match role {
        SceneRole::Floor => colour(0.55, 0.5, 0.45, 0.8, 0.0),
        SceneRole::Crate => colour(0.6, 0.35, 0.2, 0.6, 0.1),
        SceneRole::Sphere => colour(0.2, 0.4, 0.8, 0.3, 0.0),
        SceneRole::Sign => colour(0.8, 0.8, 0.2, 0.5, 0.0),
        SceneRole::Bender => colour(0.3, 0.7, 0.3, 0.4, 0.0),
        SceneRole::Glow => MaterialParams {
            emissive: [2.0, 1.0, 0.5],
            ..colour(0.1, 0.1, 0.1, 0.6, 0.0)
        },
        SceneRole::Fence => colour(0.5, 0.5, 0.5, 0.9, 0.0),
    }
}

/// Bender's joint palette: joint 1 bent about z around the bar's middle, by 35° in frame 0 and
/// 45° after.
fn bender_palette(frame: u32) -> [Mat4; 2] {
    let bend = if frame > 0 { 45.0 } else { 35.0 };
    [
        Mat4::IDENTITY,
        Mat4::from_scale_rotation_translation(
            Vec3::ONE,
            Quat::from_axis_angle(Vec3::Z, degrees(bend)),
            Vec3::ZERO,
        ),
    ]
}

impl SharedScene {
    /// Uploads the meshes and spawns every role with its default material, in frame-0 poses.
    pub fn build(device: &Device, scene: &mut GpuScene) -> Result<Self, RenderError> {
        let mut roles = BTreeMap::new();
        for role in SceneRole::ALL {
            let mesh = scene.meshes_mut().upload(device, &mesh_of(role))?;
            let geometry = scene.meshes_mut().single(mesh)?;
            let material = scene.add_material(material_of(role));
            let (position, rotation, scale) = pose_of(role, 0);
            let mut desc = InstanceDesc::new(geometry, position);
            desc.rotation = rotation;
            desc.scale = scale;
            desc.material = material;
            let id = scene.spawn(desc)?;
            roles.insert(role, (id, material));
        }
        let shared = Self { roles };
        shared.pose(scene, 0)?;
        Ok(shared)
    }

    pub fn instance(&self, role: SceneRole) -> InstanceId {
        self.roles[&role].0
    }

    /// The mesh a role's geometry was uploaded from, such as for building its meshlets.
    pub fn mesh(role: SceneRole) -> MeshData {
        mesh_of(role)
    }

    pub fn default_material(&self, role: SceneRole) -> MaterialId {
        self.roles[&role].1
    }

    /// View 0 for frame 0 or 1: the camera moves 0.1 m along +x between them.
    pub fn view(frame: u32) -> View {
        let dx = if frame > 0 { 0.1 } else { 0.0 };
        let (w, h) = SHARED_SCENE_SIZE;
        View::perspective(ViewId(0), at(dx, 1.7, 3.6), 1.0, w, h).looking_at(at(dx, 0.3, -0.3))
    }

    /// Puts every frame-`frame` pose (and Bender's palette) into `scene`.
    pub fn pose(&self, scene: &mut GpuScene, frame: u32) -> Result<(), RenderError> {
        for role in SceneRole::ALL {
            let (position, rotation, scale) = pose_of(role, frame);
            scene.set_transform(self.instance(role), position, rotation, scale)?;
        }
        scene.set_skin(self.instance(SceneRole::Bender), &bender_palette(frame))
    }
}

/// Appends a grid of `na` × `nb` quads spanning `a` and `b` from `origin`, facing `normal`, with
/// UVs `uv(s, t)` for `s` and `t` in 0..1. The tangent runs along `a`; V is taken to increase
/// along `b`, and the bitangent sign follows [`MeshData::cube`]'s convention (the map's +Y
/// points where V decreases).
#[allow(clippy::too_many_arguments)]
fn grid(
    mesh: &mut MeshData,
    origin: Vec3,
    a: Vec3,
    b: Vec3,
    na: u32,
    nb: u32,
    normal: Vec3,
    uv: impl Fn(f32, f32) -> [f32; 2],
) {
    let base = mesh.positions.len() as u32;
    let t = a.normalize_or_zero();
    let w = if normal.cross(t).dot(b.normalize_or_zero()) > 0.0 {
        -1.0
    } else {
        1.0
    };
    for j in 0..=nb {
        for i in 0..=na {
            let (s, r) = (i as f32 / na as f32, j as f32 / nb as f32);
            let p = origin + a * s + b * r;
            mesh.positions.push([p.x, p.y, p.z]);
            mesh.normals.push([normal.x, normal.y, normal.z]);
            mesh.uvs.push(uv(s, r));
            mesh.tangents.push([t.x, t.y, t.z, w]);
        }
    }
    let flip = a.cross(b).dot(normal) < 0.0;
    let row = na + 1;
    for j in 0..nb {
        for i in 0..na {
            let p00 = base + j * row + i;
            let (p10, p01, p11) = (p00 + 1, p00 + row, p00 + row + 1);
            if flip {
                mesh.indices.extend([p00, p01, p11, p00, p11, p10]);
            } else {
                mesh.indices.extend([p00, p10, p11, p00, p11, p01]);
            }
        }
    }
}

/// An XZ plane `size` metres square centred on the origin, normal +Y, `cells`² quads, UVs
/// `(x / size + 0.5, z / size + 0.5) * uv_scale`, tangents along +X with the bitangent sign of
/// [`MeshData::cube`]'s convention (the map's +Y points where V decreases).
pub fn grid_plane(size: f32, cells: u32, uv_scale: f32) -> MeshData {
    let mut mesh = MeshData::default();
    let half = size * 0.5;
    grid(
        &mut mesh,
        Vec3::new(-half, 0.0, -half),
        Vec3::new(size, 0.0, 0.0),
        Vec3::new(0.0, 0.0, size),
        cells.max(1),
        cells.max(1),
        Vec3::Y,
        |s, t| [s * uv_scale, t * uv_scale],
    );
    mesh
}

/// A UV sphere without tangents (`rings` × `segments`), with the degenerate pole triangles
/// dropped. Counter-clockwise seen from outside.
pub fn uv_sphere(radius: f32, rings: u32, segments: u32) -> MeshData {
    let (rings, segments) = (rings.max(2), segments.max(3));
    let mut mesh = MeshData::default();
    for i in 0..=rings {
        let theta = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let phi = std::f32::consts::TAU * j as f32 / segments as f32;
            let n = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            mesh.positions
                .push([n.x * radius, n.y * radius, n.z * radius]);
            mesh.normals.push([n.x, n.y, n.z]);
            mesh.uvs
                .push([j as f32 / segments as f32, i as f32 / rings as f32]);
        }
    }
    let row = segments + 1;
    let p = |k: u32| {
        let v = mesh.positions[k as usize];
        Vec3::new(v[0], v[1], v[2])
    };
    let mut indices = Vec::new();
    for i in 0..rings {
        for j in 0..segments {
            let a = i * row + j;
            let (b, c, d) = (a + row, a + row + 1, a + 1);
            for tri in [[a, b, c], [a, c, d]] {
                let (p0, p1, p2) = (p(tri[0]), p(tri[1]), p(tri[2]));
                let n = (p1 - p0).cross(p2 - p0);
                if n.length() < 1e-9 {
                    continue;
                }
                if n.dot(p0 + p1 + p2) < 0.0 {
                    indices.extend([tri[0], tri[2], tri[1]]);
                } else {
                    indices.extend(tri);
                }
            }
        }
    }
    mesh.indices = indices;
    mesh
}

/// A box `length` × `thickness` × `thickness` along X centred on the origin, `segments`
/// slices, with tangents and two joints: weight 1 to joint 0 for x < −0.1·length, to joint 1
/// for x > 0.1·length, linear between.
pub fn bending_bar(length: f32, thickness: f32, segments: u32) -> MeshData {
    let mut mesh = MeshData::default();
    let (hl, ht) = (length * 0.5, thickness * 0.5);
    let n = segments.max(1);
    let x_axis = Vec3::new(length, 0.0, 0.0);
    // The four long sides: (normal, the side's second axis).
    for (normal, across) in [
        (Vec3::Y, Vec3::Z),
        (Vec3::Y * -1.0, Vec3::Z * -1.0),
        (Vec3::Z, Vec3::Y * -1.0),
        (Vec3::Z * -1.0, Vec3::Y),
    ] {
        let origin = Vec3::new(-hl, 0.0, 0.0) + normal * ht - across * ht;
        grid(
            &mut mesh,
            origin,
            x_axis,
            across * thickness,
            n,
            1,
            normal,
            |s, t| [s, t],
        );
    }
    // The end caps.
    for (normal, x) in [(Vec3::X, hl), (Vec3::X * -1.0, -hl)] {
        let origin = Vec3::new(x, -ht, -ht);
        grid(
            &mut mesh,
            origin,
            Vec3::new(0.0, 0.0, thickness),
            Vec3::new(0.0, thickness, 0.0),
            1,
            1,
            normal,
            |s, t| [s, t],
        );
    }
    let blend = 0.1 * length;
    for p in &mesh.positions {
        let t = ((p[0] + blend) / (2.0 * blend)).clamp(0.0, 1.0);
        mesh.joints.push([0, 1, 0, 0]);
        mesh.weights.push([1.0 - t, t, 0.0, 0.0]);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v3(a: [f32; 3]) -> Vec3 {
        Vec3::new(a[0], a[1], a[2])
    }

    /// Every triangle's winding agrees with its vertex normals, so the counter-clockwise
    /// front faces point out.
    fn winding_follows_normals(mesh: &MeshData) {
        mesh.validate().unwrap();
        for tri in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| v3(mesh.positions[i as usize]));
            let face = (b - a).cross(c - a);
            let normal = v3(mesh.normals[tri[0] as usize]);
            assert!(face.dot(normal) > 0.0, "triangle {tri:?}");
        }
    }

    #[test]
    fn shared_meshes_face_out_and_carry_tangents_where_said() {
        for role in SceneRole::ALL {
            winding_follows_normals(&mesh_of(role));
        }
        let floor = mesh_of(SceneRole::Floor);
        assert_eq!(floor.indices.len() / 3, 2048);
        // V increases along +z; the bitangent (cross(n, t) * w) points where V decreases.
        let t = floor.tangents[0];
        let bitangent = Vec3::Y.cross(Vec3::new(t[0], t[1], t[2])) * t[3];
        assert!(bitangent.z < 0.0);
        assert!(uv_sphere(0.6, 12, 24).tangents.is_empty());
        let bar = bending_bar(1.2, 0.2, 8);
        assert!(bar.is_skinned() && bar.tangents.len() == bar.positions.len());
        for (p, w) in bar.positions.iter().zip(&bar.weights) {
            if p[0] < -0.12 {
                assert_eq!(w[0], 1.0);
            } else if p[0] > 0.12 {
                assert_eq!(w[1], 1.0);
            }
        }
    }

    #[test]
    fn shared_scene_is_deterministic() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let build = || {
            let mut scene = GpuScene::new(&device, 64).unwrap();
            let shared = SharedScene::build(&device, &mut scene).unwrap();
            shared.pose(&mut scene, 1).unwrap();
            let roles: Vec<_> = SceneRole::ALL
                .iter()
                .map(|role| {
                    let id = shared.instance(*role);
                    let slot = scene.slot(id).unwrap();
                    let (_, geometry, flags) = scene.draw_items().nth(slot as usize).unwrap();
                    (
                        slot,
                        scene.transform(id).map(|m| m.to_cols_array()),
                        scene.meshes().lod_range(geometry, 0),
                        flags,
                        scene.material(shared.default_material(*role)),
                    )
                })
                .collect();
            (scene.len(), roles)
        };
        let (a, b) = (build(), build());
        assert_eq!(a.0, 7);
        assert_eq!(a, b);
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}
