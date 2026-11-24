//! Lightmaps (LGT-20): a cell's lightmapped instances packed into one atlas, every covered
//! texel's irradiance traced through the probe bake's estimator, with a directional term and a
//! shadow mask, the padding filled, and the atlas stored as cooked BC6H and BC7 textures.
//!
//! A texel holds, like a probe, everything arriving at its surface but the direct sun and point
//! lights, which the resolve adds itself: the irradiance in lux about the face normal, `E`. The
//! direction texture holds `q`, the luminance-weighted mean direction the light came from
//! (`|q| ≤ 1`), as `q × 0.5 + 0.5`, and in alpha `a = 0.5 + 0.5 n_face·q`; a shading normal `n`
//! (normal-mapped) then sees `E × (0.5 + 0.5 n·q) ÷ a`, which is `E` itself on the face normal.
//! The shadow mask holds, per channel, the share of a texel that sees one static light: the sun
//! first when there is one, then the first point lights, four in all; LGT-21's `baked` shadow
//! method lights static surfaces with it.

use euc_asset_format::{CookedTexture, TextureFormat, TextureUsage};
use euc_asset_pipeline::{bc6h_encode_block, bc7_encode_block};
use euc_ddc::{CacheKey, CookCtx, CookStep, StepInputs, StepRunner};

use crate::scene::{BakeScene, Reader, Writer, V3};
use crate::trace::{add, area, cross, dot, luminance, normalize, scale, sub, Rng, Tracer, EPSILON};
use crate::uv::{
    generate_lightmap_uvs, pack, round4, LightmapMesh, LightmapUvs, UvSettings, MAX_LIGHTMAP_SIZE,
    MAX_PADDING,
};
use crate::BakeError;

/// The name of the lightmap UV step in cache keys and cook reports.
pub const LIGHTMAP_UV_STEP: &str = "euc.lighting.lightmap_uvs";
/// The UV step's version: bump it whenever the same inputs would lay out different bytes.
pub const LIGHTMAP_UV_STEP_VERSION: u32 = 1;
/// The name of the lightmap bake step in cache keys and cook reports.
pub const LIGHTMAP_BAKE_STEP: &str = "euc.lighting.lightmap_bake";
/// The bake step's version: bump it whenever the same inputs would bake different bytes.
pub const LIGHTMAP_BAKE_STEP_VERSION: u32 = 1;
/// Lights a shadow mask holds: the sun, then point lights.
pub const SHADOW_MASK_LIGHTS: usize = 4;
/// Most meshes in one bake's receivers.
pub const MAX_RECEIVER_MESHES: u32 = 1 << 16;
/// Most instances in one bake's receivers.
pub const MAX_RECEIVER_INSTANCES: u32 = 1 << 20;
/// Most samples a texel may trace.
pub const MAX_SAMPLES_PER_TEXEL: u32 = 1 << 16;
/// The smallest atlas side tried.
const MIN_ATLAS: u32 = 64;
/// How far a sample is drawn toward its triangle's centre, as a share of the way, so a sample on
/// an edge where a wall stands is never inside the wall's plane.
const INSET: f32 = 1e-3;

const RECEIVERS_MAGIC: [u8; 4] = *b"MLMR";
const SETTINGS_MAGIC: [u8; 4] = *b"MLMS";
const LIGHTMAP_MAGIC: [u8; 4] = *b"MLMP";
const VERSION: u16 = 1;

/// One lightmapped placement of a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapInstance {
    /// Index into [`LightmapReceivers::meshes`].
    pub mesh: u32,
    /// The mesh-to-scene affine transform, three rows of `[x, y, z, translation]`, with
    /// positions relative to the scene's origin.
    pub transform: [[f32; 4]; 3],
}

impl LightmapInstance {
    /// `mesh` moved by `offset`, unrotated and unscaled.
    pub fn at(mesh: u32, offset: V3) -> Self {
        Self {
            mesh,
            transform: [
                [1.0, 0.0, 0.0, offset[0]],
                [0.0, 1.0, 0.0, offset[1]],
                [0.0, 0.0, 1.0, offset[2]],
            ],
        }
    }

    fn apply(&self, p: V3) -> V3 {
        let m = &self.transform;
        std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    fn determinant(&self) -> f32 {
        let m = &self.transform;
        let rows: [V3; 3] = std::array::from_fn(|r| [m[r][0], m[r][1], m[r][2]]);
        dot(rows[0], cross(rows[1], rows[2]))
    }

    /// The instance's triangle `t` of `mesh` in the scene, wound so its front is the mesh's
    /// front even under a mirroring transform.
    fn corners(&self, mesh: &LightmapMesh, t: usize) -> [V3; 3] {
        let c = mesh.corners(t).map(|p| self.apply(p));
        if self.determinant() < 0.0 {
            [c[0], c[2], c[1]]
        } else {
            c
        }
    }
}

/// What a lightmap bake lights: meshes with lightmap UVs and their instances.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightmapReceivers {
    pub meshes: Vec<LightmapMesh>,
    pub instances: Vec<LightmapInstance>,
}

