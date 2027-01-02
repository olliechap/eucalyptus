//! Intermediate representations: plain data that importers produce and processors cook.
//!
//! Conventions match the engine (math spec): right-handed, Y up, metres, radians. Matrices are
//! column-major `[[f32; 4]; 4]` (`m[column][row]`), quaternions are `[x, y, z, w]`. glTF uses
//! the same axes; FBX is converted at import.
//!
//! Other crates convert from these types: the renderer takes [`MeshIr`] streams and
//! [`TextureIr`] pixels, and animation takes [`SkeletonIr`] and [`AnimationIr`].

use euc_asset_format::FormatError;
pub use euc_asset_format::TextureUsage;

use crate::codec::{Reader, Wire, Writer};
use crate::AssetError;

/// Translation, rotation and scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: [f32; 3],
    /// Unit quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };

    /// Column-major matrix `T * R * S`.
    pub fn to_matrix(&self) -> [[f32; 4]; 4] {
        let [x, y, z, w] = self.rotation;
        let [sx, sy, sz] = self.scale;
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, xy, xz) = (x * x2, x * y2, x * z2);
        let (yy, yz, zz) = (y * y2, y * z2, z * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        [
            [(1.0 - (yy + zz)) * sx, (xy + wz) * sx, (xz - wy) * sx, 0.0],
            [(xy - wz) * sy, (1.0 - (xx + zz)) * sy, (yz + wx) * sy, 0.0],
            [(xz + wy) * sz, (yz - wx) * sz, (1.0 - (xx + yy)) * sz, 0.0],
            [
                self.translation[0],
                self.translation[1],
                self.translation[2],
                1.0,
            ],
        ]
    }

    /// Splits an affine column-major matrix into translation, rotation and scale. A negative
    /// determinant flips the X scale.
    pub fn from_matrix(m: [[f32; 4]; 4]) -> Self {
        let col = |i: usize| [m[i][0], m[i][1], m[i][2]];
        let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let (c0, c1, c2) = (col(0), col(1), col(2));
        let det = c0[0] * (c1[1] * c2[2] - c2[1] * c1[2]) - c1[0] * (c0[1] * c2[2] - c2[1] * c0[2])
            + c2[0] * (c0[1] * c1[2] - c1[1] * c0[2]);
        let mut scale = [len(c0), len(c1), len(c2)];
        if det < 0.0 {
            scale[0] = -scale[0];
        }
        let safe = |v: [f32; 3], s: f32| {
            if s.abs() > 1e-12 {
                [v[0] / s, v[1] / s, v[2] / s]
            } else {
                v
            }
        };
        let (r0, r1, r2) = (safe(c0, scale[0]), safe(c1, scale[1]), safe(c2, scale[2]));
        Self {
            translation: [m[3][0], m[3][1], m[3][2]],
            rotation: quat_from_rotation([r0, r1, r2]),
            scale,
        }
    }
}

/// A unit quaternion from rotation-matrix columns.
pub fn quat_from_rotation(c: [[f32; 3]; 3]) -> [f32; 4] {
    let (m00, m11, m22) = (c[0][0], c[1][1], c[2][2]);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (c[1][2] - c[2][1]) / s,
            (c[2][0] - c[0][2]) / s,
            (c[0][1] - c[1][0]) / s,
            0.25 * s,
        ]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [
            0.25 * s,
            (c[1][0] + c[0][1]) / s,
            (c[2][0] + c[0][2]) / s,
            (c[1][2] - c[2][1]) / s,
        ]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [
            (c[1][0] + c[0][1]) / s,
            0.25 * s,
            (c[2][1] + c[1][2]) / s,
            (c[2][0] - c[0][2]) / s,
        ]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [
            (c[2][0] + c[0][2]) / s,
            (c[2][1] + c[1][2]) / s,
            0.25 * s,
            (c[0][1] - c[1][0]) / s,
        ]
    };
    normalize4(q)
}

