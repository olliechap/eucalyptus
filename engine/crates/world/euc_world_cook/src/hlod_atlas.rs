//! The HLOD material atlas bake (WPART-16): a proxy with a mesh can carry four textures baked on
//! the CPU from what it was built from, so it is drawn with one material of its own.
//!
//! The proxy's simplified mesh is cut into charts and packed into a square of
//! [`crate::HlodSettings::atlas_px`] texels with geometry's chart layout
//! ([`euc_geometry_build::charts`]), lightmaps' layout. Each texel inside a proxy triangle is
//! then looked for on what the proxy stands for (the *bake set*: the merged triangles before
//! simplification, each with the sampler it is drawn with): the nearest hit along the texel's
//! normal either way within a search distance, else the nearest point within it, else it is
//! unmatched and counted. An object's triangle samples its material (`MaterialIr`: base colour,
//! metallic-roughness, occlusion and emission, each factor times its texture, through
//! geometry's CPU sampler at the mip of the texel's footprint); a child proxy's triangle samples
//! the child's own atlas, so a parent never reads a child's materials. Normals come from the
//! source's vertex normals (or the child's normal atlas), never from a normal map. The texels
//! round each chart are dilated for the padding and the rest take the atlas's mean, so
//! filtering and mips never pull in black. A triangle too small to hold a texel's centre bakes
//! the texel its own centre is in.
//!
//! A proxy with more charts than fit at [`HLOD_ATLAS_PADDING_PX`] gets thinner padding, 2 then 1
//! texels, and past that a square of twice the side, up to [`HLOD_ATLAS_PX_MAX`] (WPART-45).
//!
//! The textures are cooked like lightmaps' (`cook_texture`, block compression, the default BC7
//! quality), with the levels the padding keeps apart (1 + log2 of it): albedo and
//! emissive BC7 sRGB, normal and orm BC7 linear. Every step is a pure function of the inputs (adds, multiplies, divides, square roots, the sRGB tables and
//! sorted containers), single-threaded per proxy, so the bytes do not depend on worker count.

use std::collections::BTreeMap;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{
    cook_texture, decode_material, optimize_mesh, Compression, CookedTexture, MaterialIr, MeshIr,
    Pixels, TextureIr, TextureUsage,
};
use euc_geometry_build::charts::{layout_charts, ChartError, ChartLayout, ChartSettings};
use euc_geometry_build::impostor::BakeTexture;
use euc_geometry_build::sample::{srgb_encode, srgb_table, unorm8, Texture};
use euc_world::{CellId, HlodAtlas};

/// Texels kept clear round every chart of an atlas, at the atlas's full side, unless its charts
/// only fit with fewer ([`crate::HlodProxyStats::atlas_padding`]).
pub const HLOD_ATLAS_PADDING_PX: u32 = 4;
/// The largest side an atlas grows to when its charts do not fit the one asked for.
pub const HLOD_ATLAS_PX_MAX: u16 = 4096;

/// The density the charts are laid out for: high enough that every atlas uses its full side.
const ATLAS_TEXELS_PER_M: f32 = 1024.0;
/// The shortest search distance, in metres.
const MIN_SEARCH_M: f32 = 0.05;
/// Most cells in a bake set's grid.
const MAX_GRID_CELLS: usize = 1 << 20;

/// Where the HLOD cook reads cooked materials from, when it bakes atlases.
pub trait HlodMaterials: Sync {
    /// The cooked bytes of `id` (`MMAT`) and of every texture it names (`MTEX`), or why there
    /// are none.
    fn cooked_material(&self, id: AssetId) -> Result<HlodMaterialBytes, String>;
}

/// A cooked material and the cooked textures it names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HlodMaterialBytes {
    /// The material (`MMAT`).
    pub material: Vec<u8>,
    /// Each texture the material names, by asset id, with its cooked bytes (`MTEX`).
    pub textures: Vec<(AssetId, Vec<u8>)>,
}

impl HlodMaterialBytes {
    /// The hash an [`crate::HlodSource`] names the material by
    /// ([`crate::HlodSource::material_hashes`]): of the material's bytes and each texture's id
    /// and bytes, in order.
    pub fn content_hash(&self) -> ContentHash {
        let mut hasher = ContentHash::hasher();
        hasher.field(&self.material);
        hasher.update(&(self.textures.len() as u64).to_le_bytes());
        for (id, bytes) in &self.textures {
            hasher.update(&id.to_bytes());
            hasher.field(bytes);
        }
        hasher.finish()
    }
}

