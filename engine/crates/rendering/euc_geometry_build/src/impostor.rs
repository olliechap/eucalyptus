//! The impostor baker (GEOM-05): a mesh and its materials in, an [`Impostor`] out.
//!
//! The baker draws the mesh once for every frame of the impostor's grid of directions
//! (`euc_geometry_format::impostor`), with its own rasteriser on the CPU: an orthographic view
//! of the mesh's bounding sphere, a depth buffer, and per sample the albedo, normal, depth,
//! roughness and metallic of the nearest surface. A texel is the mean of its covered samples
//! and its alpha the share of them that were covered.
//!
//! It runs wherever a cook runs: there is no GPU in it. It is also the same on every machine:
//! the arithmetic is `f32` and `f64` adds, multiplies, divides and square roots, each of which
//! IEEE 754 rounds one way, and nothing calls a maths library whose last digit differs between
//! platforms. The sRGB curve, the one place a power is needed, takes a fifth root by Newton's
//! method with a fixed count of steps.
//!
//! [`ImpostorBake::render_frame`] is a pure function of the bake and a frame's index, so a cook
//! step renders frames on any number of workers and [`ImpostorBake::assemble`] puts them
//! together in order: the bytes do not depend on the worker count.

use euc_geometry_format::impostor::{
    frame_basis, frame_direction, frame_px_for, level_count_for, Impostor, ImpostorLayout,
    ImpostorPlane, PlaneFormat, MAX_ATLAS_PX, MAX_FRAMES, MIN_FRAMES,
};
use euc_geometry_format::Sphere;

/// The version of the baker's output. Bump it whenever the same input gives other bytes, so
/// caches keyed on it miss.
pub const IMPOSTOR_BAKER_VERSION: u32 = 1;

/// The project setting that gives the view directions a side ([`ImpostorSettings::frames`]).
pub const IMPOSTOR_VIEWS_KEY: &str = "geo.build.imposter_views";
/// The project setting that gives the most texels a side of the atlas
/// ([`ImpostorSettings::atlas_px`]).
pub const IMPOSTOR_ATLAS_KEY: &str = "geo.build.imposter_atlas_px";

/// The largest texture a material may bring, in texels a side.
pub const MAX_BAKE_TEXTURE_PX: u32 = 16384;

/// A mesh to bake, as borrowed streams. Front faces wind counter-clockwise.
#[derive(Clone, Copy, Debug, Default)]
pub struct BakeMesh<'a> {
    pub positions: &'a [[f32; 3]],
    /// Empty (each triangle then uses its own flat normal), or one a vertex.
    pub normals: &'a [[f32; 3]],
    /// Empty, or one a vertex: `xyz` tangent and `w` bitangent sign. Normal maps need them.
    pub tangents: &'a [[f32; 4]],
    /// Empty, or one a vertex. Textures need them.
    pub uv0: &'a [[f32; 2]],
    /// A triangle list.
    pub indices: &'a [u32],
    /// What is drawn: ranges of `indices`, each with its material.
    pub sections: &'a [BakeSection],
}

/// One material's triangles: a range of [`BakeMesh::indices`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BakeSection {
    pub first_index: u32,
    pub index_count: u32,
    /// An index into the materials given to [`ImpostorBake::new`].
    pub material: u32,
}

/// A texture as 8-bit RGBA, row by row from the top-left texel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BakeTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Whether red, green and blue are sRGB (base colour) or linear (everything else).
    pub srgb: bool,
}

/// How a material's alpha is used.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BakeAlpha {
    /// Alpha is ignored.
    #[default]
    Opaque,
    /// A sample whose alpha is below the cutoff is not drawn.
    Mask(f32),
    /// Baked as a mask at one half: the baker draws with a depth buffer and has no order to
    /// blend in.
    Blend,
}

/// A metallic-roughness material, as far as an impostor carries one. Materials that share a
/// texture borrow the same [`BakeTexture`]; the baker filters it once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakeMaterial<'a> {
    /// A linear RGBA factor on the base colour texture.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// A scale on the normal map's `x` and `y`.
    pub normal_scale: f32,
    pub alpha: BakeAlpha,
    /// Whether back faces are drawn, with their normal turned to the viewer.
    pub double_sided: bool,
    pub base_color_texture: Option<&'a BakeTexture>,
    /// Roughness in green, metallic in blue.
    pub metallic_roughness_texture: Option<&'a BakeTexture>,
    /// A tangent-space normal map: `x` in red, `y` in green; `z` is rebuilt.
    pub normal_texture: Option<&'a BakeTexture>,
}

impl Default for BakeMaterial<'_> {
    fn default() -> Self {
        Self {
            base_color: [1.0; 4],
            metallic: 0.0,
            roughness: 1.0,
            normal_scale: 1.0,
            alpha: BakeAlpha::Opaque,
            double_sided: false,
            base_color_texture: None,
            metallic_roughness_texture: None,
            normal_texture: None,
        }
    }
}

/// How an impostor is baked. The defaults are those of the `geo.build.imposter_*` settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImpostorSettings {
    pub layout: ImpostorLayout,
    /// View directions a side (`geo.build.imposter_views`).
    pub frames: u16,
    /// The most texels a side of the atlas (`geo.build.imposter_atlas_px`). Frames are the
    /// largest multiple of 16 texels that fits.
    pub atlas_px: u32,
    /// Samples a side of a texel: 2 draws four samples a texel. 1 to 8.
    pub supersample: u8,
    /// How many texels past the silhouette carry the nearest covered texels' values. Empty
    /// texels further out carry the mean of the frame's covered texels.
    pub dilate_px: u8,
}

impl Default for ImpostorSettings {
    fn default() -> Self {
        Self {
            layout: ImpostorLayout::Hemisphere,
            frames: 12,
            atlas_px: 2048,
            supersample: 2,
            dilate_px: 8,
        }
    }
}