pub fn normalize4(q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 1e-20 && len.is_finite() {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// A range of a mesh's index buffer drawn with one material: one per source primitive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Submesh {
    pub first_index: u32,
    pub index_count: u32,
    /// Index into [`SceneIr::materials`].
    pub material: Option<u32>,
}

/// A triangle mesh. Every stream that is not empty has one entry per vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshIr {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    /// Always present after import; generated (area-weighted) when the source had none.
    pub normals: Vec<[f32; 3]>,
    /// `xyz` tangent and `w` bitangent sign. Present when the mesh has `uv0`; generated when
    /// the source had none.
    pub tangents: Vec<[f32; 4]>,
    pub uv0: Vec<[f32; 2]>,
    pub uv1: Vec<[f32; 2]>,
    /// Linear RGBA.
    pub colors: Vec<[f32; 4]>,
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// Triangle list.
    pub indices: Vec<u32>,
    pub submeshes: Vec<Submesh>,
    /// Blend shapes, in the source's order (APIPE-05).
    pub morph_targets: Vec<MorphTargetIr>,
    /// The side in texels that `uv1` was laid out for as lightmap UVs (LGT-71); 0 for a source's
    /// own second set, or none. [`SceneIr`]'s wire form does not hold it, since the UVs are laid out
    /// after it is read.
    pub lightmap_resolution: u32,
}

/// The largest [`MeshIr::lightmap_resolution`], in texels.
pub const MAX_LIGHTMAP_RESOLUTION: u32 = 8192;

/// `stream`'s entries copied through `remap`; empty stays empty.
fn split<T: Copy>(stream: &[T], remap: &[u32]) -> Vec<T> {
    if stream.is_empty() {
        return Vec::new();
    }
    remap.iter().map(|v| stream[*v as usize]).collect()
}

/// A blend shape: per-vertex offsets from the base mesh at full weight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphTargetIr {
    pub name: String,
    /// Position offset of each vertex, in the mesh's units.
    pub deltas: Vec<[f32; 3]>,
    /// Normal offset of each vertex; empty when the source has none.
    pub normal_deltas: Vec<[f32; 3]>,
}

impl MeshIr {
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn is_skinned(&self) -> bool {
        !self.joints.is_empty()
    }

    /// The mesh with each vertex copied from `remap`'s, every stream (normals, tangents, both UV
    /// sets, colours, skin, morph offsets) with it, these triangles, and `uv1` as its second UV set,
    /// laid out as lightmap UVs `resolution` texels a side. Refused when they were not laid out for
    /// this mesh: each triangle must name the same corners as before, so the split changes no
    /// surface.
    pub fn split_for_uv1(
        &self,
        remap: &[u32],
        indices: &[u32],
        uv1: &[[f32; 2]],
        resolution: u32,
    ) -> Result<MeshIr, AssetError> {
        let n = self.positions.len();
        if indices.len() != self.indices.len()
            || uv1.len() != remap.len()
            || remap.iter().any(|v| *v as usize >= n)
            || indices.iter().any(|i| *i as usize >= remap.len())
            || self.validate().is_err()
        {
            return Err(AssetError::Mesh(
                "the lightmap UVs were not laid out for this mesh".into(),
            ));
        }
        let same = indices
            .iter()
            .zip(&self.indices)
            .all(|(new, old)| remap[*new as usize] == *old);
        if !same {
            return Err(AssetError::Mesh(
                "the lightmap UVs' triangles are not the mesh's".into(),
            ));
        }
        Ok(MeshIr {
            name: self.name.clone(),
            positions: split(&self.positions, remap),
            normals: split(&self.normals, remap),
            tangents: split(&self.tangents, remap),
            uv0: split(&self.uv0, remap),
            uv1: uv1.to_vec(),
            colors: split(&self.colors, remap),
            joints: split(&self.joints, remap),
            weights: split(&self.weights, remap),
            indices: indices.to_vec(),
            submeshes: self.submeshes.clone(),
            morph_targets: self
                .morph_targets
                .iter()
                .map(|t| MorphTargetIr {
                    name: t.name.clone(),
                    deltas: split(&t.deltas, remap),
                    normal_deltas: split(&t.normal_deltas, remap),
                })
                .collect(),
            lightmap_resolution: resolution,
        })
    }