impl LightmapReceivers {
    /// Adds every instance's triangles to `scene` with `materials[i]` for instance `i`, wound as
    /// the bake sees them. A receiver is lit by the scene and shadows or bounces light only if
    /// the scene holds it; this puts the same triangles there.
    pub fn add_to_scene(&self, scene: &mut BakeScene, materials: &[u32]) -> Result<(), BakeError> {
        if materials.len() != self.instances.len() {
            return Err(BakeError::BadReceivers(
                "one material per instance is needed".into(),
            ));
        }
        self.check()?;
        for (instance, m) in self.instances.iter().zip(materials) {
            let mesh = &self.meshes[instance.mesh as usize];
            for t in 0..mesh.triangle_count() {
                scene.triangle(instance.corners(mesh, t), *m);
            }
        }
        Ok(())
    }

    /// Why these receivers cannot be baked, if they cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: String| Err(BakeError::BadReceivers(why));
        if self.meshes.len() > MAX_RECEIVER_MESHES as usize
            || self.instances.len() > MAX_RECEIVER_INSTANCES as usize
        {
            return bad(format!(
                "at most {MAX_RECEIVER_MESHES} meshes and {MAX_RECEIVER_INSTANCES} instances"
            ));
        }
        if self.instances.is_empty() {
            return bad("a lightmap needs at least one instance".into());
        }
        for (i, mesh) in self.meshes.iter().enumerate() {
            mesh.check()
                .map_err(|e| BakeError::BadReceivers(format!("mesh {i}: {e}")))?;
            if mesh.uvs.is_none() {
                return bad(format!(
                    "mesh {i} has no lightmap UVs; lay them out first (generate_lightmap_uvs)"
                ));
            }
        }
        for (i, instance) in self.instances.iter().enumerate() {
            if instance.mesh as usize >= self.meshes.len() {
                return bad(format!("instance {i} names a mesh that is not there"));
            }
            if !instance.transform.iter().flatten().all(|v| v.is_finite()) {
                return bad(format!("instance {i}'s transform is not finite"));
            }
            if instance.determinant().abs() < 1e-12 {
                return bad(format!("instance {i}'s transform flattens its mesh"));
            }
        }
        Ok(())
    }

    /// The step input: `magic "MLMR", version u16`, counted meshes (each [`LightmapMesh::encode`]
    /// whole), counted instances (mesh u32, twelve f32).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&RECEIVERS_MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.u32(self.meshes.len() as u32);
        for mesh in &self.meshes {
            w.0.extend_from_slice(&mesh.encode());
        }
        w.u32(self.instances.len() as u32);
        for instance in &self.instances {
            w.u32(instance.mesh);
            for v in instance.transform.iter().flatten() {
                w.f32(*v);
            }
        }
        w.0
    }

    /// Reads [`Self::encode`] and checks the receivers; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let receivers = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != RECEIVERS_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
                return Err(BakeError::BadReceivers(
                    "not lightmap receivers of this version".into(),
                ));
            }
            let count = r.count(MAX_RECEIVER_MESHES, 23)?;
            let mut meshes = Vec::with_capacity(count);
            for _ in 0..count {
                meshes.push(LightmapMesh::read(&mut r, false)?);
            }
            let count = r.count(MAX_RECEIVER_INSTANCES, 52)?;
            let mut instances = Vec::with_capacity(count);
            for _ in 0..count {
                let mesh = r.u32()?;
                let mut transform = [[0.0f32; 4]; 3];
                for v in transform.iter_mut().flatten() {
                    *v = r.f32()?;
                }
                instances.push(LightmapInstance { mesh, transform });
            }
            if r.at != bytes.len() {
                return Err(BakeError::BadReceivers("trailing bytes".into()));
            }
            Ok(Self { meshes, instances })
        })()
        .map_err(|e| match e {
            BakeError::BadScene(why) | BakeError::BadMesh(why) => BakeError::BadReceivers(why),
            e => e,
        })?;
        receivers.check()?;
        Ok(receivers)
    }
}

/// The atlas and how hard to trace it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapSettings {
    /// Texels per metre of surface (`r.gi.lightmap_texels_per_m`).
    pub texels_per_m: f32,
    /// The smallest rect an instance gets, in texels.
    pub min_size: u32,
    /// The largest atlas side (`r.gi.lightmap_max_size`); also the largest rect.
    pub max_size: u32,
    /// Passes that fill the texels round each chart from their neighbours.
    pub padding: u32,
    /// Samples a texel traces, jittered across it. Noise falls as one over the square root.
    pub samples_per_texel: u32,
    /// Bounces after which every path ends, as in [`crate::ProbeBakeSettings::max_bounces`].
    pub max_bounces: u32,
    /// A texel is buried when more than this share of its first hits are the back of a
    /// one-sided surface; its light is then filled from its neighbours.
    pub buried_fraction: f32,
    pub seed: u32,
}

impl Default for LightmapSettings {
    fn default() -> Self {
        Self::new()
    }
}

impl LightmapSettings {
    /// The defaults: 4 texels a metre and a 4096 atlas at most (`r.gi.lightmap_texels_per_m`
    /// and `r.gi.lightmap_max_size`), 256 samples a texel.
    pub fn new() -> Self {
        Self {
            texels_per_m: 4.0,
            min_size: 8,
            max_size: 4096,
            padding: 2,
            samples_per_texel: 256,
            max_bounces: 64,
            buried_fraction: 0.25,
            seed: 0,
        }
    }