/// What a bake produced.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImpostorStats {
    /// Frames in the atlas.
    pub frames: u32,
    /// Texels a side of a frame at level 0.
    pub frame_px: u16,
    /// Texels a side of the atlas at level 0.
    pub atlas_px: u32,
    pub levels: u8,
    /// Triangles drawn into each frame.
    pub triangles: u32,
    /// The share of the atlas's texels the object covers.
    pub coverage: f32,
    /// Frames in which nothing was visible (a one-sided sheet seen from behind).
    pub empty_frames: u32,
}

/// Why an impostor was not baked.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImpostorBakeError {
    #[error("impostor bake: the mesh {0}")]
    Mesh(String),
    #[error("impostor bake: material {0} {1}")]
    Material(usize, String),
    #[error("impostor bake: {0}")]
    Settings(String),
    #[error("impostor bake: {0}")]
    Frames(String),
}

// --- Small vector helpers ---

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `v` at unit length, or `None` when it has none.
fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = dot(v, v).sqrt();
    (len > 1e-20 && len.is_finite()).then(|| [v[0] / len, v[1] / len, v[2] / len])
}

/// The weighted sum of three vertices' values.
fn mix3<const N: usize>(w: [f32; 3], a: [f32; N], b: [f32; N], c: [f32; N]) -> [f32; N] {
    std::array::from_fn(|i| w[0] * a[i] + w[1] * b[i] + w[2] * c[i])
}

// --- sRGB without a maths library ---

/// The fifth root of `x` in (0, 1], by Newton's method from 1: the steps fall to the root and
/// never pass it, and 48 are far more than `f64` needs.
fn fifth_root(x: f64) -> f64 {
    let mut y = 1.0f64;
    for _ in 0..48 {
        let y4 = y * y * y * y;
        y = (4.0 * y + x / y4) / 5.0;
    }
    y
}

/// The linear value of each 8-bit sRGB value.
fn srgb_table() -> [f32; 256] {
    std::array::from_fn(|i| {
        let s = i as f64 / 255.0;
        let linear = if s <= 0.040_45 {
            s / 12.92
        } else {
            // x^2.4 is x² times the fifth root of x².
            let x = (s + 0.055) / 1.055;
            let x2 = x * x;
            x2 * fifth_root(x2)
        };
        linear as f32
    })
}

/// The 8-bit sRGB value nearest to `linear`.
fn srgb_encode(table: &[f32; 256], linear: f32) -> u8 {
    let v = if linear.is_finite() {
        linear.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // The last entry at or below `v`.
    let below = table.partition_point(|entry| *entry <= v).max(1) - 1;
    if below == 255 {
        return 255;
    }
    if v - table[below] > table[below + 1] - v {
        (below + 1) as u8
    } else {
        below as u8
    }
}

fn unorm8(v: f32) -> u8 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (v * 255.0 + 0.5) as u8
}

// --- Textures ---

struct TextureLevel {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// A material texture with its mip chain down to one texel.
struct Texture<'a> {
    source: &'a BakeTexture,
    /// The levels below the source's own.
    mips: Vec<TextureLevel>,
}

impl<'a> Texture<'a> {
    fn new(source: &'a BakeTexture, table: &[f32; 256]) -> Self {
        let mut mips: Vec<TextureLevel> = Vec::new();
        loop {
            let (last_width, last_height, last_rgba) = match mips.last() {
                Some(l) => (l.width, l.height, &l.rgba[..]),
                None => (source.width, source.height, &source.rgba[..]),
            };
            if last_width <= 1 && last_height <= 1 {
                break;
            }
            let (width, height) = ((last_width / 2).max(1), (last_height / 2).max(1));
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let mut sum = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(last_width - 1);
                        let sy = (y * 2 + dy).min(last_height - 1);
                        let at = (sy as usize * last_width as usize + sx as usize) * 4;
                        let texel = decode_texel(&last_rgba[at..at + 4], source.srgb, table);
                        for (s, t) in sum.iter_mut().zip(texel) {
                            *s += t * 0.25;
                        }
                    }
                    if source.srgb {
                        rgba.extend(sum[..3].iter().map(|v| srgb_encode(table, *v)));
                    } else {
                        rgba.extend(sum[..3].iter().map(|v| unorm8(*v)));
                    }
                    rgba.push(unorm8(sum[3]));
                }
            }
            mips.push(TextureLevel {
                width,
                height,
                rgba,
            });
        }
        Self { source, mips }
    }

    fn level_count(&self) -> usize {
        1 + self.mips.len()
    }

    /// The size and texels of `level`.
    fn level(&self, level: usize) -> (u32, u32, &[u8]) {
        match level.checked_sub(1) {
            None => (self.source.width, self.source.height, &self.source.rgba),
            Some(mip) => {
                let l = &self.mips[mip];
                (l.width, l.height, &l.rgba)
            }
        }
    }

    /// The level whose texels are about the size of a sample, for a triangle that covers
    /// `uv_area` of the texture and `sample_area` samples.
    fn level_for(&self, uv_area: f64, sample_area: f64) -> usize {
        let mut texels_a_sample =
            uv_area * f64::from(self.source.width) * f64::from(self.source.height)
                / sample_area.max(1e-12);
        let mut level = 0;
        while texels_a_sample >= 4.0 && level + 1 < self.level_count() {
            texels_a_sample /= 4.0;
            level += 1;
        }
        level
    }

    /// A bilinear sample at `uv`, wrapping, as linear RGBA.
    fn sample(&self, level: usize, uv: [f32; 2], table: &[f32; 256]) -> [f32; 4] {
        let (width, height, rgba) = self.level(level);
        let axis = |coord: f32, size: u32| {
            let coord = if coord.is_finite() { coord } else { 0.0 };
            let at = (coord - coord.floor()) * size as f32 - 0.5;
            let low = at.floor();
            let size = size as i64;
            let wrap = |i: i64| i.rem_euclid(size) as u32;
            (wrap(low as i64), wrap(low as i64 + 1), at - low)
        };
        let (x0, x1, fx) = axis(uv[0], width);
        let (y0, y1, fy) = axis(uv[1], height);
        let texel = |x: u32, y: u32| {
            let at = (y as usize * width as usize + x as usize) * 4;
            decode_texel(&rgba[at..at + 4], self.source.srgb, table)
        };
        let (a, b, c, d) = (texel(x0, y0), texel(x1, y0), texel(x0, y1), texel(x1, y1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }
}

fn decode_texel(rgba: &[u8], srgb: bool, table: &[f32; 256]) -> [f32; 4] {
    let channel = |v: u8| {
        if srgb {
            table[usize::from(v)]
        } else {
            f32::from(v) / 255.0
        }
    };
    [
        channel(rgba[0]),
        channel(rgba[1]),
        channel(rgba[2]),
        f32::from(rgba[3]) / 255.0,
    ]
}

/// A material and where its textures are in the bake's list.
struct Material<'a> {
    source: BakeMaterial<'a>,
    base_color: Option<usize>,
    metallic_roughness: Option<usize>,
    normal: Option<usize>,
}