impl HlodMaterials for BTreeMap<AssetId, HlodMaterialBytes> {
    fn cooked_material(&self, id: AssetId) -> Result<HlodMaterialBytes, String> {
        self.get(&id)
            .cloned()
            .ok_or_else(|| "no such material".to_string())
    }
}

/// No materials: for a cook with atlases off, which reads none.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoHlodMaterials;

impl HlodMaterials for NoHlodMaterials {
    fn cooked_material(&self, _id: AssetId) -> Result<HlodMaterialBytes, String> {
        Err("this cook has no materials: atlases are off".to_string())
    }
}

/// The asset id of a cell's proxy atlas: a sub-asset of `world`.
pub fn hlod_atlas_id(world: AssetId, cell: CellId) -> AssetId {
    AssetId::derive(world, &format!("hlod/{cell}/atlas"))
}

type V3 = [f32; 3];
type V2 = [f32; 2];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// `a` at unit length, or `None` when it has none.
fn unit(a: V3) -> Option<V3> {
    let len = dot(a, a).sqrt();
    (len > 1e-20 && len.is_finite()).then(|| scale(a, 1.0 / len))
}
fn mix<const N: usize>(w: V3, a: [f32; N], b: [f32; N], c: [f32; N]) -> [f32; N] {
    std::array::from_fn(|i| w[0] * a[i] + w[1] * b[i] + w[2] * c[i])
}

/// One merged triangle before simplification, in the proxy's space, and its sampler.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BakeTri {
    pub(crate) p: [V3; 3],
    pub(crate) n: [V3; 3],
    pub(crate) uv: [V2; 3],
    pub(crate) sampler: u32,
}

/// What a bake triangle is drawn with.
enum Sampler {
    /// An object's material; its textures by index into [`BakeSet::textures`]: base colour,
    /// metallic-roughness, occlusion, emissive.
    Material {
        material: Box<MaterialIr>,
        textures: [Option<usize>; 4],
    },
    /// A child proxy's atlas: albedo, normal, orm and emissive textures, the emission the
    /// emissive texture's 1.0 stands for, and how many levels keep its charts apart.
    Atlas {
        textures: [usize; 3],
        emissive: Option<usize>,
        emissive_scale: f32,
        levels: usize,
    },
}

/// What one proxy's atlas is baked from: its merged triangles before simplification, their
/// samplers and the decoded textures those read.
#[derive(Default)]
pub(crate) struct BakeSet {
    pub(crate) tris: Vec<BakeTri>,
    samplers: Vec<Sampler>,
    textures: Vec<BakeTexture>,
    /// Cooked textures already decoded, by asset id.
    decoded: BTreeMap<AssetId, usize>,
}

/// A cooked texture's top level as 8-bit texels, and how many levels it was cooked with.
fn decode_texture(bytes: &[u8]) -> Result<(BakeTexture, usize), String> {
    let cooked = CookedTexture::decode(bytes).map_err(|e| e.to_string())?;
    let rgba = cooked.level_rgba8(0).map_err(|e| e.to_string())?;
    let texture = BakeTexture {
        width: cooked.width,
        height: cooked.height,
        rgba,
        srgb: cooked.format.is_srgb(),
    };
    Ok((texture, cooked.mips.len()))
}