    pub fn with_density(mut self, texels_per_m: f32) -> Self {
        self.texels_per_m = texels_per_m;
        self
    }

    pub fn with_samples(mut self, samples_per_texel: u32) -> Self {
        self.samples_per_texel = samples_per_texel;
        self
    }

    /// The UV settings that lay out meshes for this bake.
    pub fn uv_settings(&self) -> UvSettings {
        UvSettings {
            texels_per_m: self.texels_per_m,
            padding: self.padding,
            max_resolution: self.max_size.min(1024),
        }
    }

    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: &str| Err(BakeError::BadSettings(why.to_string()));
        if !(self.texels_per_m.is_finite()
            && self.texels_per_m > 0.0
            && self.texels_per_m <= 1024.0)
        {
            return bad("the texel density must be above 0 and at most 1024 a metre");
        }
        if !(MIN_ATLAS..=MAX_LIGHTMAP_SIZE).contains(&self.max_size)
            || !self.max_size.is_multiple_of(4)
        {
            return bad("the largest atlas must be a multiple of 4 from 64 to 8192");
        }
        if self.min_size < 4 || !self.min_size.is_multiple_of(4) || self.min_size > self.max_size {
            return bad(
                "the smallest rect must be a multiple of 4, at least 4 and at most the atlas",
            );
        }
        if self.padding > MAX_PADDING {
            return bad("padding is at most 16 texels");
        }
        if self.samples_per_texel == 0 || self.samples_per_texel > MAX_SAMPLES_PER_TEXEL {
            return bad("samples per texel must be 1 to 65536");
        }
        if self.max_bounces == 0 {
            return bad("a path needs at least one bounce");
        }
        if !(0.0..=1.0).contains(&self.buried_fraction) {
            return bad("the buried fraction must be 0 to 1");
        }
        Ok(())
    }

    /// The step input: `magic "MLMS", version u16`, density f32, smallest u32, largest u32,
    /// padding u32, samples u32, bounces u32, buried fraction f32, seed u32.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(38));
        w.0.extend_from_slice(&SETTINGS_MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.f32(self.texels_per_m);
        w.u32(self.min_size);
        w.u32(self.max_size);
        w.u32(self.padding);
        w.u32(self.samples_per_texel);
        w.u32(self.max_bounces);
        w.f32(self.buried_fraction);
        w.u32(self.seed);
        w.0
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let settings = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != SETTINGS_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
                return Err(BakeError::BadScene(String::new()));
            }
            let s = Self {
                texels_per_m: r.f32()?,
                min_size: r.u32()?,
                max_size: r.u32()?,
                padding: r.u32()?,
                samples_per_texel: r.u32()?,
                max_bounces: r.u32()?,
                buried_fraction: r.f32()?,
                seed: r.u32()?,
            };
            if r.at != bytes.len() {
                return Err(BakeError::BadScene(String::new()));
            }
            Ok(s)
        })()
        .map_err(|_| BakeError::BadSettings("not lightmap settings of this version".into()))?;
        settings.check()?;
        Ok(settings)
    }
}

/// What a texel holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexelState {
    /// No surface: outside every chart, or padding not reached by the fill.
    Empty,
    /// Traced.
    Baked,
    /// Traced, but buried in geometry and not reached by the fill: its light leaks.
    Buried,
    /// Padding or a buried texel, filled from its neighbours.
    Filled,
}

/// A baked atlas at full precision, before compression.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedLightmap {
    pub width: u32,
    pub height: u32,
    /// Per instance, its rect in the atlas: `[x, y, side]` in texels.
    pub rects: Vec<[u32; 3]>,
    /// The shadow mask's first channel is the sun.
    pub shadow_sun: bool,
    /// Point lights in the shadow mask after the sun, the scene's first ones.
    pub shadow_points: u32,
    /// Row-major, `width × height`: irradiance in lux about the face normal.
    pub irradiance: Vec<V3>,
    /// `q × 0.5 + 0.5` and `0.5 + 0.5 n_face·q`.
    pub direction: Vec<[f32; 4]>,
    /// Visibility of each shadow-mask light, 0 to 1.
    pub shadow: Vec<[f32; 4]>,
    pub state: Vec<TexelState>,
}