    /// Checks that streams have one entry per vertex and indices are in range.
    pub fn validate(&self) -> Result<(), AssetError> {
        let n = self.positions.len();
        let streams = [
            ("normals", self.normals.len()),
            ("tangents", self.tangents.len()),
            ("uv0", self.uv0.len()),
            ("uv1", self.uv1.len()),
            ("colors", self.colors.len()),
            ("joints", self.joints.len()),
            ("weights", self.weights.len()),
        ];
        for (name, len) in streams {
            if len != 0 && len != n {
                return Err(AssetError::Mesh(format!(
                    "{}: {name} has {len} entries for {n} vertices",
                    self.name
                )));
            }
        }
        for target in &self.morph_targets {
            let normals = target.normal_deltas.len();
            if target.deltas.len() != n || (normals != 0 && normals != n) {
                return Err(AssetError::Mesh(format!(
                    "{}: morph target {} does not have one offset per vertex",
                    self.name, target.name
                )));
            }
            if target
                .deltas
                .iter()
                .chain(&target.normal_deltas)
                .flatten()
                .any(|v| !v.is_finite())
            {
                return Err(AssetError::Mesh(format!(
                    "{}: morph target {} has an offset that is not finite",
                    self.name, target.name
                )));
            }
        }
        if self.lightmap_resolution > MAX_LIGHTMAP_RESOLUTION
            || (self.lightmap_resolution != 0 && self.uv1.is_empty())
        {
            return Err(AssetError::Mesh(format!(
                "{}: a lightmap layout of {} texels needs a second UV set and at most \
                 {MAX_LIGHTMAP_RESOLUTION} texels",
                self.name, self.lightmap_resolution
            )));
        }
        if self.joints.len() != self.weights.len() {
            return Err(AssetError::Mesh(format!(
                "{}: joints and weights differ",
                self.name
            )));
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(AssetError::Mesh(format!(
                "{}: index count is not a multiple of 3",
                self.name
            )));
        }
        if self.indices.iter().any(|i| *i as usize >= n) {
            return Err(AssetError::Mesh(format!(
                "{}: an index is past the last vertex",
                self.name
            )));
        }
        let mut end = 0u64;
        for sub in &self.submeshes {
            let stop = u64::from(sub.first_index) + u64::from(sub.index_count);
            if u64::from(sub.first_index) < end || stop > self.indices.len() as u64 {
                return Err(AssetError::Mesh(format!(
                    "{}: submesh ranges overlap or run past the indices",
                    self.name
                )));
            }
            end = stop;
        }
        Ok(())
    }

    /// Axis-aligned bounds of the positions.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        crate::mesh_bounds(&self.positions)
    }
}

/// Pixel storage.
#[derive(Clone, Debug, PartialEq)]
pub enum Pixels {
    /// 8-bit RGBA, row-major, top row first.
    Rgba8(Vec<u8>),
    /// Linear float RGBA (HDR sources such as EXR).
    RgbaF32(Vec<f32>),
}

/// An image.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureIr {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// True when 8-bit values are sRGB-encoded colour.
    pub srgb: bool,
}

impl TextureIr {
    pub fn is_hdr(&self) -> bool {
        matches!(self.pixels, Pixels::RgbaF32(_))
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        // Checked: a decoded scene's sizes are untrusted, and on a 32-bit target (or with a
        // 2^32 × 2^32 texture anywhere) the product overflows (VER-07).
        let values = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|texels| texels.checked_mul(4));
        let len = match &self.pixels {
            Pixels::Rgba8(p) => p.len(),
            Pixels::RgbaF32(p) => p.len(),
        };
        if self.width == 0 || self.height == 0 || values != Some(len) {
            return Err(AssetError::Texture(format!(
                "{}: {}x{} has {len} values",
                self.name, self.width, self.height
            )));
        }
        Ok(())
    }
}

/// glTF alpha modes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AlphaMode {
    #[default]
    Opaque,
    /// Alpha below the cutoff is discarded.
    Mask(f32),
    Blend,
}

/// A material slot's texture: an index into [`SceneIr::textures`] and the UV set it uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRef {
    pub texture: u32,
    pub uv_set: u32,
}

/// A PBR metallic-roughness material.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialIr {
    pub name: String,
    /// Linear RGBA factor.
    pub base_color: [f32; 4],
    pub base_color_texture: Option<TextureRef>,
    pub metallic: f32,
    pub roughness: f32,
    /// Roughness in G, metallic in B.
    pub metallic_roughness_texture: Option<TextureRef>,
    pub normal_texture: Option<TextureRef>,
    pub normal_scale: f32,
    pub occlusion_texture: Option<TextureRef>,
    pub occlusion_strength: f32,
    /// Linear RGB factor.
    pub emissive: [f32; 3],
    pub emissive_texture: Option<TextureRef>,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
}

impl Default for MaterialIr {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_color: [1.0; 4],
            base_color_texture: None,
            metallic: 1.0,
            roughness: 1.0,
            metallic_roughness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            emissive: [0.0; 3],
            emissive_texture: None,
            alpha_mode: AlphaMode::Opaque,
            double_sided: false,
        }
    }
}