/// Lays the charts of `mesh` out in the first square they fit: of `px` texels a side with 4, 2
/// and then 1 texels of padding, then of twice the side the same way. Gives the side and padding
/// it took with the layout.
fn layout(mesh: &MeshIr, px: u16) -> Result<(ChartLayout, u16, u32), String> {
    let mut side = px;
    loop {
        for padding in [HLOD_ATLAS_PADDING_PX, 2, 1] {
            let settings = ChartSettings {
                texels_per_m: ATLAS_TEXELS_PER_M,
                padding,
                max_resolution: u32::from(side),
            };
            match layout_charts(&mesh.positions, &mesh.indices, &settings) {
                Ok(layout) => return Ok((layout, side, padding)),
                Err(ChartError::DoNotFit(_)) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        if side >= HLOD_ATLAS_PX_MAX {
            return Err(format!(
                "its charts do not fit an atlas of {side} texels a side with 1 texel of padding; \
                 lower world.hlod_max_triangles"
            ));
        }
        side *= 2;
    }
}

impl BakeSet {
    /// A sampler for the default material (no asset).
    pub(crate) fn default_sampler(&mut self) -> u32 {
        self.samplers.push(Sampler::Material {
            material: Box::default(),
            textures: [None; 4],
        });
        self.samplers.len() as u32 - 1
    }

    /// A sampler for a cooked material and its textures.
    pub(crate) fn material_sampler(&mut self, bytes: &HlodMaterialBytes) -> Result<u32, String> {
        let ids: Vec<AssetId> = bytes.textures.iter().map(|(id, _)| *id).collect();
        let material = decode_material(&bytes.material, &ids).map_err(|e| e.to_string())?;
        let mut textures = [None; 4];
        for (slot, reference) in textures.iter_mut().zip([
            material.base_color_texture,
            material.metallic_roughness_texture,
            material.occlusion_texture,
            material.emissive_texture,
        ]) {
            let Some(reference) = reference else {
                continue;
            };
            let (id, texture) = &bytes.textures[reference.texture as usize];
            *slot = Some(match self.decoded.get(id) {
                Some(index) => *index,
                None => {
                    let (decoded, _) =
                        decode_texture(texture).map_err(|e| format!("texture {id}: {e}"))?;
                    self.textures.push(decoded);
                    self.decoded.insert(*id, self.textures.len() - 1);
                    self.textures.len() - 1
                }
            });
        }
        self.samplers.push(Sampler::Material {
            material: Box::new(material),
            textures,
        });
        Ok(self.samplers.len() as u32 - 1)
    }

    /// A sampler for a child proxy's atlas (`MHAT`).
    pub(crate) fn atlas_sampler(
        &mut self,
        bytes: &[u8],
        emissive_scale: f32,
    ) -> Result<u32, String> {
        let atlas = HlodAtlas::parse(bytes).map_err(|e| e.to_string())?;
        let mut levels = usize::MAX;
        let mut push = |bytes: &[u8]| -> Result<usize, String> {
            let (texture, cooked) = decode_texture(bytes)?;
            levels = levels.min(cooked);
            if texture.width != u32::from(atlas.px) || texture.height != u32::from(atlas.px) {
                return Err("a texture is not the atlas's side".into());
            }
            self.textures.push(texture);
            Ok(self.textures.len() - 1)
        };
        let textures = [push(atlas.albedo)?, push(atlas.normal)?, push(atlas.orm)?];
        let emissive = atlas.emissive.map(&mut push).transpose()?;
        self.samplers.push(Sampler::Atlas {
            textures,
            emissive,
            emissive_scale,
            levels,
        });
        Ok(self.samplers.len() as u32 - 1)
    }
}

/// What one texel is baked to, linear.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Texel {
    albedo: V3,
    normal: V3,
    orm: V3,
    emissive: V3,
}

/// A uniform grid over the bake set: in each cell the triangles whose box touches it,
/// ascending.
struct Grid {
    low: V3,
    cell: f32,
    dims: [usize; 3],
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(boxes: &[(V3, V3)], reach: f32) -> Self {
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        let mut extent_sum = 0.0f64;
        for (lo, hi) in boxes {
            for a in 0..3 {
                low[a] = low[a].min(lo[a]);
                high[a] = high[a].max(hi[a]);
            }
            extent_sum += f64::from((0..3).map(|a| hi[a] - lo[a]).fold(0.0f32, f32::max));
        }
        if boxes.is_empty() {
            low = [0.0; 3];
            high = [0.0; 3];
        }
        let mean = (extent_sum / boxes.len().max(1) as f64) as f32;
        let mut cell = reach.max(mean).max(1e-3);
        let dims = |cell: f32| -> [usize; 3] {
            std::array::from_fn(|a| (((high[a] - low[a]) / cell) as usize).saturating_add(1))
        };
        while dims(cell)
            .iter()
            .try_fold(1usize, |n, d| n.checked_mul(*d))
            .is_none_or(|n| n > MAX_GRID_CELLS)
        {
            cell *= 2.0;
        }
        let dims = dims(cell);
        let mut grid = Self {
            low,
            cell,
            dims,
            cells: vec![Vec::new(); dims[0] * dims[1] * dims[2]],
        };
        for (t, (lo, hi)) in boxes.iter().enumerate() {
            let (a, b) = (grid.at(*lo), grid.at(*hi));
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        let i = grid.index([x, y, z]);
                        grid.cells[i].push(t as u32);
                    }
                }
            }
        }
        grid
    }

    fn at(&self, p: V3) -> [usize; 3] {
        std::array::from_fn(|a| {
            let v = ((p[a] - self.low[a]) / self.cell).floor();
            if v.is_finite() && v > 0.0 {
                (v as usize).min(self.dims[a] - 1)
            } else {
                0
            }
        })
    }

    fn index(&self, c: [usize; 3]) -> usize {
        (c[2] * self.dims[1] + c[1]) * self.dims[0] + c[0]
    }

    /// Every triangle in the cells round `p` to `reach`, in cell order (a triangle may repeat).
    fn near(&self, p: V3, reach: f32, mut visit: impl FnMut(u32)) {
        let (a, b) = (self.at(sub(p, [reach; 3])), self.at(add(p, [reach; 3])));
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    for t in &self.cells[self.index([x, y, z])] {
                        visit(*t);
                    }
                }
            }
        }
    }
}