/// A cooked lightmap atlas: the bake step's output.
#[derive(Clone, Debug, PartialEq)]
pub struct Lightmap {
    pub width: u32,
    pub height: u32,
    /// Per instance, `[x, y, side]` in texels.
    pub rects: Vec<[u32; 3]>,
    pub shadow_sun: bool,
    pub shadow_points: u32,
    /// BC6H unsigned, one level: irradiance in lux.
    pub irradiance: CookedTexture,
    /// BC7 linear, one level: the directional term.
    pub direction: CookedTexture,
    /// BC7 linear, one level: the shadow mask.
    pub shadow: CookedTexture,
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

impl BakedLightmap {
    /// Compresses the atlas: irradiance to BC6H, the direction and shadow mask to BC7.
    pub fn to_lightmap(&self) -> Lightmap {
        let (w, h) = (self.width as usize, self.height as usize);
        let blocks = |encode: &dyn Fn(usize, usize) -> [u8; 16]| {
            let mut out = Vec::with_capacity(w * h);
            for by in (0..h).step_by(4) {
                for bx in (0..w).step_by(4) {
                    out.extend_from_slice(&encode(bx, by));
                }
            }
            out
        };
        let at = |bx: usize, by: usize, k: usize| (by + k / 4) * w + bx + k % 4;
        let irradiance = blocks(&|bx, by| {
            bc6h_encode_block(&std::array::from_fn(|k| self.irradiance[at(bx, by, k)]))
        });
        let direction = blocks(&|bx, by| {
            bc7_encode_block(&std::array::from_fn(|k| {
                self.direction[at(bx, by, k)].map(to_u8)
            }))
        });
        let shadow = blocks(&|bx, by| {
            bc7_encode_block(&std::array::from_fn(|k| {
                self.shadow[at(bx, by, k)].map(to_u8)
            }))
        });
        let texture = |name: &str, format, mip| CookedTexture {
            name: name.to_string(),
            format,
            usage: TextureUsage::Linear,
            width: self.width,
            height: self.height,
            mips: vec![mip],
        };
        Lightmap {
            width: self.width,
            height: self.height,
            rects: self.rects.clone(),
            shadow_sun: self.shadow_sun,
            shadow_points: self.shadow_points,
            irradiance: texture("lightmap.irradiance", TextureFormat::Bc6h, irradiance),
            direction: texture("lightmap.direction", TextureFormat::Bc7, direction),
            shadow: texture("lightmap.shadow", TextureFormat::Bc7, shadow),
        }
    }

    /// The step's bytes: [`Lightmap::encode`] of [`Self::to_lightmap`].
    pub fn encode(&self) -> Vec<u8> {
        self.to_lightmap().encode()
    }
}

impl Lightmap {
    /// `[scale_u, scale_v, offset_u, offset_v]`: an instance's lightmap UV `uv` is at
    /// `uv × scale + offset` in the atlas.
    pub fn scale_offset(&self, instance: usize) -> [f32; 4] {
        scale_offset(self.rects[instance], self.width, self.height)
    }

    /// `magic "MLMP", version u16`, width u32, height u32, a sun flag byte, shadow points u32,
    /// counted rects (x, y, side u32), then the irradiance, direction and shadow textures, each
    /// a length u32 and its `MTEX` bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(&LIGHTMAP_MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.u32(self.width);
        w.u32(self.height);
        w.0.push(u8::from(self.shadow_sun));
        w.u32(self.shadow_points);
        w.u32(self.rects.len() as u32);
        for r in &self.rects {
            for v in r {
                w.u32(*v);
            }
        }
        for t in [&self.irradiance, &self.direction, &self.shadow] {
            let bytes = t.encode();
            w.u32(bytes.len() as u32);
            w.0.extend_from_slice(&bytes);
        }
        w.0
    }

    /// Reads [`Self::encode`]; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let bad = |why: &str| BakeError::BadLightmap(why.to_string());
        let mut r = Reader { bytes, at: 0 };
        let lightmap = (|| {
            if r.take(4)? != LIGHTMAP_MAGIC || u16::from_le_bytes(r.array()?) != VERSION {
                return Err(bad("not a lightmap of this version"));
            }
            let (width, height) = (r.u32()?, r.u32()?);
            let shadow_sun = match r.take(1)?[0] {
                0 => false,
                1 => true,
                _ => return Err(bad("bad sun flag")),
            };
            let shadow_points = r.u32()?;
            let count = r.count(MAX_RECEIVER_INSTANCES, 12)?;
            let mut rects = Vec::with_capacity(count);
            for _ in 0..count {
                rects.push([r.u32()?, r.u32()?, r.u32()?]);
            }
            let mut texture = || -> Result<CookedTexture, BakeError> {
                let len = r.u32()? as usize;
                CookedTexture::decode(r.take(len)?)
                    .map_err(|e| BakeError::BadLightmap(e.to_string()))
            };
            let (irradiance, direction, shadow) = (texture()?, texture()?, texture()?);
            Ok(Self {
                width,
                height,
                rects,
                shadow_sun,
                shadow_points,
                irradiance,
                direction,
                shadow,
            })
        })()
        .map_err(|e| match e {
            BakeError::BadScene(why) => BakeError::BadLightmap(why),
            e => e,
        })?;
        if r.at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        let l = &lightmap;
        let sized = |t: &CookedTexture, f| {
            t.format == f && t.width == l.width && t.height == l.height && t.mips.len() == 1
        };
        if !sized(&l.irradiance, TextureFormat::Bc6h)
            || !sized(&l.direction, TextureFormat::Bc7)
            || !sized(&l.shadow, TextureFormat::Bc7)
        {
            return Err(bad("the textures do not match the atlas"));
        }
        if l.rects.iter().any(|[x, y, s]| {
            u64::from(*x) + u64::from(*s) > u64::from(l.width)
                || u64::from(*y) + u64::from(*s) > u64::from(l.height)
        }) {
            return Err(bad("a rect is outside the atlas"));
        }
        if usize::from(l.shadow_sun) + l.shadow_points as usize > SHADOW_MASK_LIGHTS {
            return Err(bad("a shadow mask holds four lights"));
        }
        Ok(lightmap)
    }
}

fn scale_offset(rect: [u32; 3], width: u32, height: u32) -> [f32; 4] {
    let [x, y, side] = rect;
    [
        side as f32 / width as f32,
        side as f32 / height as f32,
        x as f32 / width as f32,
        y as f32 / height as f32,
    ]
}