// --- Frames ---

/// One texel of a frame, before it is written as bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Texel {
    /// Linear base colour.
    albedo: [f32; 3],
    /// The share of the texel the object covers.
    alpha: f32,
    /// In the frame's basis.
    normal: [f32; 3],
    /// 0 at the far side of the bounding sphere, 1 at the near side.
    depth: f32,
    roughness: f32,
    metallic: f32,
}

/// One view of the object: what [`ImpostorBake::render_frame`] draws.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedFrame {
    px: u16,
    texels: Vec<Texel>,
}

impl BakedFrame {
    /// Texels a side.
    pub fn px(&self) -> u16 {
        self.px
    }

    fn at(&self, x: u16, y: u16) -> &Texel {
        &self.texels[usize::from(y) * usize::from(self.px) + usize::from(x)]
    }

    /// The share of texel `(x, y)` the object covers; `x` runs right and `y` down.
    pub fn alpha(&self, x: u16, y: u16) -> f32 {
        self.at(x, y).alpha
    }

    /// The linear base colour at `(x, y)`.
    pub fn albedo(&self, x: u16, y: u16) -> [f32; 3] {
        self.at(x, y).albedo
    }

    /// The normal at `(x, y)` in the frame's basis: `z` towards the viewer.
    pub fn normal(&self, x: u16, y: u16) -> [f32; 3] {
        self.at(x, y).normal
    }

    /// The depth at `(x, y)`: 0.5 at the plane through the bounding sphere's centre, 1 at the
    /// sphere's near side.
    pub fn depth(&self, x: u16, y: u16) -> f32 {
        self.at(x, y).depth
    }

    pub fn roughness(&self, x: u16, y: u16) -> f32 {
        self.at(x, y).roughness
    }

    pub fn metallic(&self, x: u16, y: u16) -> f32 {
        self.at(x, y).metallic
    }

    /// The share of the frame's texels the object touches.
    pub fn coverage(&self) -> f32 {
        let covered = self.texels.iter().filter(|t| t.alpha > 0.0).count();
        covered as f32 / self.texels.len().max(1) as f32
    }

    /// The frame at half the size: each texel the mean of four, weighted by their coverage.
    fn halved(&self) -> BakedFrame {
        let px = self.px / 2;
        let mut texels = Vec::with_capacity(usize::from(px) * usize::from(px));
        for y in 0..px {
            for x in 0..px {
                let mut out = Texel::default();
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let t = self.at(x * 2 + dx, y * 2 + dy);
                    let w = t.alpha;
                    out.alpha += w;
                    for i in 0..3 {
                        out.albedo[i] += t.albedo[i] * w;
                        out.normal[i] += t.normal[i] * w;
                    }
                    out.depth += t.depth * w;
                    out.roughness += t.roughness * w;
                    out.metallic += t.metallic * w;
                }
                if out.alpha > 0.0 {
                    let w = out.alpha;
                    out.albedo = out.albedo.map(|v| v / w);
                    out.normal = unit(out.normal).unwrap_or([0.0, 0.0, 1.0]);
                    out.depth /= w;
                    out.roughness /= w;
                    out.metallic /= w;
                }
                out.alpha *= 0.25;
                texels.push(out);
            }
        }
        BakedFrame { px, texels }
    }

    /// The frame with every empty texel within `reach` texels of a covered one given the mean
    /// of its covered neighbours, ring by ring, and the rest the mean of every covered texel.
    /// Alpha is left alone, and a frame with nothing in it stays empty.
    fn dilated(&self, reach: u8) -> BakedFrame {
        let px = usize::from(self.px);
        let mut texels = self.texels.clone();
        let mut filled: Vec<bool> = texels.iter().map(|t| t.alpha > 0.0).collect();
        for _ in 0..usize::from(reach).min(px) {
            let before = filled.clone();
            let mut any = false;
            for y in 0..px {
                for x in 0..px {
                    let at = y * px + x;
                    if before[at] {
                        continue;
                    }
                    let mut sum = Texel::default();
                    let mut count = 0.0f32;
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                            if nx < 0 || ny < 0 || nx >= px as i32 || ny >= px as i32 {
                                continue;
                            }
                            let n = ny as usize * px + nx as usize;
                            if !before[n] {
                                continue;
                            }
                            let t = &texels[n];
                            for i in 0..3 {
                                sum.albedo[i] += t.albedo[i];
                                sum.normal[i] += t.normal[i];
                            }
                            sum.depth += t.depth;
                            sum.roughness += t.roughness;
                            sum.metallic += t.metallic;
                            count += 1.0;
                        }
                    }
                    if count == 0.0 {
                        continue;
                    }
                    texels[at] = Texel {
                        albedo: sum.albedo.map(|v| v / count),
                        alpha: 0.0,
                        normal: unit(sum.normal).unwrap_or([0.0, 0.0, 1.0]),
                        depth: sum.depth / count,
                        roughness: sum.roughness / count,
                        metallic: sum.metallic / count,
                    };
                    filled[at] = true;
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
        // What the rings did not reach takes the mean of the covered texels: nothing shows
        // it, and a block of it next to the rings compresses without a jump to black.
        if filled.iter().any(|f| !*f) && filled.iter().any(|f| *f) {
            let mut sum = Texel::default();
            let mut count = 0.0f32;
            for t in self.texels.iter().filter(|t| t.alpha > 0.0) {
                for i in 0..3 {
                    sum.albedo[i] += t.albedo[i];
                    sum.normal[i] += t.normal[i];
                }
                sum.depth += t.depth;
                sum.roughness += t.roughness;
                sum.metallic += t.metallic;
                count += 1.0;
            }
            let mean = Texel {
                albedo: sum.albedo.map(|v| v / count),
                alpha: 0.0,
                normal: unit(sum.normal).unwrap_or([0.0, 0.0, 1.0]),
                depth: sum.depth / count,
                roughness: sum.roughness / count,
                metallic: sum.metallic / count,
            };
            for (texel, filled) in texels.iter_mut().zip(&filled) {
                if !*filled {
                    *texel = mean;
                }
            }
        }
        BakedFrame {
            px: self.px,
            texels,
        }
    }
}