/// Where a scene's texture comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum TextureSource {
    /// Pixels inside the scene file (a GLB buffer view or a data URI).
    Embedded(TextureIr),
    /// Another content file, by content-relative path. It is its own asset.
    External(String),
}

/// A texture a scene's materials use.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneTexture {
    pub name: String,
    pub source: TextureSource,
    pub usage: TextureUsage,
}

/// One joint of a skeleton.
#[derive(Clone, Debug, PartialEq)]
pub struct JointIr {
    pub name: String,
    /// Index of the parent joint in the same skeleton.
    pub parent: Option<u32>,
    /// Local transform in the rest pose.
    pub rest: Transform,
    /// The scene node this joint is.
    pub node: u32,
}

/// A skin's skeleton: joints with parents, a rest pose and inverse bind matrices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkeletonIr {
    pub name: String,
    /// Parents come before their children.
    pub joints: Vec<JointIr>,
    /// One per joint, column-major.
    pub inverse_bind: Vec<[[f32; 4]; 4]>,
}

impl SkeletonIr {
    /// The joint for a scene node.
    pub fn joint_of_node(&self, node: u32) -> Option<u32> {
        self.joints
            .iter()
            .position(|joint| joint.node == node)
            .map(|index| index as u32)
    }
}

/// What an animation channel drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnimPath {
    Translation,
    Rotation,
    Scale,
    /// Morph target weights.
    Weights,
}

impl AnimPath {
    pub fn components(self) -> usize {
        match self {
            AnimPath::Rotation => 4,
            AnimPath::Translation | AnimPath::Scale => 3,
            AnimPath::Weights => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Interpolation {
    Step,
    #[default]
    Linear,
    /// Values hold `in-tangent, value, out-tangent` per key.
    CubicSpline,
}

/// One animated property of one node.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimChannelIr {
    /// Scene node index.
    pub node: u32,
    pub path: AnimPath,
    pub interpolation: Interpolation,
    /// Key times in seconds, increasing.
    pub times: Vec<f32>,
    /// `components` floats per key (three times that for cubic splines).
    pub values: Vec<f32>,
    /// Floats per value: 3, 4, or the morph target count.
    pub components: u32,
}

impl AnimChannelIr {
    /// The value at `time`, clamped to the key range.
    pub fn sample(&self, time: f32) -> Vec<f32> {
        let c = self.components as usize;
        let stride = if self.interpolation == Interpolation::CubicSpline {
            3 * c
        } else {
            c
        };
        let value_at = |key: usize| -> &[f32] {
            let base = key * stride
                + if self.interpolation == Interpolation::CubicSpline {
                    c
                } else {
                    0
                };
            &self.values[base..base + c]
        };
        let n = self.times.len();
        if n == 0 || self.values.len() < n * stride {
            return vec![0.0; c];
        }
        if time <= self.times[0] || n == 1 {
            return value_at(0).to_vec();
        }
        if time >= self.times[n - 1] {
            return value_at(n - 1).to_vec();
        }
        let next = self.times.partition_point(|t| *t <= time).min(n - 1);
        let prev = next - 1;
        let (t0, t1) = (self.times[prev], self.times[next]);
        let dt = (t1 - t0).max(1e-9);
        let s = ((time - t0) / dt).clamp(0.0, 1.0);
        let (a, b) = (value_at(prev), value_at(next));
        let mut out: Vec<f32> = match self.interpolation {
            Interpolation::Step => a.to_vec(),
            Interpolation::Linear if self.path == AnimPath::Rotation => {
                slerp([a[0], a[1], a[2], a[3]], [b[0], b[1], b[2], b[3]], s).to_vec()
            }
            Interpolation::Linear => (0..c).map(|i| a[i] + (b[i] - a[i]) * s).collect(),
            Interpolation::CubicSpline => {
                let out_tangent = &self.values[prev * stride + 2 * c..prev * stride + 3 * c];
                let in_tangent = &self.values[next * stride..next * stride + c];
                let (s2, s3) = (s * s, s * s * s);
                (0..c)
                    .map(|i| {
                        (2.0 * s3 - 3.0 * s2 + 1.0) * a[i]
                            + (s3 - 2.0 * s2 + s) * dt * out_tangent[i]
                            + (-2.0 * s3 + 3.0 * s2) * b[i]
                            + (s3 - s2) * dt * in_tangent[i]
                    })
                    .collect()
            }
        };
        if self.path == AnimPath::Rotation && out.len() == 4 {
            let q = normalize4([out[0], out[1], out[2], out[3]]);
            out.copy_from_slice(&q);
        }
        out
    }
}

/// Spherical interpolation along the shorter arc: `euc_math`'s [`Quat::slerp`] in strict mode
/// ([`Quat::slerp_strict`]), so a resampled clip is the same bytes on every host and a shared
/// cache may hold it under one key (APIPE-48). It moved here from an `acos` copy with
/// `ANIM_PROCESSOR_VERSION` 2, which keys only scene cooks.
///
/// [`Quat::slerp`]: euc_math::Quat::slerp
/// [`Quat::slerp_strict`]: euc_math::Quat::slerp_strict
pub fn slerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let quat = |q: [f32; 4]| euc_math::Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    };
    let q = quat(a).slerp_strict(quat(b), t);
    normalize4([q.x, q.y, q.z, q.w])
}