/// A texel's surface: which instance and triangle cover it.
#[derive(Clone, Copy, Debug)]
struct Cover {
    instance: u32,
    triangle: u32,
}

/// One instance's triangles in the scene and in atlas texels.
struct Placed {
    world: Vec<[V3; 3]>,
    texels: Vec<[[f32; 2]; 3]>,
}

/// Everything the texels need, made once before tracing.
struct Plan {
    width: u32,
    height: u32,
    rects: Vec<[u32; 3]>,
    placed: Vec<Placed>,
    /// Covered texels in row-major order.
    texels: Vec<(u32, Cover)>,
    shadow_sun: bool,
    shadow_points: u32,
    clamped: usize,
}

/// Barycentric coordinates of `p` in triangle `t`, `None` for a degenerate triangle.
fn barycentric(t: &[[f32; 2]; 3], p: [f32; 2]) -> Option<V3> {
    let d = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
    if d.abs() < 1e-12 {
        return None;
    }
    let b1 = ((p[0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (p[1] - t[0][1])) / d;
    let b2 = ((t[1][0] - t[0][0]) * (p[1] - t[0][1]) - (p[0] - t[0][0]) * (t[1][1] - t[0][1])) / d;
    Some([1.0 - b1 - b2, b1, b2])
}

/// The point of triangle `t` nearest `p`, as barycentric coordinates.
fn nearest(t: &[[f32; 2]; 3], p: [f32; 2]) -> Option<V3> {
    let b = barycentric(t, p)?;
    if b.iter().all(|v| *v >= 0.0) {
        return Some(b);
    }
    // The nearest point on each edge; the closest of the three.
    let mut best: Option<(f32, V3)> = None;
    for k in 0..3 {
        let (i, j) = (k, (k + 1) % 3);
        let (a, c) = (t[i], t[j]);
        let e = [c[0] - a[0], c[1] - a[1]];
        let len2 = e[0] * e[0] + e[1] * e[1];
        let s = if len2 > 0.0 {
            (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = [a[0] + e[0] * s, a[1] + e[1] * s];
        let d2 = (q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1]);
        if best.is_none_or(|(b, _)| d2 < b) {
            let mut bary = [0.0f32; 3];
            bary[i] = 1.0 - s;
            bary[j] = s;
            best = Some((d2, bary));
        }
    }
    best.map(|(_, b)| b)
}

fn distance2(t: &[[f32; 2]; 3], p: [f32; 2]) -> f32 {
    match nearest(t, p) {
        Some(b) => {
            let q = [
                b[0] * t[0][0] + b[1] * t[1][0] + b[2] * t[2][0],
                b[0] * t[0][1] + b[1] * t[1][1] + b[2] * t[2][1],
            ];
            (q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1])
        }
        None => f32::MAX,
    }
}

fn plan(
    scene: &BakeScene,
    receivers: &LightmapReceivers,
    settings: &LightmapSettings,
) -> Result<Plan, BakeError> {
    scene.check()?;
    receivers.check()?;
    settings.check()?;
    // Each instance's rect.
    let mut sides = Vec::with_capacity(receivers.instances.len());
    let mut clamped = 0;
    let mut placed = Vec::with_capacity(receivers.instances.len());
    for (i, instance) in receivers.instances.iter().enumerate() {
        let mesh = &receivers.meshes[instance.mesh as usize];
        let uvs = mesh.uvs.as_deref().unwrap_or_default();
        let world: Vec<[V3; 3]> = (0..mesh.triangle_count())
            .map(|t| instance.corners(mesh, t))
            .collect();
        let world_area: f64 = world.iter().map(|t| f64::from(area(t))).sum();
        let uv_area: f64 = (0..mesh.triangle_count())
            .map(|t| {
                let i = &mesh.indices[t * 3..t * 3 + 3];
                let [a, b, c] = [uvs[i[0] as usize], uvs[i[1] as usize], uvs[i[2] as usize]];
                0.5 * f64::from(
                    ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs(),
                )
            })
            .sum();
        if uv_area < 1e-12 {
            return Err(BakeError::BadReceivers(format!(
                "instance {i}'s mesh has no lightmap UV area"
            )));
        }
        let wanted =
            round4((f64::from(settings.texels_per_m) * (world_area / uv_area).sqrt()) as f32);
        let floor = settings
            .min_size
            .max(round4(mesh.uv_resolution as f32 * 0.5));
        let side = wanted.max(floor);
        if side > settings.max_size {
            clamped += 1;
        }
        let side = side.min(settings.max_size);
        sides.push(side);
        placed.push(world);
    }
    // The atlas: the smallest square from 64 that holds every rect.
    let sizes: Vec<[u32; 2]> = sides.iter().map(|s| [*s, *s]).collect();
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| sides[b].cmp(&sides[a]).then(a.cmp(&b)));
    let mut size = MIN_ATLAS.min(settings.max_size);
    let at = loop {
        if let Some(at) = pack(size, &sizes, &order) {
            break at;
        }
        if size >= settings.max_size {
            let texels: u64 = sides.iter().map(|s| u64::from(*s) * u64::from(*s)).sum();
            return Err(BakeError::BadReceivers(format!(
                "the instances need about {texels} texels, more than a {size} atlas holds; \
                 lower the density or split the cell"
            )));
        }
        size = (size * 2).min(settings.max_size);
    };
    let rects: Vec<[u32; 3]> = at
        .iter()
        .zip(&sides)
        .map(|(p, s)| [p[0], p[1], *s])
        .collect();
    let placed: Vec<Placed> = placed
        .into_iter()
        .zip(&receivers.instances)
        .zip(&rects)
        .map(|((world, instance), rect)| {
            let mesh = &receivers.meshes[instance.mesh as usize];
            let uvs = mesh.uvs.as_deref().unwrap_or_default();
            let mirrored = instance.determinant() < 0.0;
            let texels = (0..mesh.triangle_count())
                .map(|t| {
                    let i = &mesh.indices[t * 3..t * 3 + 3];
                    let c = [0, 1, 2].map(|k| {
                        let uv = uvs[i[k] as usize];
                        [
                            rect[0] as f32 + uv[0] * rect[2] as f32,
                            rect[1] as f32 + uv[1] * rect[2] as f32,
                        ]
                    });
                    if mirrored {
                        [c[0], c[2], c[1]]
                    } else {
                        c
                    }
                })
                .collect();
            Placed { world, texels }
        })
        .collect();
    // Coverage: centres first, then texels a triangle touches within half a diagonal.
    let (w, h) = (size as usize, size as usize);
    let mut cover: Vec<Option<Cover>> = vec![None; w * h];
    for conservative in [false, true] {
        for (i, p) in placed.iter().enumerate() {
            let rect = rects[i];
            for (t, tri) in p.texels.iter().enumerate() {
                let lo = |k: usize| tri.iter().map(|v| v[k]).fold(f32::MAX, f32::min);
                let hi = |k: usize| tri.iter().map(|v| v[k]).fold(f32::MIN, f32::max);
                let clampx = |v: f32| (v.max(rect[0] as f32) as u32).min(rect[0] + rect[2] - 1);
                let clampy = |v: f32| (v.max(rect[1] as f32) as u32).min(rect[1] + rect[2] - 1);
                let (x0, x1) = (clampx(lo(0) - 1.0), clampx(hi(0) + 1.0));
                let (y0, y1) = (clampy(lo(1) - 1.0), clampy(hi(1) + 1.0));
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let slot = &mut cover[y as usize * w + x as usize];
                        if slot.is_some() {
                            continue;
                        }
                        let c = [x as f32 + 0.5, y as f32 + 0.5];
                        let inside = if conservative {
                            distance2(tri, c) <= 0.5
                        } else {
                            barycentric(tri, c).is_some_and(|b| b.iter().all(|v| *v >= 0.0))
                        };
                        if inside {
                            *slot = Some(Cover {
                                instance: i as u32,
                                triangle: t as u32,
                            });
                        }
                    }
                }
            }
        }
    }
    let texels = cover
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.map(|c| (i as u32, c)))
        .collect();
    let shadow_sun = scene.sun.is_some();
    let shadow_points =
        (SHADOW_MASK_LIGHTS - usize::from(shadow_sun)).min(scene.points.len()) as u32;
    Ok(Plan {
        width: size,
        height: size,
        rects,
        placed,
        texels,
        shadow_sun,
        shadow_points,
        clamped,
    })
}