/// One sample of the frame being drawn.
#[derive(Clone, Copy, Default)]
struct Sample {
    albedo: [f32; 3],
    normal: [f32; 3],
    depth: f32,
    roughness: f32,
    metallic: f32,
}

/// The bytes a bake of `settings` holds at its peak, for a mesh of `vertices` with `workers`
/// drawing frames at once (GEOM-20): every frame's `f32` texels at level 0 and the next level
/// down, the three atlases at every level, and per worker a frame's samples and depths, its
/// projected vertices and its texels. A step reserves it through the cook's memory gate before
/// baking. 0 for settings [`ImpostorBake::new`] refuses.
pub fn bake_memory_estimate(settings: &ImpostorSettings, vertices: usize, workers: usize) -> u64 {
    let Ok(frame_px) = check_settings(settings) else {
        return 0;
    };
    let px = u64::from(frame_px);
    let side = u64::from(settings.frames);
    let texel = size_of::<Texel>() as u64;
    let frame_texels = px * px;
    // Level 0's frames and the halved ones made from them: a third more at most.
    let frames = side * side * frame_texels * texel * 4 / 3;
    let atlas = side * px;
    let atlases = 3 * 4 * atlas * atlas * 4 / 3;
    let samples_px = px * u64::from(settings.supersample);
    let sample = (size_of::<Sample>() + size_of::<f32>()) as u64;
    let per_worker = samples_px * samples_px * sample
        + vertices as u64 * size_of::<[f64; 3]>() as u64
        + 2 * frame_texels * texel;
    frames + atlases + workers.max(1) as u64 * per_worker
}

/// A checked mesh, its materials and settings, ready to draw frames.
pub struct ImpostorBake<'a> {
    mesh: BakeMesh<'a>,
    materials: Vec<Material<'a>>,
    /// Every texture the materials use, each once.
    textures: Vec<Texture<'a>>,
    settings: ImpostorSettings,
    frame_px: u16,
    levels: u8,
    bounds: Sphere,
    triangles: u32,
    table: [f32; 256],
}

impl<'a> ImpostorBake<'a> {
    /// Checks the mesh, the materials and the settings, and builds the textures' mip chains.
    pub fn new(
        mesh: &BakeMesh<'a>,
        materials: &[BakeMaterial<'a>],
        settings: &ImpostorSettings,
    ) -> Result<Self, ImpostorBakeError> {
        let frame_px = check_settings(settings)?;
        let triangles = check_mesh(mesh, materials.len())?;
        for (index, material) in materials.iter().enumerate() {
            check_material(index, material)?;
        }
        let bounds = bounds_of(mesh.positions, frame_px)?;
        let table = srgb_table();
        let mut textures: Vec<Texture<'a>> = Vec::new();
        let mut index_of = |texture: Option<&'a BakeTexture>| {
            let texture = texture?;
            let found = textures
                .iter()
                .position(|t| std::ptr::eq(t.source, texture));
            Some(found.unwrap_or_else(|| {
                textures.push(Texture::new(texture, &table));
                textures.len() - 1
            }))
        };
        let materials = materials
            .iter()
            .map(|source| Material {
                source: *source,
                base_color: index_of(source.base_color_texture),
                metallic_roughness: index_of(source.metallic_roughness_texture),
                normal: index_of(source.normal_texture),
            })
            .collect();
        Ok(Self {
            mesh: *mesh,
            materials,
            textures,
            settings: *settings,
            frame_px,
            levels: level_count_for(frame_px),
            bounds,
            triangles,
            table,
        })
    }

    /// Frames in the atlas: `frames` squared.
    pub fn frame_count(&self) -> u32 {
        u32::from(self.settings.frames) * u32::from(self.settings.frames)
    }

    /// Texels a side of a frame.
    pub fn frame_px(&self) -> u16 {
        self.frame_px
    }

    /// The sphere every frame shows: the mesh's, with a texel's margin.
    pub fn bounds(&self) -> Sphere {
        self.bounds
    }

    /// Draws frame `index` (`y * frames + x`). A pure function of the bake and the index.
    pub fn render_frame(&self, index: u32) -> BakedFrame {
        let frames = u32::from(self.settings.frames);
        let (x, y) = ((index % frames) as u16, (index / frames % frames) as u16);
        let direction = frame_direction(self.settings.layout, self.settings.frames, x, y);
        self.render_view(direction, self.frame_px)
    }