/// An animation clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationIr {
    pub name: String,
    /// Seconds; the last key time.
    pub duration: f32,
    pub channels: Vec<AnimChannelIr>,
}

/// A scene node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeIr {
    pub name: String,
    pub parent: Option<u32>,
    pub children: Vec<u32>,
    pub transform: Transform,
    pub mesh: Option<u32>,
    pub skin: Option<u32>,
}

/// Everything a scene file (glTF, GLB, FBX) holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneIr {
    pub name: String,
    pub nodes: Vec<NodeIr>,
    /// Nodes without a parent, in the default scene's order.
    pub roots: Vec<u32>,
    pub meshes: Vec<MeshIr>,
    pub materials: Vec<MaterialIr>,
    pub textures: Vec<SceneTexture>,
    pub skins: Vec<SkeletonIr>,
    pub animations: Vec<AnimationIr>,
    /// Content-relative paths of other files the import read (buffers, images).
    pub references: Vec<String>,
    /// Things the importer skipped or fixed, for the import report.
    pub warnings: Vec<String>,
}

impl SceneIr {
    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(MeshIr::triangle_count).sum()
    }

    pub fn vertex_count(&self) -> usize {
        self.meshes.iter().map(MeshIr::vertex_count).sum()
    }

    /// The world matrix of a node: its transform times its parents'.
    pub fn world_matrix(&self, node: u32) -> [[f32; 4]; 4] {
        let mut chain = Vec::new();
        let mut at = Some(node);
        while let Some(index) = at {
            if chain.len() > self.nodes.len() {
                break;
            }
            let Some(n) = self.nodes.get(index as usize) else {
                break;
            };
            chain.push(n.transform.to_matrix());
            at = n.parent;
        }
        chain
            .into_iter()
            .rev()
            .fold(Transform::IDENTITY.to_matrix(), mat_mul)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(b"MIR0", SCENE_IR_VERSION);
        w.put(self);
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let (mut r, version) = Reader::with_magic(bytes, b"MIR0", SCENE_IR_VERSION, "scene IR")?;
        // A blob from another build of the FBX worker is refused, never misread.
        if version != SCENE_IR_VERSION {
            return Err(r
                .err(&format!(
                    "version {version}; this build reads only {SCENE_IR_VERSION}"
                ))
                .into());
        }
        let scene: SceneIr = r.get()?;
        // Meshes and embedded images are checked here rather than in the wire codec, which
        // reports format errors only (APIPE-21).
        for mesh in &scene.meshes {
            mesh.validate()?;
        }
        for texture in &scene.textures {
            if let TextureSource::Embedded(image) = &texture.source {
                image.validate()?;
            }
        }
        r.end()?;
        Ok(scene)
    }
}

/// Column-major matrix product `a * b`.
pub fn mat_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for (c, column) in out.iter_mut().enumerate() {
        for (r, value) in column.iter_mut().enumerate() {
            *value = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    out
}

/// The scene IR format version. Bump it when the encoding changes.
/// Version 2 adds morph targets (APIPE-05); older blobs are refused rather than misread.
pub const SCENE_IR_VERSION: u16 = 2;

// ---------- Binary forms ----------

impl Wire for Transform {
    fn put(&self, w: &mut Writer) {
        w.put(&self.translation);
        w.put(&self.rotation);
        w.put(&self.scale);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            translation: r.get()?,
            rotation: r.get()?,
            scale: r.get()?,
        })
    }
}