/// One traced texel.
#[derive(Clone, Copy, Debug)]
struct Texel {
    irradiance: V3,
    direction: [f32; 4],
    shadow: [f32; 4],
    buried: bool,
}

fn bake_texel(
    tracer: &Tracer<'_>,
    scene: &BakeScene,
    plan: &Plan,
    settings: &LightmapSettings,
    index: u32,
    cover: Cover,
) -> Texel {
    let placed = &plan.placed[cover.instance as usize];
    let tri = &placed.texels[cover.triangle as usize];
    let world = &placed.world[cover.triangle as usize];
    let n = normalize(cross(sub(world[1], world[0]), sub(world[2], world[0])));
    let (x, y) = (index % plan.width, index / plan.width);
    let samples = settings.samples_per_texel;
    let mut irradiance = [0.0f32; 3];
    let mut toward = [0.0f32; 3];
    let mut shadow = [0.0f32; 4];
    let mut buried = 0u32;
    let inv = 1.0 / samples as f32;
    for s in 0..samples {
        let mut rng = Rng::new(index, s, settings.seed);
        let p = [x as f32 + rng.next(), y as f32 + rng.next()];
        let b = nearest(tri, p).unwrap_or([1.0 / 3.0; 3]);
        let b = b.map(|v| v * (1.0 - INSET) + INSET / 3.0);
        let at = add(
            add(scale(world[0], b[0]), scale(world[1], b[1])),
            scale(world[2], b[2]),
        );
        let origin = add(at, scale(n, EPSILON));
        let sample = tracer.irradiance(origin, n, &mut rng);
        irradiance = add(irradiance, scale(sample.irradiance, inv));
        toward = add(toward, sample.toward);
        if sample.first.is_some_and(|f| f.inside) {
            buried += 1;
        }
        let mut channel = 0;
        if let Some(sun) = scene.sun {
            if !tracer.occluded(origin, sun.direction, f32::MAX) {
                shadow[channel] += inv;
            }
            channel += 1;
        }
        for light in &scene.points[..plan.shadow_points as usize] {
            let to = sub(light.position, origin);
            let dist = dot(to, to).sqrt();
            let l = scale(to, 1.0 / dist.max(1e-12));
            if !tracer.occluded(origin, l, dist) {
                shadow[channel] += inv;
            }
            channel += 1;
        }
    }
    // The luminance-weighted mean direction: |q| ≤ 1 as a mean of unit vectors.
    let weight = luminance(irradiance) * samples as f32;
    let q = if weight > 0.0 {
        let q = scale(toward, 1.0 / weight);
        let len = dot(q, q).sqrt();
        if len > 1.0 {
            scale(q, 1.0 / len)
        } else {
            q
        }
    } else {
        [0.0; 3]
    };
    Texel {
        irradiance,
        direction: [
            q[0] * 0.5 + 0.5,
            q[1] * 0.5 + 0.5,
            q[2] * 0.5 + 0.5,
            0.5 + 0.5 * dot(n, q),
        ],
        shadow,
        buried: buried as f32 > settings.buried_fraction * samples as f32,
    }
}