    /// Draws the object as seen from `direction` (from its centre towards the viewer) into a
    /// frame of `px` texels a side: what a frame of the atlas would hold for that direction.
    pub fn render_view(&self, direction: [f32; 3], px: u16) -> BakedFrame {
        let px = px.max(1);
        let ss = usize::from(self.settings.supersample);
        let size = usize::from(px) * ss;
        let [right, up, forward] = frame_basis(direction);
        let radius = f64::from(self.bounds.radius);
        let half = size as f64 * 0.5;
        // Every vertex in sample coordinates (x right, y down) with z from -1 to 1 towards the
        // viewer. x and y are snapped to 1/256 of a sample, which makes every edge function
        // below exact: a sample on an edge two triangles share is on it for both, and goes to
        // exactly one of them.
        let projected: Vec<[f64; 3]> = self
            .mesh
            .positions
            .iter()
            .map(|p| {
                let rel = sub(*p, self.bounds.center);
                [
                    snap(half + f64::from(dot(rel, right)) / radius * half),
                    snap(half - f64::from(dot(rel, up)) / radius * half),
                    f64::from(dot(rel, forward)) / radius,
                ]
            })
            .collect();
        let mut depth = vec![f32::NEG_INFINITY; size * size];
        let mut samples = vec![Sample::default(); size * size];
        let view = View {
            right,
            up,
            forward,
            size,
        };
        for section in self.mesh.sections {
            let material = &self.materials[section.material as usize];
            let first = section.first_index as usize;
            let range = &self.mesh.indices[first..first + section.index_count as usize];
            for triangle in range.as_chunks::<3>().0 {
                self.draw_triangle(
                    *triangle,
                    material,
                    &projected,
                    &view,
                    &mut depth,
                    &mut samples,
                );
            }
        }
        // Resolve: a texel is the mean of its covered samples.
        let total = (ss * ss) as f32;
        let mut texels = Vec::with_capacity(usize::from(px) * usize::from(px));
        for y in 0..usize::from(px) {
            for x in 0..usize::from(px) {
                let mut out = Texel::default();
                let mut covered = 0.0f32;
                for sy in 0..ss {
                    for sx in 0..ss {
                        let at = (y * ss + sy) * size + x * ss + sx;
                        if depth[at] == f32::NEG_INFINITY {
                            continue;
                        }
                        let s = &samples[at];
                        for i in 0..3 {
                            out.albedo[i] += s.albedo[i];
                            out.normal[i] += s.normal[i];
                        }
                        out.depth += s.depth;
                        out.roughness += s.roughness;
                        out.metallic += s.metallic;
                        covered += 1.0;
                    }
                }
                if covered > 0.0 {
                    out.albedo = out.albedo.map(|v| v / covered);
                    out.normal = unit(out.normal).unwrap_or([0.0, 0.0, 1.0]);
                    out.depth /= covered;
                    out.roughness /= covered;
                    out.metallic /= covered;
                    out.alpha = covered / total;
                }
                texels.push(out);
            }
        }
        BakedFrame { px, texels }
    }