impl Wire for Submesh {
    fn put(&self, w: &mut Writer) {
        w.u32(self.first_index);
        w.u32(self.index_count);
        w.put(&self.material);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            first_index: r.u32()?,
            index_count: r.u32()?,
            material: r.get()?,
        })
    }
}

// `Wire::get` for `MeshIr` and `TextureIr` reads the fields without checking them; the checks
// (`MeshIr::validate`, `TextureIr::validate`) run in `SceneIr::decode`, so a caller that reads
// either straight through the wire codec must validate it itself (APIPE-21).
impl Wire for MeshIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.positions);
        w.put(&self.normals);
        w.put(&self.tangents);
        w.put(&self.uv0);
        w.put(&self.uv1);
        w.put(&self.colors);
        w.put(&self.joints);
        w.put(&self.weights);
        w.put(&self.indices);
        w.put(&self.submeshes);
        w.put(&self.morph_targets);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let mesh = Self {
            name: r.str()?,
            positions: r.get()?,
            normals: r.get()?,
            tangents: r.get()?,
            uv0: r.get()?,
            uv1: r.get()?,
            colors: r.get()?,
            joints: r.get()?,
            weights: r.get()?,
            indices: r.get()?,
            submeshes: r.get()?,
            morph_targets: r.get()?,
            // Lightmap UVs are laid out after a scene is read (LGT-71).
            lightmap_resolution: 0,
        };
        Ok(mesh)
    }
}

impl Wire for MorphTargetIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.deltas);
        w.put(&self.normal_deltas);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            name: r.str()?,
            deltas: r.get()?,
            normal_deltas: r.get()?,
        })
    }
}

impl Wire for TextureIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.u32(self.width);
        w.u32(self.height);
        w.bool(self.srgb);
        match &self.pixels {
            Pixels::Rgba8(p) => {
                w.u8(0);
                w.blob(p);
            }
            Pixels::RgbaF32(p) => {
                w.u8(1);
                w.put(p);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let name = r.str()?;
        let width = r.u32()?;
        let height = r.u32()?;
        let srgb = r.bool()?;
        let pixels = match r.u8()? {
            0 => Pixels::Rgba8(r.blob()?),
            1 => Pixels::RgbaF32(r.get()?),
            _ => return Err(r.err("bad pixel kind")),
        };
        let texture = Self {
            name,
            width,
            height,
            pixels,
            srgb,
        };
        Ok(texture)
    }
}

impl Wire for TextureRef {
    fn put(&self, w: &mut Writer) {
        w.u32(self.texture);
        w.u32(self.uv_set);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            texture: r.u32()?,
            uv_set: r.u32()?,
        })
    }
}

impl Wire for AlphaMode {
    fn put(&self, w: &mut Writer) {
        match self {
            AlphaMode::Opaque => w.u8(0),
            AlphaMode::Mask(cutoff) => {
                w.u8(1);
                w.f32(*cutoff);
            }
            AlphaMode::Blend => w.u8(2),
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        match r.u8()? {
            0 => Ok(AlphaMode::Opaque),
            1 => Ok(AlphaMode::Mask(r.f32()?)),
            2 => Ok(AlphaMode::Blend),
            _ => Err(r.err("bad alpha mode")),
        }
    }
}

impl Wire for MaterialIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.base_color);
        w.put(&self.base_color_texture);
        w.f32(self.metallic);
        w.f32(self.roughness);
        w.put(&self.metallic_roughness_texture);
        w.put(&self.normal_texture);
        w.f32(self.normal_scale);
        w.put(&self.occlusion_texture);
        w.f32(self.occlusion_strength);
        w.put(&self.emissive);
        w.put(&self.emissive_texture);
        w.put(&self.alpha_mode);
        w.bool(self.double_sided);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            name: r.str()?,
            base_color: r.get()?,
            base_color_texture: r.get()?,
            metallic: r.f32()?,
            roughness: r.f32()?,
            metallic_roughness_texture: r.get()?,
            normal_texture: r.get()?,
            normal_scale: r.f32()?,
            occlusion_texture: r.get()?,
            occlusion_strength: r.f32()?,
            emissive: r.get()?,
            emissive_texture: r.get()?,
            alpha_mode: r.get()?,
            double_sided: r.bool()?,
        })
    }
}