fn assemble(plan: &Plan, settings: &LightmapSettings, texels: Vec<Texel>) -> BakedLightmap {
    let n = (plan.width * plan.height) as usize;
    let mut out = BakedLightmap {
        width: plan.width,
        height: plan.height,
        rects: plan.rects.clone(),
        shadow_sun: plan.shadow_sun,
        shadow_points: plan.shadow_points,
        irradiance: vec![[0.0; 3]; n],
        direction: vec![[0.0; 4]; n],
        shadow: vec![[0.0; 4]; n],
        state: vec![TexelState::Empty; n],
    };
    for ((i, _), t) in plan.texels.iter().zip(texels) {
        let i = *i as usize;
        out.irradiance[i] = t.irradiance;
        out.direction[i] = t.direction;
        out.shadow[i] = t.shadow;
        out.state[i] = if t.buried {
            TexelState::Buried
        } else {
            TexelState::Baked
        };
    }
    fill(&mut out, settings.padding);
    out
}

/// Fills empty texels (for `padding` passes) and buried ones (until none is reached) inside
/// each rect from the mean of their valid neighbours, in a fixed order.
fn fill(out: &mut BakedLightmap, padding: u32) {
    let w = out.width as usize;
    for rect in out.rects.clone() {
        let [x0, y0, side] = rect.map(|v| v as usize);
        let mut pass = 0usize;
        loop {
            let mut updates = Vec::new();
            for y in y0..y0 + side {
                for x in x0..x0 + side {
                    let i = y * w + x;
                    let eligible = match out.state[i] {
                        TexelState::Buried => true,
                        TexelState::Empty => pass < padding as usize,
                        _ => false,
                    };
                    if !eligible {
                        continue;
                    }
                    let (mut e, mut d, mut s, mut count) =
                        ([0.0f32; 3], [0.0f32; 4], [0.0f32; 4], 0u32);
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                            if (dx, dy) == (0, 0)
                                || nx < x0 as i64
                                || ny < y0 as i64
                                || nx >= (x0 + side) as i64
                                || ny >= (y0 + side) as i64
                            {
                                continue;
                            }
                            let j = ny as usize * w + nx as usize;
                            if matches!(out.state[j], TexelState::Baked | TexelState::Filled) {
                                e = add(e, out.irradiance[j]);
                                for k in 0..4 {
                                    d[k] += out.direction[j][k];
                                    s[k] += out.shadow[j][k];
                                }
                                count += 1;
                            }
                        }
                    }
                    if count > 0 {
                        let inv = 1.0 / count as f32;
                        updates.push((i, scale(e, inv), d.map(|v| v * inv), s.map(|v| v * inv)));
                    }
                }
            }
            if updates.is_empty() || pass > side {
                break;
            }
            for (i, e, d, s) in updates {
                out.irradiance[i] = e;
                out.direction[i] = d;
                out.shadow[i] = s;
                out.state[i] = TexelState::Filled;
            }
            pass += 1;
        }
    }
}

/// Bakes a lightmap atlas on this thread. The same as the cook step's, bit for bit.
pub fn bake_lightmap(
    scene: &BakeScene,
    receivers: &LightmapReceivers,
    settings: &LightmapSettings,
) -> Result<BakedLightmap, BakeError> {
    let plan = plan(scene, receivers, settings)?;
    let tracer = Tracer::new(scene, settings.max_bounces);
    let texels = plan
        .texels
        .iter()
        .map(|(i, c)| bake_texel(&tracer, scene, &plan, settings, *i, *c))
        .collect();
    Ok(assemble(&plan, settings, texels))
}

/// The lightmap UV cook step: `mesh` and `uvs` in, [`LightmapUvs::encode`] out.
#[derive(Clone, Copy, Debug, Default)]
pub struct LightmapUvStep;

impl CookStep for LightmapUvStep {
    fn name(&self) -> &'static str {
        LIGHTMAP_UV_STEP
    }

    fn version(&self) -> u32 {
        LIGHTMAP_UV_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let mesh = LightmapMesh::decode(ctx.input("mesh")?).map_err(|e| e.to_string())?;
        let settings = UvSettings::decode(ctx.input("uvs")?).map_err(|e| e.to_string())?;
        let uvs = generate_lightmap_uvs(&mesh, &settings).map_err(|e| e.to_string())?;
        Ok(uvs.encode())
    }
}