    fn draw_triangle(
        &self,
        triangle: [u32; 3],
        material: &Material<'_>,
        projected: &[[f64; 3]],
        view: &View,
        depth: &mut [f32],
        samples: &mut [Sample],
    ) {
        let mut ids = triangle.map(|i| i as usize);
        let edge = |a: [f64; 3], b: [f64; 3], p: [f64; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let corner = |i: usize| projected[ids[i]];
        let area = edge(corner(0), corner(1), [corner(2)[0], corner(2)[1]]);
        if area == 0.0 || !area.is_finite() {
            return;
        }
        // The picture's y runs down, so a front face (counter-clockwise seen from the viewer)
        // has a negative area here.
        let back = area > 0.0;
        if back && !material.source.double_sided {
            return;
        }
        if area < 0.0 {
            ids.swap(1, 2);
        }
        let area = area.abs();
        let [a, b, c] = ids.map(|i| projected[i]);
        let low = |v: [f64; 3], axis: usize| v[axis];
        let min_x = low(a, 0).min(low(b, 0)).min(low(c, 0));
        let max_x = low(a, 0).max(low(b, 0)).max(low(c, 0));
        let min_y = low(a, 1).min(low(b, 1)).min(low(c, 1));
        let max_y = low(a, 1).max(low(b, 1)).max(low(c, 1));
        let limit = view.size as f64;
        if max_x < 0.0 || max_y < 0.0 || min_x > limit || min_y > limit {
            return;
        }
        // Sample centres are at half-integers.
        let first = |v: f64| (v - 0.5).ceil().max(0.0) as usize;
        let last = |v: f64| ((v - 0.5).floor().min(limit - 1.0)) as i64;
        let (x0, y0) = (first(min_x), first(min_y));
        let (x1, y1) = (last(max_x), last(max_y));
        if x1 < x0 as i64 || y1 < y0 as i64 {
            return;
        }
        // A sample exactly on an edge belongs to one of the two triangles that share it.
        let owns = |from: [f64; 3], to: [f64; 3]| {
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            dy > 0.0 || (dy == 0.0 && dx < 0.0)
        };
        let owned = [owns(b, c), owns(c, a), owns(a, b)];

        let mesh = &self.mesh;
        let position = |i: usize| mesh.positions[ids[i]];
        let face_normal = {
            let n = cross(sub(position(1), position(0)), sub(position(2), position(0)));
            // Turned to the viewer, whichever way the triangle winds.
            let n = unit(n).unwrap_or(view.forward);
            if dot(n, view.forward) < 0.0 {
                [-n[0], -n[1], -n[2]]
            } else {
                n
            }
        };
        let has_uv = !mesh.uv0.is_empty();
        let uv = |i: usize| if has_uv { mesh.uv0[ids[i]] } else { [0.0; 2] };
        let uv_area = {
            let (p, q, r) = (uv(0), uv(1), uv(2));
            let twice = f64::from(q[0] - p[0]) * f64::from(r[1] - p[1])
                - f64::from(q[1] - p[1]) * f64::from(r[0] - p[0]);
            twice.abs() * 0.5
        };
        let sample_area = area * 0.5;
        let level = |texture: Option<usize>| {
            pick_level(
                texture.map(|i| &self.textures[i]),
                has_uv,
                uv_area,
                sample_area,
            )
        };
        let base_texture = level(material.base_color);
        let surface_texture = level(material.metallic_roughness);
        let normal_texture = level(material.normal).filter(|_| !mesh.tangents.is_empty());
        let source = &material.source;

        for y in y0..=y1 as usize {
            for x in x0..=x1 as usize {
                let p = [x as f64 + 0.5, y as f64 + 0.5];
                let w = [edge(b, c, p), edge(c, a, p), edge(a, b, p)];
                let inside = (0..3).all(|i| w[i] > 0.0 || (w[i] == 0.0 && owned[i]));
                if !inside {
                    continue;
                }
                let bary = [
                    (w[0] / area) as f32,
                    (w[1] / area) as f32,
                    (w[2] / area) as f32,
                ];
                let z = (w[0] * a[2] + w[1] * b[2] + w[2] * c[2]) / area;
                let z = z as f32;
                let at = y * view.size + x;
                if z <= depth[at] {
                    continue;
                }
                let st = mix3(bary, uv(0), uv(1), uv(2));
                let mut base = source.base_color;
                if let Some((texture, level)) = base_texture {
                    let texel = texture.sample(level, st, &self.table);
                    for (b, t) in base.iter_mut().zip(texel) {
                        *b *= t;
                    }
                }
                let cut = match source.alpha {
                    BakeAlpha::Opaque => None,
                    BakeAlpha::Mask(cutoff) => Some(cutoff),
                    BakeAlpha::Blend => Some(0.5),
                };
                if cut.is_some_and(|cutoff| base[3] < cutoff) {
                    continue;
                }
                let mut normal = if mesh.normals.is_empty() {
                    face_normal
                } else {
                    let n = mix3(
                        bary,
                        mesh.normals[ids[0]],
                        mesh.normals[ids[1]],
                        mesh.normals[ids[2]],
                    );
                    match unit(n) {
                        Some(n) if back => [-n[0], -n[1], -n[2]],
                        Some(n) => n,
                        None => face_normal,
                    }
                };
                if let Some((texture, level)) = normal_texture {
                    let tangent = mix3(
                        bary,
                        mesh.tangents[ids[0]],
                        mesh.tangents[ids[1]],
                        mesh.tangents[ids[2]],
                    );
                    let t = [tangent[0], tangent[1], tangent[2]];
                    let along = dot(normal, t);
                    let t = unit([
                        t[0] - normal[0] * along,
                        t[1] - normal[1] * along,
                        t[2] - normal[2] * along,
                    ]);
                    if let Some(t) = t {
                        let sign = if tangent[3] < 0.0 { -1.0 } else { 1.0 };
                        let bitangent = cross(normal, t).map(|v| v * sign);
                        let texel = texture.sample(level, st, &self.table);
                        let (tx, ty) = (texel[0] * 2.0 - 1.0, texel[1] * 2.0 - 1.0);
                        let tz = (1.0 - tx * tx - ty * ty).max(0.0).sqrt();
                        let (tx, ty) = (tx * source.normal_scale, ty * source.normal_scale);
                        let mapped = [
                            t[0] * tx + bitangent[0] * ty + normal[0] * tz,
                            t[1] * tx + bitangent[1] * ty + normal[1] * tz,
                            t[2] * tx + bitangent[2] * ty + normal[2] * tz,
                        ];
                        normal = unit(mapped).unwrap_or(normal);
                    }
                }
                // Into the frame's basis; a normal that leans away from the viewer is laid
                // flat, so z can be rebuilt from x and y.
                let mut local = [
                    dot(normal, view.right),
                    dot(normal, view.up),
                    dot(normal, view.forward).max(0.0),
                ];
                local = unit(local).unwrap_or([0.0, 0.0, 1.0]);
                let (mut roughness, mut metallic) = (source.roughness, source.metallic);
                if let Some((texture, level)) = surface_texture {
                    let texel = texture.sample(level, st, &self.table);
                    roughness *= texel[1];
                    metallic *= texel[2];
                }
                depth[at] = z;
                samples[at] = Sample {
                    albedo: [
                        base[0].clamp(0.0, 1.0),
                        base[1].clamp(0.0, 1.0),
                        base[2].clamp(0.0, 1.0),
                    ],
                    normal: local,
                    depth: (0.5 + z * 0.5).clamp(0.0, 1.0),
                    roughness: roughness.clamp(0.0, 1.0),
                    metallic: metallic.clamp(0.0, 1.0),
                };
            }
        }
    }

    /// Puts the frames, in index order, into the three atlases at every level.
    pub fn assemble(
        &self,
        frames: Vec<BakedFrame>,
    ) -> Result<(Impostor, ImpostorStats), ImpostorBakeError> {
        let count = self.frame_count() as usize;
        if frames.len() != count {
            return Err(ImpostorBakeError::Frames(format!(
                "{} frames given and the atlas has {count}",
                frames.len()
            )));
        }
        if let Some(frame) = frames.iter().find(|f| f.px != self.frame_px) {
            return Err(ImpostorBakeError::Frames(format!(
                "a frame of {} texels in an atlas of {}-texel frames",
                frame.px, self.frame_px
            )));
        }
        let side = usize::from(self.settings.frames);
        let covered: usize = frames
            .iter()
            .map(|f| f.texels.iter().filter(|t| t.alpha > 0.0).count())
            .sum();
        let empty_frames = frames
            .iter()
            .filter(|f| f.texels.iter().all(|t| t.alpha == 0.0))
            .count();
        let mut planes: [Vec<Vec<u8>>; 3] = Default::default();
        let mut level_frames = frames;
        for level in 0..usize::from(self.levels) {
            if level > 0 {
                level_frames = level_frames.iter().map(BakedFrame::halved).collect();
            }
            let px = usize::from(self.frame_px) >> level;
            let atlas = side * px;
            let mut bytes = [
                vec![0u8; atlas * atlas * 4],
                vec![0u8; atlas * atlas * 4],
                vec![0u8; atlas * atlas * 4],
            ];
            for (index, frame) in level_frames.iter().enumerate() {
                let frame = frame.dilated(self.settings.dilate_px);
                let (fx, fy) = (index % side * px, index / side * px);
                for y in 0..px {
                    for x in 0..px {
                        let t = &frame.texels[y * px + x];
                        let at = ((fy + y) * atlas + fx + x) * 4;
                        let normal = if t.normal == [0.0; 3] {
                            [0.0, 0.0, 1.0]
                        } else {
                            t.normal
                        };
                        bytes[0][at..at + 4].copy_from_slice(&[
                            srgb_encode(&self.table, t.albedo[0]),
                            srgb_encode(&self.table, t.albedo[1]),
                            srgb_encode(&self.table, t.albedo[2]),
                            unorm8(t.alpha),
                        ]);
                        bytes[1][at..at + 4].copy_from_slice(&[
                            unorm8(normal[0] * 0.5 + 0.5),
                            unorm8(normal[1] * 0.5 + 0.5),
                            unorm8(normal[2] * 0.5 + 0.5),
                            255,
                        ]);
                        bytes[2][at..at + 4].copy_from_slice(&[
                            unorm8(t.depth),
                            unorm8(t.roughness),
                            unorm8(t.metallic),
                            255,
                        ]);
                    }
                }
            }
            for (plane, level) in planes.iter_mut().zip(bytes) {
                plane.push(level);
            }
        }
        let [albedo, normal, surface] = planes.map(|levels| ImpostorPlane {
            format: PlaneFormat::Rgba8,
            levels,
        });
        let impostor = Impostor {
            layout: self.settings.layout,
            frames: self.settings.frames,
            frame_px: self.frame_px,
            bounds: self.bounds,
            albedo,
            normal,
            surface,
        };
        impostor
            .validate()
            .map_err(|e| ImpostorBakeError::Frames(e.to_string()))?;
        let atlas_px = impostor.atlas_px(0);
        let stats = ImpostorStats {
            frames: count as u32,
            frame_px: self.frame_px,
            atlas_px,
            levels: self.levels,
            triangles: self.triangles,
            coverage: covered as f32 / (atlas_px as f32 * atlas_px as f32),
            empty_frames: empty_frames as u32,
        };
        Ok((impostor, stats))
    }
}

/// A texture and the level a triangle samples it at, when the mesh has uvs.
fn pick_level<'t>(
    texture: Option<&'t Texture<'_>>,
    has_uv: bool,
    uv_area: f64,
    sample_area: f64,
) -> Option<(&'t Texture<'t>, usize)> {
    let texture = texture.filter(|_| has_uv)?;
    Some((texture, texture.level_for(uv_area, sample_area)))
}