/// Where the line through `origin` along `dir` crosses triangle `p`: the signed distance and
/// the barycentric weights, when it does.
fn line_hit(origin: V3, dir: V3, p: &[V3; 3]) -> Option<(f32, V3)> {
    let (e1, e2) = (sub(p[1], p[0]), sub(p[2], p[0]));
    let h = cross(dir, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(origin, p[0]);
    let u = dot(s, h) * inv;
    let q = cross(s, e1);
    let v = dot(dir, q) * inv;
    let slack = 1e-5;
    if u < -slack || v < -slack || u + v > 1.0 + slack {
        return None;
    }
    let t = dot(e2, q) * inv;
    Some((t, [1.0 - u - v, u, v]))
}

/// The point of triangle `p` nearest `q` (Ericson, "Real-Time Collision Detection" 5.1.5), as
/// barycentric weights.
fn nearest_on(q: V3, p: &[V3; 3]) -> V3 {
    let (a, b, c) = (p[0], p[1], p[2]);
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(q, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = sub(q, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = sub(q, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    [1.0 - v - w, v, w]
}

/// A proxy's baked atlas, with the proxy mesh it maps onto.
pub(crate) struct BakedAtlas {
    /// The simplified mesh split at chart seams, with the atlas's UVs in its first set and one
    /// submesh.
    pub(crate) mesh: MeshIr,
    /// The atlas container (`MHAT`).
    pub(crate) bytes: Vec<u8>,
    /// Its side and the texels kept clear round each chart.
    pub(crate) px: u16,
    pub(crate) padding: u32,
    pub(crate) emissive_scale: f32,
    pub(crate) charts: u32,
    pub(crate) texels_baked: u32,
    pub(crate) texels_unmatched: u32,
}

impl BakeSet {
    /// Bakes the atlas of `simplified` (one submesh, positions and normals) at `px` texels a
    /// side, or more when its charts do not fit, from this set. `error_m` is how far the
    /// simplifier may have moved the surface.
    pub(crate) fn bake(
        &self,
        simplified: &MeshIr,
        px: u16,
        error_m: f32,
    ) -> Result<BakedAtlas, String> {
        let (layout, px, padding) = layout(simplified, px)?;
        let side = usize::from(px);
        let positions: Vec<V3> = layout
            .remap
            .iter()
            .map(|v| simplified.positions[*v as usize])
            .collect();
        let normals: Vec<V3> = layout
            .remap
            .iter()
            .map(|v| {
                simplified
                    .normals
                    .get(*v as usize)
                    .copied()
                    .unwrap_or([0.0, 1.0, 0.0])
            })
            .collect();

        // What each bake triangle is, once.
        let boxes: Vec<(V3, V3)> = self
            .tris
            .iter()
            .map(|t| {
                let mut lo = t.p[0];
                let mut hi = t.p[0];
                for p in &t.p[1..] {
                    for a in 0..3 {
                        lo[a] = lo[a].min(p[a]);
                        hi[a] = hi[a].max(p[a]);
                    }
                }
                (lo, hi)
            })
            .collect();
        let areas: Vec<(f32, f32)> = self
            .tris
            .iter()
            .map(|t| {
                let c = cross(sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0]));
                let world = 0.5 * dot(c, c).sqrt();
                let (a, b) = (
                    [t.uv[1][0] - t.uv[0][0], t.uv[1][1] - t.uv[0][1]],
                    [t.uv[2][0] - t.uv[0][0], t.uv[2][1] - t.uv[0][1]],
                );
                (world, 0.5 * (a[0] * b[1] - a[1] * b[0]).abs())
            })
            .collect();

        // Each proxy triangle's texel size in metres, and the farthest any texel searches.
        let texel_m: Vec<f32> = layout
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = t.map(|i| positions[i as usize]);
                let c = cross(sub(p[1], p[0]), sub(p[2], p[0]));
                let world = 0.5 * dot(c, c).sqrt();
                let u = t.map(|i| layout.uvs[i as usize]);
                let texels = 0.5
                    * ((u[1][0] - u[0][0]) * (u[2][1] - u[0][1])
                        - (u[2][0] - u[0][0]) * (u[1][1] - u[0][1]))
                        .abs()
                    * (side * side) as f32;
                if texels > 0.0 {
                    (world / texels).sqrt()
                } else {
                    0.0
                }
            })
            .collect();
        let reach_of = |texel: f32| (2.0 * error_m).max(2.0 * texel).max(MIN_SEARCH_M);
        let reach = texel_m
            .iter()
            .map(|t| reach_of(*t))
            .fold(MIN_SEARCH_M, f32::max);
        let grid = Grid::new(&boxes, reach);
        let table = srgb_table();
        let textures: Vec<Texture<'_>> = self
            .textures
            .iter()
            .map(|t| Texture::new(t, &table))
            .collect();

        // Rasterise each proxy triangle in the atlas, first claim wins, and bake its texels.
        let mut image = vec![Texel::default(); side * side];
        let mut claimed = vec![false; side * side];
        let mut filled = vec![false; side * side];
        let (mut texels_baked, mut texels_unmatched) = (0u32, 0u32);
        // What the point of proxy triangle `t` at barycentric `w` is baked to.
        let bake_at = |t: usize, w: V3| -> Option<Texel> {
            let tri = layout.indices.as_chunks::<3>().0[t];
            let p = tri.map(|i| positions[i as usize]);
            let n = tri.map(|i| normals[i as usize]);
            let normal = unit(mix(w, n[0], n[1], n[2]))
                .or_else(|| unit(cross(sub(p[1], p[0]), sub(p[2], p[0]))))
                .unwrap_or([0.0, 1.0, 0.0]);
            let reach = reach_of(texel_m[t]);
            let (s, bary) = self.find(&grid, mix(w, p[0], p[1], p[2]), normal, reach)?;
            let area = &areas[s as usize];
            Some(self.shade(s, bary, area, texel_m[t], &textures, &table))
        };
        // Triangles that claim no texel by its centre, each with the texel its own centre is in.
        let mut small: Vec<(usize, usize)> = Vec::new();
        for (t, tri) in layout.indices.as_chunks::<3>().0.iter().enumerate() {
            let uv = tri.map(|i| {
                let uv = layout.uvs[i as usize];
                [uv[0] * side as f32, uv[1] * side as f32]
            });
            let area2 = (uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1])
                - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1]);
            if area2.abs() < 1e-12 || texel_m[t] <= 0.0 {
                continue;
            }
            let lo = [
                uv[0][0].min(uv[1][0]).min(uv[2][0]),
                uv[0][1].min(uv[1][1]).min(uv[2][1]),
            ];
            let hi = [
                uv[0][0].max(uv[1][0]).max(uv[2][0]),
                uv[0][1].max(uv[1][1]).max(uv[2][1]),
            ];
            let clamp = |v: f32| (v.floor().max(0.0) as usize).min(side - 1);
            let mut held = false;
            for y in clamp(lo[1])..=clamp(hi[1]) {
                for x in clamp(lo[0])..=clamp(hi[0]) {
                    let at = y * side + x;
                    let c = [x as f32 + 0.5, y as f32 + 0.5];
                    let edge = |a: V2, b: V2| {
                        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
                    };
                    let w0 = edge(uv[1], uv[2]) / area2;
                    let w1 = edge(uv[2], uv[0]) / area2;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    if claimed[at] {
                        continue;
                    }
                    claimed[at] = true;
                    held = true;
                    match bake_at(t, [w0, w1, w2]) {
                        Some(texel) => {
                            image[at] = texel;
                            filled[at] = true;
                            texels_baked += 1;
                        }
                        None => texels_unmatched += 1,
                    }
                }
            }
            if !held {
                let centre = |k: usize| clamp((uv[0][k] + uv[1][k] + uv[2][k]) / 3.0);
                small.push((t, centre(1) * side + centre(0)));
            }
        }
        // Those last, so none takes a texel another triangle holds (WPART-45).
        for (t, at) in small {
            if claimed[at] {
                continue;
            }
            claimed[at] = true;
            match bake_at(t, [1.0 / 3.0; 3]) {
                Some(texel) => {
                    image[at] = texel;
                    filled[at] = true;
                    texels_baked += 1;
                }
                None => texels_unmatched += 1,
            }
        }

        // The mean of the baked texels, for what dilation does not reach.
        let mut sums = [[0.0f64; 3]; 4];
        let mut count = 0u64;
        for (texel, _) in image.iter().zip(&filled).filter(|(_, f)| **f) {
            for (sum, value) in
                sums.iter_mut()
                    .zip([texel.albedo, texel.normal, texel.orm, texel.emissive])
            {
                for k in 0..3 {
                    sum[k] += f64::from(value[k]);
                }
            }
            count += 1;
        }
        let mean = if count == 0 {
            Texel {
                albedo: [0.5; 3],
                normal: [0.0, 1.0, 0.0],
                orm: [1.0, 1.0, 0.0],
                emissive: [0.0; 3],
            }
        } else {
            let m = |k: usize| sums[k].map(|v| (v / count as f64) as f32);
            Texel {
                albedo: m(0),
                normal: unit(m(1)).unwrap_or([0.0, 1.0, 0.0]),
                orm: m(2),
                emissive: m(3),
            }
        };

        // Dilate for the padding: each pass gives an empty texel the mean of its filled
        // neighbours from the pass before.
        for _ in 0..padding {
            let mut grown: Vec<(usize, Texel)> = Vec::new();
            for y in 0..side {
                for x in 0..side {
                    let at = y * side + x;
                    if filled[at] {
                        continue;
                    }
                    let mut sum = Texel::default();
                    let mut found = 0u32;
                    for (dx, dy) in [
                        (-1i64, -1i64),
                        (0, -1),
                        (1, -1),
                        (-1, 0),
                        (1, 0),
                        (-1, 1),
                        (0, 1),
                        (1, 1),
                    ] {
                        let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                        if nx < 0 || ny < 0 || nx >= side as i64 || ny >= side as i64 {
                            continue;
                        }
                        let near = ny as usize * side + nx as usize;
                        if filled[near] {
                            let v = image[near];
                            sum.albedo = add(sum.albedo, v.albedo);
                            sum.normal = add(sum.normal, v.normal);
                            sum.orm = add(sum.orm, v.orm);
                            sum.emissive = add(sum.emissive, v.emissive);
                            found += 1;
                        }
                    }
                    if found > 0 {
                        let inv = 1.0 / found as f32;
                        grown.push((
                            at,
                            Texel {
                                albedo: scale(sum.albedo, inv),
                                normal: unit(sum.normal).unwrap_or(mean.normal),
                                orm: scale(sum.orm, inv),
                                emissive: scale(sum.emissive, inv),
                            },
                        ));
                    }
                }
            }
            for (at, texel) in grown {
                image[at] = texel;
                filled[at] = true;
            }
        }
        for (texel, filled) in image.iter_mut().zip(&filled) {
            if !filled {
                *texel = mean;
            }
        }

        // Encode and cook, with the levels the padding keeps charts apart in.
        let levels = 1 + padding.ilog2() as usize;
        let emissive_scale = image.iter().flat_map(|t| t.emissive).fold(0.0f32, |m, v| {
            if v.is_finite() {
                m.max(v)
            } else {
                m
            }
        });
        let bytes_of =
            |f: &dyn Fn(&Texel) -> [u8; 4]| -> Vec<u8> { image.iter().flat_map(f).collect() };
        let albedo = bytes_of(&|t| {
            let [r, g, b] = t.albedo.map(|v| srgb_encode(&table, v));
            [r, g, b, 255]
        });
        let normal = bytes_of(&|t| {
            let [r, g, b] = t.normal.map(|v| unorm8(v * 0.5 + 0.5));
            [r, g, b, 255]
        });
        let orm = bytes_of(&|t| {
            let [r, g, b] = t.orm.map(unorm8);
            [r, g, b, 0]
        });
        let cook = |name: &str, rgba: Vec<u8>, usage: TextureUsage| -> Result<Vec<u8>, String> {
            let texture = TextureIr {
                name: name.to_string(),
                width: u32::from(px),
                height: u32::from(px),
                pixels: Pixels::Rgba8(rgba),
                srgb: usage == TextureUsage::Color,
            };
            cook_texture(&texture, usage, Compression::Block, true)
                .map(|mut cooked| {
                    cooked.mips.truncate(levels);
                    cooked.encode()
                })
                .map_err(|e| e.to_string())
        };
        let albedo = cook("hlod atlas albedo", albedo, TextureUsage::Color)?;
        let normal = cook("hlod atlas normal", normal, TextureUsage::Linear)?;
        let orm = cook("hlod atlas orm", orm, TextureUsage::Linear)?;
        let emissive = if emissive_scale > 0.0 {
            let inv = 1.0 / emissive_scale;
            let rgba = bytes_of(&|t| {
                let [r, g, b] = t.emissive.map(|v| srgb_encode(&table, v * inv));
                [r, g, b, 255]
            });
            Some(cook("hlod atlas emissive", rgba, TextureUsage::Color)?)
        } else {
            None
        };
        let bytes = HlodAtlas {
            px,
            albedo: &albedo,
            normal: &normal,
            orm: &orm,
            emissive: emissive.as_deref(),
        }
        .encode();

        let mesh = MeshIr {
            name: simplified.name.clone(),
            positions,
            normals,
            uv0: layout.uvs,
            submeshes: vec![Submesh {
                first_index: 0,
                index_count: layout.indices.len() as u32,
                material: None,
            }],
            indices: layout.indices,
            ..MeshIr::default()
        };
        let (mesh, _) = optimize_mesh(&mesh).map_err(|e| e.to_string())?;
        Ok(BakedAtlas {
            mesh,
            bytes,
            px,
            padding,
            emissive_scale,
            charts: layout.charts,
            texels_baked,
            texels_unmatched,
        })
    }

    /// The bake triangle a texel at `point` with `normal` takes its values from: the nearest hit
    /// along the normal either way within `reach`, else the nearest point within it. Ties go to
    /// the lower triangle.
    fn find(&self, grid: &Grid, point: V3, normal: V3, reach: f32) -> Option<(u32, V3)> {
        let mut best: Option<(f32, u32, V3)> = None;
        grid.near(point, reach, |t| {
            let tri = &self.tris[t as usize];
            if let Some((along, w)) = line_hit(point, normal, &tri.p) {
                let d = along.abs();
                if d <= reach && best.is_none_or(|(bd, bt, _)| d < bd || (d == bd && t < bt)) {
                    best = Some((d, t, w));
                }
            }
        });
        if let Some((_, t, w)) = best {
            return Some((t, w));
        }
        let mut best: Option<(f32, u32, V3)> = None;
        grid.near(point, reach, |t| {
            let tri = &self.tris[t as usize];
            let w = nearest_on(point, &tri.p);
            let q = mix(w, tri.p[0], tri.p[1], tri.p[2]);
            let d2 = dot(sub(q, point), sub(q, point));
            if d2 <= reach * reach && best.is_none_or(|(bd, bt, _)| d2 < bd || (d2 == bd && t < bt))
            {
                best = Some((d2, t, w));
            }
        });
        best.map(|(_, t, w)| (t, w))
    }

    /// The values of bake triangle `s` at barycentric `w`, sampled at the mip of a texel
    /// `texel_m` metres wide.
    fn shade(
        &self,
        s: u32,
        w: V3,
        &(world_area, uv_area): &(f32, f32),
        texel_m: f32,
        textures: &[Texture<'_>],
        table: &[f32; 256],
    ) -> Texel {
        let tri = &self.tris[s as usize];
        let uv = mix(w, tri.uv[0], tri.uv[1], tri.uv[2]);
        let samples = f64::from(world_area) / f64::from((texel_m * texel_m).max(1e-12));
        // A child's atlas has only the levels that keep its charts apart: no coarser one.
        let levels = match &self.samplers[tri.sampler as usize] {
            Sampler::Material { .. } => usize::MAX,
            Sampler::Atlas { levels, .. } => *levels,
        };
        let sample = |index: usize| -> [f32; 4] {
            let texture = &textures[index];
            let level = texture.level_for(f64::from(uv_area), samples);
            texture.sample(level.min(levels.saturating_sub(1)), uv, table)
        };
        let face = unit(cross(sub(tri.p[1], tri.p[0]), sub(tri.p[2], tri.p[0])))
            .unwrap_or([0.0, 1.0, 0.0]);
        match &self.samplers[tri.sampler as usize] {
            Sampler::Material { material, textures } => {
                let [base, mr, occlusion, emissive] = textures.map(|t| t.map(sample));
                let base = base.unwrap_or([1.0; 4]);
                let mr = mr.unwrap_or([1.0; 4]);
                let occlusion =
                    occlusion.map_or(1.0, |o| 1.0 + material.occlusion_strength * (o[0] - 1.0));
                let emissive = emissive.unwrap_or([1.0; 4]);
                Texel {
                    albedo: std::array::from_fn(|k| material.base_color[k] * base[k]),
                    normal: unit(mix(w, tri.n[0], tri.n[1], tri.n[2])).unwrap_or(face),
                    orm: [
                        occlusion,
                        material.roughness * mr[1],
                        material.metallic * mr[2],
                    ],
                    emissive: std::array::from_fn(|k| {
                        (material.emissive[k] * emissive[k]).max(0.0)
                    }),
                }
            }
            Sampler::Atlas {
                textures: [albedo, normal, orm],
                emissive,
                emissive_scale,
                levels: _,
            } => {
                let a = sample(*albedo);
                let n = sample(*normal);
                let o = sample(*orm);
                let e = emissive.map_or([0.0; 4], sample);
                Texel {
                    albedo: [a[0], a[1], a[2]],
                    normal: unit([n[0] * 2.0 - 1.0, n[1] * 2.0 - 1.0, n[2] * 2.0 - 1.0])
                        .unwrap_or(face),
                    orm: [o[0], o[1], o[2]],
                    emissive: [e[0], e[1], e[2]].map(|v| (v * emissive_scale).max(0.0)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child atlas of 64 texels a side, its left half red and its right half blue, whose
    /// textures keep `levels` levels.
    fn two_colour_atlas(levels: usize) -> Vec<u8> {
        let texture = |usage: TextureUsage| {
            let rgba = (0..64 * 64)
                .flat_map(|i| match i % 64 {
                    0..32 => [255, 0, 0, 255],
                    _ => [0, 0, 255, 255],
                })
                .collect();
            let texture = TextureIr {
                name: "halves".into(),
                width: 64,
                height: 64,
                pixels: Pixels::Rgba8(rgba),
                srgb: usage == TextureUsage::Color,
            };
            let mut cooked = cook_texture(&texture, usage, Compression::Block, true).unwrap();
            cooked.mips.truncate(levels);
            cooked.encode()
        };
        let (colour, linear) = (texture(TextureUsage::Color), texture(TextureUsage::Linear));
        HlodAtlas {
            px: 64,
            albedo: &colour,
            normal: &linear,
            orm: &linear,
            emissive: None,
        }
        .encode()
    }

    /// WPART-45: past the levels a child was cooked with its charts mix, so its parent reads
    /// none of them however large its own texels are.
    #[test]
    fn a_parent_samples_no_level_its_child_does_not_have() {
        let red = |levels: usize| {
            let mut set = BakeSet::default();
            let sampler = set.atlas_sampler(&two_colour_atlas(levels), 0.0).unwrap();
            // A triangle 100 m wide over the whole atlas, read in the middle of its red half.
            set.tris.push(BakeTri {
                p: [[0.0, 0.0, 0.0], [0.0, 0.0, 100.0], [100.0, 0.0, 0.0]],
                n: [[0.0, 1.0, 0.0]; 3],
                uv: [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]],
                sampler,
            });
            let table = srgb_table();
            let textures: Vec<Texture<'_>> = set
                .textures
                .iter()
                .map(|t| Texture::new(t, &table))
                .collect();
            let w = [0.5, 0.25, 0.25];
            let texel = set.shade(0, w, &(5000.0, 0.5), 100.0, &textures, &table);
            texel.albedo
        };
        for levels in 1..=3 {
            let [r, _, b] = red(levels);
            assert!(r > 0.95 && b < 0.05, "{levels} levels: {r} red, {b} blue");
        }
        // With every level it reads the last, which is both halves.
        let [r, _, b] = red(7);
        assert!((0.4..0.6).contains(&r) && (0.4..0.6).contains(&b));
    }
}