/// The lightmap bake cook step: `scene`, `receivers` and `lightmap` in, [`Lightmap::encode`]
/// out.
#[derive(Clone, Copy, Debug, Default)]
pub struct LightmapBakeStep;

impl CookStep for LightmapBakeStep {
    fn name(&self) -> &'static str {
        LIGHTMAP_BAKE_STEP
    }

    fn version(&self) -> u32 {
        LIGHTMAP_BAKE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let scene = BakeScene::decode(ctx.input("scene")?).map_err(|e| e.to_string())?;
        let receivers =
            LightmapReceivers::decode(ctx.input("receivers")?).map_err(|e| e.to_string())?;
        let settings =
            LightmapSettings::decode(ctx.input("lightmap")?).map_err(|e| e.to_string())?;
        let plan = plan(&scene, &receivers, &settings).map_err(|e| e.to_string())?;
        if plan.clamped > 0 {
            ctx.warn(format!(
                "{} instances wanted a rect larger than {} texels and were given less density",
                plan.clamped, settings.max_size
            ));
        }
        let tracer = Tracer::new(&scene, settings.max_bounces);
        let texels = ctx.par_map(&plan.texels, |(i, c)| {
            bake_texel(&tracer, &scene, &plan, &settings, *i, *c)
        });
        let baked = assemble(&plan, &settings, texels);
        let buried = baked
            .state
            .iter()
            .filter(|s| **s == TexelState::Buried)
            .count();
        if buried > 0 {
            ctx.warn(format!(
                "{buried} texels are buried in geometry with no lit neighbour; their light leaks"
            ));
        }
        Ok(baked.encode())
    }
}

/// Laid-out UVs from the cache or the step.
#[derive(Clone, Debug)]
pub struct LightmapUvCook {
    pub uvs: LightmapUvs,
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    pub verified: Option<bool>,
}

/// A baked atlas from the cache or the step.
#[derive(Clone, Debug)]
pub struct LightmapCook {
    pub lightmap: Lightmap,
    /// The atlas in the `MLMP` format, as the cache holds it.
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    pub verified: Option<bool>,
}

/// Lays out lightmap UVs and bakes lightmaps through the derived-data cache.
#[derive(Clone, Copy)]
pub struct LightmapBaker<'a> {
    /// The cook's step runner (`Cooker::step_runner`).
    pub runner: &'a StepRunner,
}

/// A mesh as the UV step reads it: positions and triangles, without UVs of its own.
fn uv_input(mesh: &LightmapMesh) -> Vec<u8> {
    LightmapMesh::new(mesh.positions.clone(), mesh.indices.clone()).encode()
}

impl LightmapBaker<'_> {
    /// `mesh`'s lightmap UVs laid out by the step (its own UVs are ignored).
    pub fn uvs(
        &self,
        mesh: &LightmapMesh,
        settings: &UvSettings,
    ) -> Result<LightmapUvCook, BakeError> {
        mesh.check()?;
        settings.check()?;
        let (mesh_bytes, settings_bytes) = (uv_input(mesh), settings.encode());
        let inputs = StepInputs::new()
            .with("mesh", &mesh_bytes)
            .with("uvs", &settings_bytes);
        let out = self.runner.run(&LightmapUvStep, &inputs)?;
        Ok(LightmapUvCook {
            uvs: LightmapUvs::decode(&out.bytes)?,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// `receivers` with every mesh that has no lightmap UVs given the step's.
    pub fn fill_uvs(
        &self,
        receivers: &LightmapReceivers,
        settings: &UvSettings,
    ) -> Result<LightmapReceivers, BakeError> {
        let mut out = receivers.clone();
        for mesh in &mut out.meshes {
            if mesh.uvs.is_none() {
                *mesh = self.uvs(mesh, settings)?.uvs.apply(mesh);
            }
        }
        Ok(out)
    }

    /// The atlas `scene`, `receivers` and `settings` name: from the cache when it holds it,
    /// baked otherwise.
    pub fn bake(
        &self,
        scene: &BakeScene,
        receivers: &LightmapReceivers,
        settings: &LightmapSettings,
    ) -> Result<LightmapCook, BakeError> {
        scene.check()?;
        receivers.check()?;
        settings.check()?;
        let (scene_bytes, receiver_bytes, settings_bytes) =
            (scene.encode(), receivers.encode(), settings.encode());
        let inputs = StepInputs::new()
            .with("scene", &scene_bytes)
            .with("receivers", &receiver_bytes)
            .with("lightmap", &settings_bytes);
        let out = self.runner.run(&LightmapBakeStep, &inputs)?;
        Ok(LightmapCook {
            lightmap: Lightmap::decode(&out.bytes)?,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// The key the atlas is cached under.
    pub fn key(
        &self,
        scene: &BakeScene,
        receivers: &LightmapReceivers,
        settings: &LightmapSettings,
    ) -> CacheKey {
        let (scene_bytes, receiver_bytes, settings_bytes) =
            (scene.encode(), receivers.encode(), settings.encode());
        self.runner.key(
            &LightmapBakeStep,
            &StepInputs::new()
                .with("scene", &scene_bytes)
                .with("receivers", &receiver_bytes)
                .with("lightmap", &settings_bytes),
        )
    }
}