impl Wire for SceneTexture {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        match &self.source {
            TextureSource::Embedded(t) => {
                w.u8(0);
                w.put(t);
            }
            TextureSource::External(path) => {
                w.u8(1);
                w.str(path);
            }
        }
        w.put(&self.usage);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let name = r.str()?;
        let source = match r.u8()? {
            0 => TextureSource::Embedded(r.get()?),
            1 => TextureSource::External(r.str()?),
            _ => return Err(r.err("bad texture source")),
        };
        Ok(Self {
            name,
            source,
            usage: r.get()?,
        })
    }
}

impl Wire for JointIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.parent);
        w.put(&self.rest);
        w.u32(self.node);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            name: r.str()?,
            parent: r.get()?,
            rest: r.get()?,
            node: r.u32()?,
        })
    }
}

impl Wire for SkeletonIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.joints);
        w.put(&self.inverse_bind);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let skeleton = Self {
            name: r.str()?,
            joints: r.get()?,
            inverse_bind: r.get()?,
        };
        for (index, joint) in skeleton.joints.iter().enumerate() {
            if joint.parent.is_some_and(|p| p as usize >= index) {
                return Err(r.err("a joint's parent comes after it"));
            }
        }
        if !skeleton.inverse_bind.is_empty() && skeleton.inverse_bind.len() != skeleton.joints.len()
        {
            return Err(r.err("inverse binds do not match joints"));
        }
        Ok(skeleton)
    }
}

impl Wire for AnimPath {
    fn put(&self, w: &mut Writer) {
        w.u8(*self as u8);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        match r.u8()? {
            0 => Ok(AnimPath::Translation),
            1 => Ok(AnimPath::Rotation),
            2 => Ok(AnimPath::Scale),
            3 => Ok(AnimPath::Weights),
            _ => Err(r.err("bad animation path")),
        }
    }
}

impl Wire for Interpolation {
    fn put(&self, w: &mut Writer) {
        w.u8(*self as u8);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        match r.u8()? {
            0 => Ok(Interpolation::Step),
            1 => Ok(Interpolation::Linear),
            2 => Ok(Interpolation::CubicSpline),
            _ => Err(r.err("bad interpolation")),
        }
    }
}

impl Wire for AnimChannelIr {
    fn put(&self, w: &mut Writer) {
        w.u32(self.node);
        w.put(&self.path);
        w.put(&self.interpolation);
        w.put(&self.times);
        w.put(&self.values);
        w.u32(self.components);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let channel = Self {
            node: r.u32()?,
            path: r.get()?,
            interpolation: r.get()?,
            times: r.get()?,
            values: r.get()?,
            components: r.u32()?,
        };
        let per_key = channel.components as usize
            * if channel.interpolation == Interpolation::CubicSpline {
                3
            } else {
                1
            };
        if channel.components == 0 || channel.values.len() != channel.times.len() * per_key {
            return Err(r.err("channel values do not match its keys"));
        }
        Ok(channel)
    }
}

impl Wire for AnimationIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.f32(self.duration);
        w.put(&self.channels);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            name: r.str()?,
            duration: r.f32()?,
            channels: r.get()?,
        })
    }
}

impl Wire for NodeIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.parent);
        w.put(&self.children);
        w.put(&self.transform);
        w.put(&self.mesh);
        w.put(&self.skin);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        Ok(Self {
            name: r.str()?,
            parent: r.get()?,
            children: r.get()?,
            transform: r.get()?,
            mesh: r.get()?,
            skin: r.get()?,
        })
    }
}