/// `v` at the nearest 1/256.
fn snap(v: f64) -> f64 {
    (v * 256.0).round() / 256.0
}

struct View {
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
    /// Samples a side.
    size: usize,
}

/// Bakes an impostor on one thread. A cook step renders the frames through its own parallel
/// map instead ([`ImpostorBake`]); the bytes are the same.
pub fn bake_impostor(
    mesh: &BakeMesh<'_>,
    materials: &[BakeMaterial<'_>],
    settings: &ImpostorSettings,
) -> Result<(Impostor, ImpostorStats), ImpostorBakeError> {
    let bake = ImpostorBake::new(mesh, materials, settings)?;
    let frames = (0..bake.frame_count())
        .map(|index| bake.render_frame(index))
        .collect();
    bake.assemble(frames)
}

fn check_settings(settings: &ImpostorSettings) -> Result<u16, ImpostorBakeError> {
    let fail = |why: String| Err(ImpostorBakeError::Settings(why));
    if !(MIN_FRAMES..=MAX_FRAMES).contains(&settings.frames) {
        return fail(format!(
            "{} views a side, outside {MIN_FRAMES} to {MAX_FRAMES}",
            settings.frames
        ));
    }
    if !(1..=8).contains(&settings.supersample) {
        return fail(format!(
            "{} samples a side of a texel, outside 1 to 8",
            settings.supersample
        ));
    }
    let frame_px = frame_px_for(settings.atlas_px.min(MAX_ATLAS_PX), settings.frames);
    if frame_px == 0 {
        return fail(format!(
            "an atlas of {} texels is too small for {} views a side: a frame is at least 16",
            settings.atlas_px, settings.frames
        ));
    }
    Ok(frame_px)
}

/// Checks the mesh's streams and sections, and returns its triangle count.
fn check_mesh(mesh: &BakeMesh<'_>, materials: usize) -> Result<u32, ImpostorBakeError> {
    let fail = |why: String| Err(ImpostorBakeError::Mesh(why));
    let vertices = mesh.positions.len();
    if vertices == 0 {
        return fail("has no vertices".into());
    }
    if u32::try_from(vertices).is_err() {
        return fail("has more than 2^32 vertices".into());
    }
    for (name, len) in [
        ("normals", mesh.normals.len()),
        ("tangents", mesh.tangents.len()),
        ("uvs", mesh.uv0.len()),
    ] {
        if len != 0 && len != vertices {
            return fail(format!("has {len} {name} for {vertices} vertices"));
        }
    }
    let finite = mesh.positions.iter().flatten().all(|v| v.is_finite())
        && mesh.normals.iter().flatten().all(|v| v.is_finite())
        && mesh.tangents.iter().flatten().all(|v| v.is_finite())
        && mesh.uv0.iter().flatten().all(|v| v.is_finite());
    if !finite {
        return fail("has a value that is not finite".into());
    }
    if mesh.indices.iter().any(|i| *i as usize >= vertices) {
        return fail("has an index past its vertices".into());
    }
    let mut triangles = 0u64;
    for (index, section) in mesh.sections.iter().enumerate() {
        let end = u64::from(section.first_index) + u64::from(section.index_count);
        if end > mesh.indices.len() as u64 || section.index_count % 3 != 0 {
            return fail(format!(
                "section {index} is not whole triangles inside the index list"
            ));
        }
        if section.material as usize >= materials {
            return fail(format!(
                "section {index} names material {} of {materials}",
                section.material
            ));
        }
        triangles += u64::from(section.index_count) / 3;
    }
    if triangles == 0 {
        return fail("has no triangles to draw".into());
    }
    u32::try_from(triangles).or_else(|_| fail("has more than 2^32 triangles".into()))
}

fn check_material(index: usize, material: &BakeMaterial<'_>) -> Result<(), ImpostorBakeError> {
    let fail = |why: String| Err(ImpostorBakeError::Material(index, why));
    let cutoff = match material.alpha {
        BakeAlpha::Mask(cutoff) => cutoff,
        _ => 0.0,
    };
    let factors = material
        .base_color
        .iter()
        .chain([
            &material.metallic,
            &material.roughness,
            &material.normal_scale,
            &cutoff,
        ])
        .all(|v| v.is_finite());
    if !factors {
        return fail("has a factor that is not finite".into());
    }
    for (name, texture) in [
        ("base colour", &material.base_color_texture),
        ("metallic-roughness", &material.metallic_roughness_texture),
        ("normal", &material.normal_texture),
    ] {
        let Some(texture) = texture else {
            continue;
        };
        let (w, h) = (texture.width, texture.height);
        if w == 0 || h == 0 || w > MAX_BAKE_TEXTURE_PX || h > MAX_BAKE_TEXTURE_PX {
            return fail(format!(
                "has a {name} texture of {w}x{h}, outside 1 to {MAX_BAKE_TEXTURE_PX}"
            ));
        }
        if texture.rgba.len() as u64 != u64::from(w) * u64::from(h) * 4 {
            return fail(format!(
                "has a {name} texture of {w}x{h} with {} bytes",
                texture.rgba.len()
            ));
        }
    }
    Ok(())
}

/// The sphere around the mesh's box that holds every vertex, with a texel's margin so the
/// silhouette never touches a frame's edge.
fn bounds_of(positions: &[[f32; 3]], frame_px: u16) -> Result<Sphere, ImpostorBakeError> {
    let mut min = positions[0];
    let mut max = positions[0];
    for p in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    let center = [
        min[0] + (max[0] - min[0]) * 0.5,
        min[1] + (max[1] - min[1]) * 0.5,
        min[2] + (max[2] - min[2]) * 0.5,
    ];
    let mut squared = 0.0f32;
    for p in positions {
        let d = sub(*p, center);
        squared = squared.max(dot(d, d));
    }
    let radius = squared.sqrt() * (1.0 + 2.0 / f32::from(frame_px));
    if !(radius > 0.0 && radius.is_finite() && center.iter().all(|v| v.is_finite())) {
        return Err(ImpostorBakeError::Mesh(
            "has no size: every vertex is at one point, or it is too large to measure".into(),
        ));
    }
    Ok(Sphere { center, radius })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_estimate_follows_the_atlas() {
        // The settings cap: an 8192 atlas of 12 views a side, 672-texel frames. Its f32 frames
        // alone are about 2.6 GB, as the GEOM-05 ruling measured.
        let cap = ImpostorSettings {
            atlas_px: 8192,
            ..ImpostorSettings::default()
        };
        let frames = 144 * 672 * 672 * size_of::<Texel>() as u64;
        let one = bake_memory_estimate(&cap, 10_000, 1);
        assert!(one >= frames && one < 2 * frames, "{one}");
        assert!(one > 2_600_000_000);
        // More workers, more sample buffers.
        let eight = bake_memory_estimate(&cap, 10_000, 8);
        let samples = 672u64 * 2 * 672 * 2 * (size_of::<Sample>() + 4) as u64;
        assert!(eight - one >= 7 * samples);
        // The default 2048 atlas is a sixteenth of it, give or take a frame's rounding.
        let default = bake_memory_estimate(&ImpostorSettings::default(), 10_000, 1);
        assert!(default * 12 < one && default * 20 > one, "{default} {one}");
        // Settings the baker refuses hold nothing.
        let refused = ImpostorSettings {
            supersample: 0,
            ..ImpostorSettings::default()
        };
        assert_eq!(bake_memory_estimate(&refused, 10, 1), 0);
    }

    #[test]
    fn the_srgb_curve_matches_the_standard_and_round_trips() {
        let table = srgb_table();
        assert_eq!(table[0], 0.0);
        assert_eq!(table[255], 1.0);
        // Published values of the sRGB transfer function.
        for (value, linear) in [(1u8, 0.000_303_527), (128, 0.215_860_5), (188, 0.502_886_5)] {
            assert!(
                (table[usize::from(value)] - linear).abs() < 2e-6,
                "{value}: {}",
                table[usize::from(value)]
            );
        }
        assert!(table.windows(2).all(|w| w[0] < w[1]));
        for value in 0..=255u8 {
            assert_eq!(srgb_encode(&table, table[usize::from(value)]), value);
        }
        assert_eq!(srgb_encode(&table, -1.0), 0);
        assert_eq!(srgb_encode(&table, 2.0), 255);
        assert_eq!(srgb_encode(&table, f32::NAN), 0);
        // The fifth root is exact to the last few bits.
        for x in [1.0f64, 0.5, 0.008, 1e-6] {
            let root = fifth_root(x);
            assert!((root.powi(5) - x).abs() <= x * 1e-14, "{x}: {root}");
        }
    }

    #[test]
    fn a_texture_filters_down_to_one_texel_and_wraps() {
        let table = srgb_table();
        // 4x2: left half white, right half black, linear.
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 255 } else { 0 };
                rgba.extend([v, v, v, 255]);
            }
        }
        let source = BakeTexture {
            width: 4,
            height: 2,
            rgba,
            srgb: false,
        };
        let texture = Texture::new(&source, &table);
        assert_eq!(texture.level_count(), 3);
        assert_eq!((texture.level(1).0, texture.level(1).1), (2, 1));
        assert_eq!(texture.level(1).2, &[255, 255, 255, 255, 0, 0, 0, 255]);
        assert_eq!(texture.level(2).2, &[128, 128, 128, 255]);
        // A texel's centre gives the texel; halfway between two gives their mean; past the
        // edge wraps to the other side.
        assert_eq!(texture.sample(0, [0.125, 0.25], &table)[0], 1.0);
        assert!((texture.sample(0, [0.5, 0.25], &table)[0] - 0.5).abs() < 1e-6);
        assert!((texture.sample(0, [0.0, 0.25], &table)[0] - 0.5).abs() < 1e-6);
        assert_eq!(texture.sample(0, [1.125, -0.75], &table)[0], 1.0);
        // The level follows the texel density: 8 texels over 2 samples is one level down.
        assert_eq!(texture.level_for(1.0, 8.0), 0);
        assert_eq!(texture.level_for(1.0, 2.0), 1);
        assert_eq!(texture.level_for(1.0, 0.01), 2);
    }
}