impl Wire for SceneIr {
    fn put(&self, w: &mut Writer) {
        w.str(&self.name);
        w.put(&self.nodes);
        w.put(&self.roots);
        w.put(&self.meshes);
        w.put(&self.materials);
        w.put(&self.textures);
        w.put(&self.skins);
        w.put(&self.animations);
        w.put(&self.references);
        w.put(&self.warnings);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        let scene = Self {
            name: r.str()?,
            nodes: r.get()?,
            roots: r.get()?,
            meshes: r.get()?,
            materials: r.get()?,
            textures: r.get()?,
            skins: r.get()?,
            animations: r.get()?,
            references: r.get()?,
            warnings: r.get()?,
        };
        let nodes = scene.nodes.len() as u32;
        let bad_node = scene.nodes.iter().any(|node| {
            node.parent.is_some_and(|p| p >= nodes)
                || node.children.iter().any(|c| *c >= nodes)
                || node.mesh.is_some_and(|m| m as usize >= scene.meshes.len())
                || node.skin.is_some_and(|s| s as usize >= scene.skins.len())
        });
        if bad_node || scene.roots.iter().any(|root| *root >= nodes) {
            return Err(r.err("a node index is out of range"));
        }
        Ok(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_round_trip_through_matrices() {
        let t = Transform {
            translation: [1.0, -2.0, 3.0],
            rotation: normalize4([0.2, 0.3, -0.1, 0.9]),
            scale: [2.0, 0.5, 1.5],
        };
        let back = Transform::from_matrix(t.to_matrix());
        for i in 0..3 {
            assert!((back.translation[i] - t.translation[i]).abs() < 1e-5);
            assert!((back.scale[i] - t.scale[i]).abs() < 1e-5);
        }
        let dot: f32 = (0..4).map(|i| back.rotation[i] * t.rotation[i]).sum();
        assert!(dot.abs() > 0.99999, "{back:?}");
        let id = mat_mul(t.to_matrix(), Transform::IDENTITY.to_matrix());
        assert_eq!(id, t.to_matrix());
    }

    #[test]
    fn channels_sample_linear_step_and_slerp() {
        let mut channel = AnimChannelIr {
            node: 0,
            path: AnimPath::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![0.0, 0.0, 0.0, 2.0, 4.0, 6.0],
            components: 3,
        };
        assert_eq!(channel.sample(0.5), [1.0, 2.0, 3.0]);
        assert_eq!(channel.sample(-1.0), [0.0, 0.0, 0.0]);
        assert_eq!(channel.sample(9.0), [2.0, 4.0, 6.0]);
        channel.interpolation = Interpolation::Step;
        assert_eq!(channel.sample(0.9), [0.0, 0.0, 0.0]);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let rotation = AnimChannelIr {
            node: 0,
            path: AnimPath::Rotation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, half, 0.0, half],
            components: 4,
        };
        let mid = rotation.sample(0.5);
        let angle = 2.0 * mid[3].acos();
        assert!((angle - std::f32::consts::FRAC_PI_4).abs() < 1e-4);
    }

    #[test]
    fn scene_ir_round_trips_and_rejects_bad_indices() {
        let mut scene = SceneIr {
            name: "s".into(),
            ..Default::default()
        };
        scene.meshes.push(MeshIr {
            name: "m".into(),
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            submeshes: vec![Submesh {
                first_index: 0,
                index_count: 3,
                material: Some(0),
            }],
            ..Default::default()
        });
        scene.materials.push(MaterialIr::default());
        scene.nodes.push(NodeIr {
            name: "n".into(),
            mesh: Some(0),
            ..Default::default()
        });
        scene.roots.push(0);
        let bytes = scene.encode();
        assert_eq!(SceneIr::decode(&bytes).unwrap(), scene);
        let mut bad = scene.clone();
        bad.nodes[0].mesh = Some(7);
        assert!(SceneIr::decode(&bad.encode()).is_err());
        let mut bad = scene;
        bad.meshes[0].indices[2] = 9;
        assert!(SceneIr::decode(&bad.encode()).is_err());
        for cut in 0..bytes.len() {
            assert!(SceneIr::decode(&bytes[..cut]).is_err());
        }
    }

    #[test]
    fn scene_ir_refuses_an_embedded_image_of_the_wrong_size() {
        let image = |pixels: Vec<u8>| SceneTexture {
            name: "albedo".into(),
            source: TextureSource::Embedded(TextureIr {
                name: "albedo.png".into(),
                width: 2,
                height: 2,
                pixels: Pixels::Rgba8(pixels),
                srgb: true,
            }),
            usage: TextureUsage::Color,
        };
        let mut scene = SceneIr {
            name: "s".into(),
            ..Default::default()
        };
        scene.textures.push(image(vec![0; 16]));
        assert_eq!(SceneIr::decode(&scene.encode()).unwrap(), scene);
        // 2x2 needs 16 values; 12 is refused by `SceneIr::decode` (APIPE-21), naming the image.
        scene.textures[0] = image(vec![0; 12]);
        match SceneIr::decode(&scene.encode()) {
            Err(AssetError::Texture(why)) => {
                assert_eq!(why, "albedo.png: 2x2 has 12 values");
            }
            other => panic!("expected a texture error, got {other:?}"),
        }
    }
}
