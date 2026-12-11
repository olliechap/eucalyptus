//! The impostor step (GEOM-05): a cooked mesh and its materials bake to a cooked impostor
//! (`MIMP`, `euc_geometry_format::impostor`) through geometry's baker
//! (`euc_geometry_build::impostor`). It is the engine's only impostor baker: foliage and world
//! partition's HLOD name the asset it makes ([`impostor_asset_id`]) and call
//! [`ImpostorCooker`] for the meshes they place; neither bakes its own.
//!
//! The step is a cook step ([`euc_ddc::CookStep`]) with one input, its recipe: the bake
//! settings, the mesh's id and **content hash**, and each material's factors with its
//! textures' ids and content hashes. The mesh and texture bytes are not inputs: the step reads
//! them through [`ImpostorAssets`] and refuses bytes that do not hash to what the recipe names,
//! so the output is still a function of the key, and a cache hit reads no mesh and no texture.
//!
//! The baker draws on the CPU with arithmetic that rounds one way on every machine, and the
//! block encoders are the texture cook's, so the step is `Determinism::Strict`: one machine
//! may serve another's impostors from a shared cache. Frames are drawn through
//! [`CookCtx::par_map`] and put together in order.

use std::collections::BTreeMap;
use std::path::Path;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_format::wire::{Reader, Writer};
use euc_asset_format::CookedTexture;
use euc_ddc::{CookCtx, CookStep, StepError, StepInputs, StepRunner};
use euc_geometry_build::impostor::{
    bake_memory_estimate, BakeAlpha, BakeMaterial, BakeMesh, BakeSection, BakeTexture,
    ImpostorBake, ImpostorSettings, ImpostorStats, IMPOSTOR_BAKER_VERSION,
};
use euc_geometry_format::impostor::{
    Impostor, ImpostorLayout, ImpostorPlane, PlaneFormat, MAX_FRAMES, MIN_FRAMES,
};
use euc_reflect::settings::{SettingValue, Values};

use crate::etc2::{eac11_encode_block, eac_encode_block, etc2_rgb_encode_block};
use crate::ir::{AlphaMode, MaterialIr};
use crate::mesh::decode_cooked_mesh;
use crate::texture::{bc4_encode_block, bc7_encode_block, Compression, TEXTURE_PROCESSOR_VERSION};
use crate::{AssetError, MemoryGate};

/// The name of the impostor step in cache keys and cook reports.
pub const IMPOSTOR_STEP_NAME: &str = "euc.geometry.impostor";
/// The step's own version: the recipe, the packed output and the block compression. The
/// step's version in cache keys also carries the baker's ([`IMPOSTOR_BAKER_VERSION`]) and the
/// texture cook's ([`TEXTURE_PROCESSOR_VERSION`]), whose BC7 and BC4 encoders write the planes'
/// blocks, so an encoder change re-keys the step (APIPE-40).
pub const IMPOSTOR_STEP_VERSION: u32 = 1;

// The three versions share the step's u32: 8, 8 and 16 bits.
const _: () = assert!(
    TEXTURE_PROCESSOR_VERSION < 1 << 8
        && IMPOSTOR_BAKER_VERSION < 1 << 8
        && IMPOSTOR_STEP_VERSION < 1 << 16
);

/// The project settings the step reads; geometry declares them.
pub use euc_geometry_build::impostor::{IMPOSTOR_ATLAS_KEY, IMPOSTOR_VIEWS_KEY};

/// The asset id of a mesh's impostor: a sub-asset of the mesh.
pub fn impostor_asset_id(mesh: AssetId) -> AssetId {
    AssetId::derive(mesh, "impostor")
}

/// Where the impostor step reads cooked meshes and textures from.
pub trait ImpostorAssets: Sync {
    /// The cooked bytes (`MSH2`) of `mesh`, or why there are none.
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>;
    /// The cooked bytes (`MTEX`) of `texture`, or why there are none.
    fn cooked_texture(&self, texture: AssetId) -> Result<Vec<u8>, String>;
}

/// Cooked meshes and textures in one map, by asset id.
impl ImpostorAssets for BTreeMap<AssetId, Vec<u8>> {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.get(&mesh)
            .cloned()
            .ok_or_else(|| "no such mesh".to_string())
    }

    fn cooked_texture(&self, texture: AssetId) -> Result<Vec<u8>, String> {
        self.get(&texture)
            .cloned()
            .ok_or_else(|| "no such texture".to_string())
    }
}

/// A cooked texture a material uses: its asset and the hash of its cooked bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImpostorTexture {
    pub asset: AssetId,
    pub hash: ContentHash,
}

/// A material as the bake uses it. The glTF defaults: white, fully rough and metallic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorMaterial {
    /// A linear RGBA factor.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
    pub base_color_texture: Option<ImpostorTexture>,
    pub metallic_roughness_texture: Option<ImpostorTexture>,
    pub normal_texture: Option<ImpostorTexture>,
}

impl Default for ImpostorMaterial {
    fn default() -> Self {
        Self::from_ir(&MaterialIr::default(), &[])
    }
}

impl ImpostorMaterial {
    /// The material `material`, with its texture slots looked up in `textures` (the scene's
    /// textures in order). A slot that uses a second UV set, or names no texture in the list,
    /// is left out: the baker samples the first set only.
    pub fn from_ir(material: &MaterialIr, textures: &[ImpostorTexture]) -> Self {
        let slot = |r: &Option<crate::ir::TextureRef>| {
            r.filter(|r| r.uv_set == 0)
                .and_then(|r| textures.get(r.texture as usize).copied())
        };
        Self {
            base_color: material.base_color,
            metallic: material.metallic,
            roughness: material.roughness,
            normal_scale: material.normal_scale,
            alpha_mode: material.alpha_mode,
            double_sided: material.double_sided,
            base_color_texture: slot(&material.base_color_texture),
            metallic_roughness_texture: slot(&material.metallic_roughness_texture),
            normal_texture: slot(&material.normal_texture),
        }
    }
}

/// What to bake: a cooked mesh and the materials its submeshes index.
#[derive(Clone, Debug, PartialEq)]
pub struct ImpostorSource {
    pub mesh: AssetId,
    /// The hash of the mesh's cooked bytes.
    pub mesh_hash: ContentHash,
    /// The materials the mesh's submeshes name by index. A submesh with no material is baked
    /// with [`ImpostorMaterial::default`].
    pub materials: Vec<ImpostorMaterial>,
}

/// How impostors are cooked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpostorCookSettings {
    pub bake: ImpostorSettings,
    /// `Block` stores the albedo and surface planes as BC7 and the normal plane as BC5.
    pub compression: Compression,
}

impl ImpostorCookSettings {
    /// The project's saved values for the geometry module, relative to the project.
    pub const CONFIG_PATH: &'static str = "config/geometry.ron";

    /// The project's `geo.build.imposter_views` and `geo.build.imposter_atlas_px`, each
    /// clamped to its declared range; unset keys keep the defaults.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        let num = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        if let Some(v) = num(IMPOSTOR_VIEWS_KEY, 4.0, 32.0) {
            out.bake.frames = v as u16;
        }
        if let Some(v) = num(IMPOSTOR_ATLAS_KEY, 256.0, 8192.0) {
            out.bake.atlas_px = v as u32;
        }
        out
    }

    /// The project's values; unset keys and a missing file keep the defaults.
    pub fn load(project_root: &Path) -> Result<Self, AssetError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| AssetError::Ron(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AssetError::Cook(format!("{}: {e}", path.display()))),
        }
    }
}

/// Why an impostor was not cooked.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImpostorCookError {
    /// The bake failed: a content error, with a reason for a person.
    #[error("the impostor of {mesh}: {reason}")]
    Step { mesh: AssetId, reason: String },
    /// Two cooks of the same inputs gave different bytes.
    #[error("the impostor of {mesh} is not deterministic: {detail}")]
    NotDeterministic { mesh: AssetId, detail: String },
    #[error("impostor cache: {0}")]
    Cache(String),
}

/// A cooked impostor.
#[derive(Clone, Debug, PartialEq)]
pub struct CookedImpostor {
    /// [`impostor_asset_id`] of the mesh.
    pub asset: AssetId,
    /// The impostor, as `MIMP`.
    pub bytes: Vec<u8>,
    pub stats: ImpostorStats,
    /// Whether the cache answered and nothing was baked.
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample baked it a second time and found the same.
    pub verified: Option<bool>,
    /// What the bake warns about, for the cook report: empty frames, a skinned mesh.
    pub warnings: Vec<String>,
}

/// Cooks impostors through the derived-data cache.
#[derive(Clone, Copy)]
pub struct ImpostorCooker<'a> {
    /// The cook's step runner (`Cooker::step_runner`): its cache, local and shared, its
    /// workers and its double-cook sample.
    pub runner: &'a StepRunner,
    pub assets: &'a dyn ImpostorAssets,
    pub settings: ImpostorCookSettings,
    /// The cook's memory gate (`Cooker::memory_gate`, `cook.max_memory_gb`): a bake reserves
    /// its estimated peak through it first and waits while other steps hold too much
    /// (GEOM-20). `None` bakes without asking, as a tool outside a cook may.
    pub gate: Option<&'a MemoryGate>,
}

impl ImpostorCooker<'_> {
    /// Cooks the impostor of `source`, from the cache when it holds it.
    pub fn cook(&self, source: &ImpostorSource) -> Result<CookedImpostor, ImpostorCookError> {
        let recipe = encode_recipe(&self.settings, source);
        let step = ImpostorStep {
            assets: self.assets,
            gate: self.gate,
        };
        let output = self
            .runner
            .run(&step, &StepInputs::new().with("recipe", &recipe))
            .map_err(|e| step_error(source.mesh, e))?;
        let (stats, bytes) = unpack(&output.bytes).map_err(|reason| {
            ImpostorCookError::Cache(format!("the impostor of {}: {reason}", source.mesh))
        })?;
        Ok(CookedImpostor {
            asset: impostor_asset_id(source.mesh),
            bytes,
            stats,
            cache_hit: output.cache_hit,
            verified: output.verified,
            warnings: output.warnings,
        })
    }

    /// Cooks the impostor twice past the cache, with one worker and then with several, and
    /// says whether the two are the same bytes: true, for a bake that is a function of its
    /// inputs.
    pub fn double_cook(&self, source: &ImpostorSource) -> Result<bool, ImpostorCookError> {
        let recipe = encode_recipe(&self.settings, source);
        let step = ImpostorStep {
            assets: self.assets,
            gate: self.gate,
        };
        self.runner
            .double_cook(&step, &StepInputs::new().with("recipe", &recipe))
            .map(|twice| twice.same())
            .map_err(|e| step_error(source.mesh, e))
    }
}

fn step_error(mesh: AssetId, error: StepError) -> ImpostorCookError {
    match error {
        StepError::Failed { reason, .. } => ImpostorCookError::Step { mesh, reason },
        StepError::NonDeterministic { .. } => ImpostorCookError::NotDeterministic {
            mesh,
            detail: error.to_string(),
        },
        StepError::Ddc(error) => ImpostorCookError::Cache(error.to_string()),
    }
}

// --- The recipe: everything the bake depends on ---

struct Recipe {
    settings: ImpostorCookSettings,
    source: ImpostorSource,
}

fn put_texture(w: &mut Writer, texture: &Option<ImpostorTexture>) {
    match texture {
        Some(texture) => {
            w.u8(1);
            w.put(&texture.asset.to_bytes());
            w.put(&texture.hash.0);
        }
        None => w.u8(0),
    }
}

fn encode_recipe(settings: &ImpostorCookSettings, source: &ImpostorSource) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(settings.bake.layout as u8);
    w.u16(settings.bake.frames);
    w.u32(settings.bake.atlas_px);
    w.u8(settings.bake.supersample);
    w.u8(settings.bake.dilate_px);
    w.u8(match settings.compression {
        Compression::Uncompressed => 0,
        Compression::Block => 1,
        // 2 was `Etc2` while its planes stayed uncompressed; 3 is ETC2 planes (APIPE-50c), so
        // only that target's keys moved.
        Compression::Etc2 => 3,
    });
    w.put(&source.mesh.to_bytes());
    w.put(&source.mesh_hash.0);
    w.len(source.materials.len());
    for material in &source.materials {
        w.put(&material.base_color);
        w.f32(material.metallic);
        w.f32(material.roughness);
        w.f32(material.normal_scale);
        match material.alpha_mode {
            AlphaMode::Opaque => w.u8(0),
            AlphaMode::Mask(cutoff) => {
                w.u8(1);
                w.f32(cutoff);
            }
            AlphaMode::Blend => w.u8(2),
        }
        w.bool(material.double_sided);
        put_texture(&mut w, &material.base_color_texture);
        put_texture(&mut w, &material.metallic_roughness_texture);
        put_texture(&mut w, &material.normal_texture);
    }
    w.finish()
}

fn get_texture(r: &mut Reader<'_>) -> Result<Option<ImpostorTexture>, String> {
    match r.u8().map_err(|e| e.to_string())? {
        0 => Ok(None),
        1 => Ok(Some(ImpostorTexture {
            asset: AssetId::from_bytes(r.get().map_err(|e| e.to_string())?),
            hash: ContentHash(r.get().map_err(|e| e.to_string())?),
        })),
        _ => Err("the recipe has a bad texture slot".into()),
    }
}

fn decode_recipe(bytes: &[u8]) -> Result<Recipe, String> {
    let mut r = Reader::new(bytes, "impostor recipe");
    let e = |e: euc_asset_format::FormatError| e.to_string();
    let layout = match r.u8().map_err(e)? {
        0 => ImpostorLayout::Sphere,
        1 => ImpostorLayout::Hemisphere,
        _ => return Err("the recipe has a bad layout".into()),
    };
    let bake = ImpostorSettings {
        layout,
        frames: r.u16().map_err(e)?,
        atlas_px: r.u32().map_err(e)?,
        supersample: r.u8().map_err(e)?,
        dilate_px: r.u8().map_err(e)?,
    };
    let compression = match r.u8().map_err(e)? {
        0 => Compression::Uncompressed,
        1 => Compression::Block,
        3 => Compression::Etc2,
        _ => return Err("the recipe has a bad compression".into()),
    };
    let mesh = AssetId::from_bytes(r.get().map_err(e)?);
    let mesh_hash = ContentHash(r.get().map_err(e)?);
    let count = r.len(24).map_err(e)?;
    let mut materials = Vec::with_capacity(count);
    for _ in 0..count {
        let base_color = r.get().map_err(e)?;
        let metallic = r.f32().map_err(e)?;
        let roughness = r.f32().map_err(e)?;
        let normal_scale = r.f32().map_err(e)?;
        let alpha_mode = match r.u8().map_err(e)? {
            0 => AlphaMode::Opaque,
            1 => AlphaMode::Mask(r.f32().map_err(e)?),
            2 => AlphaMode::Blend,
            _ => return Err("the recipe has a bad alpha mode".into()),
        };
        materials.push(ImpostorMaterial {
            base_color,
            metallic,
            roughness,
            normal_scale,
            alpha_mode,
            double_sided: r.bool().map_err(e)?,
            base_color_texture: get_texture(&mut r)?,
            metallic_roughness_texture: get_texture(&mut r)?,
            normal_texture: get_texture(&mut r)?,
        });
    }
    r.end().map_err(e)?;
    Ok(Recipe {
        settings: ImpostorCookSettings { bake, compression },
        source: ImpostorSource {
            mesh,
            mesh_hash,
            materials,
        },
    })
}

// --- The step ---

/// One impostor as a cook step. The assets it reads through `assets` are named by content
/// hash in its recipe and checked against it, so the field is not an input the key misses.
struct ImpostorStep<'a> {
    assets: &'a dyn ImpostorAssets,
    gate: Option<&'a MemoryGate>,
}

impl ImpostorStep<'_> {
    /// The first level of a cooked texture as RGBA8, checked against the recipe's hash.
    fn texture(&self, texture: ImpostorTexture, srgb: bool) -> Result<BakeTexture, String> {
        let bytes = self
            .assets
            .cooked_texture(texture.asset)
            .map_err(|why| format!("the texture {}: {why}", texture.asset))?;
        if ContentHash::of(&bytes) != texture.hash {
            return Err(format!(
                "the texture {} is not the bytes the recipe names",
                texture.asset
            ));
        }
        let cooked = CookedTexture::decode(&bytes)
            .map_err(|e| format!("the texture {}: {e}", texture.asset))?;
        let rgba = cooked
            .level_rgba8(0)
            .map_err(|e| format!("the texture {}: {e}", texture.asset))?;
        Ok(BakeTexture {
            width: cooked.width,
            height: cooked.height,
            rgba,
            srgb,
        })
    }
}

impl CookStep for ImpostorStep<'_> {
    fn name(&self) -> &'static str {
        IMPOSTOR_STEP_NAME
    }

    fn version(&self) -> u32 {
        // Any of the three changing changes the bytes.
        (TEXTURE_PROCESSOR_VERSION << 24) | (IMPOSTOR_BAKER_VERSION << 16) | IMPOSTOR_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let Recipe { settings, source } = decode_recipe(ctx.input("recipe")?)?;
        let bytes = self.assets.cooked_mesh(source.mesh)?;
        if ContentHash::of(&bytes) != source.mesh_hash {
            return Err("the mesh is not the bytes the recipe names".into());
        }
        let mesh = decode_cooked_mesh(&bytes).map_err(|e| e.to_string())?;
        drop(bytes);
        // The bake's peak, reserved before it allocates (GEOM-20): only a bake asks, not a
        // cache hit, and the permit is held until the step returns.
        let _memory = self.gate.map(|gate| {
            gate.acquire(bake_memory_estimate(
                &settings.bake,
                mesh.positions.len(),
                ctx.workers(),
            ))
        });
        if mesh.is_skinned() {
            ctx.warn("a skinned mesh is baked in its bind pose");
        }

        // Every texture once, by asset and by how its colours are read.
        let mut textures: BTreeMap<(AssetId, bool), BakeTexture> = BTreeMap::new();
        for material in &source.materials {
            for (slot, srgb) in [
                (material.base_color_texture, true),
                (material.metallic_roughness_texture, false),
                (material.normal_texture, false),
            ] {
                let Some(texture) = slot else {
                    continue;
                };
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    textures.entry((texture.asset, srgb))
                {
                    entry.insert(self.texture(texture, srgb)?);
                }
            }
        }
        let texture = |slot: Option<ImpostorTexture>, srgb: bool| {
            slot.and_then(|t| textures.get(&(t.asset, srgb)))
        };
        let mut materials: Vec<BakeMaterial<'_>> = source
            .materials
            .iter()
            .map(|m| bake_material(m, &texture))
            .collect();
        // Submeshes with no material share one default after the source's own.
        let fallback = materials.len() as u32;
        materials.push(bake_material(&ImpostorMaterial::default(), &texture));
        let mut sections: Vec<BakeSection> = mesh
            .submeshes
            .iter()
            .map(|submesh| BakeSection {
                first_index: submesh.first_index,
                index_count: submesh.index_count,
                material: submesh.material.unwrap_or(fallback),
            })
            .collect();
        if sections.is_empty() {
            // A mesh with no submeshes is one, over every index.
            sections.push(BakeSection {
                first_index: 0,
                index_count: mesh.indices.len() as u32,
                material: fallback,
            });
        }
        if let Some(submesh) = mesh
            .submeshes
            .iter()
            .find(|s| s.material.is_some_and(|m| m >= fallback))
        {
            return Err(format!(
                "a submesh names material {} and {fallback} were given",
                submesh.material.unwrap_or_default()
            ));
        }
        let bake_mesh = BakeMesh {
            positions: &mesh.positions,
            normals: &mesh.normals,
            tangents: &mesh.tangents,
            uv0: &mesh.uv0,
            indices: &mesh.indices,
            sections: &sections,
        };
        let bake =
            ImpostorBake::new(&bake_mesh, &materials, &settings.bake).map_err(|e| e.to_string())?;
        let indices: Vec<u32> = (0..bake.frame_count()).collect();
        let frames = ctx.par_map(&indices, |index| bake.render_frame(*index));
        let (mut impostor, stats) = bake.assemble(frames).map_err(|e| e.to_string())?;
        if stats.empty_frames > 0 {
            ctx.warn(format!(
                "{} of {} frames are empty: nothing of the mesh shows from those directions",
                stats.empty_frames, stats.frames
            ));
        }
        if settings.compression != Compression::Uncompressed {
            compress(ctx, &mut impostor, settings.compression);
        }
        Ok(pack(&stats, &impostor.encode()))
    }
}

fn bake_material<'a>(
    material: &ImpostorMaterial,
    texture: &impl Fn(Option<ImpostorTexture>, bool) -> Option<&'a BakeTexture>,
) -> BakeMaterial<'a> {
    BakeMaterial {
        base_color: material.base_color,
        metallic: material.metallic,
        roughness: material.roughness,
        normal_scale: material.normal_scale,
        alpha: match material.alpha_mode {
            AlphaMode::Opaque => BakeAlpha::Opaque,
            AlphaMode::Mask(cutoff) => BakeAlpha::Mask(cutoff),
            AlphaMode::Blend => BakeAlpha::Blend,
        },
        double_sided: material.double_sided,
        base_color_texture: texture(material.base_color_texture, true),
        metallic_roughness_texture: texture(material.metallic_roughness_texture, false),
        normal_texture: texture(material.normal_texture, false),
    }
}

/// Block-compresses the three planes: BC7 for albedo and surface, BC5 for the normal's x and
/// y. Rows of blocks are encoded through the step's parallel map and joined in order.
/// Block-compresses the planes: BC7 albedo and surface and BC5 normals, or for `Etc2` ETC2
/// RGBA8 (EAC alpha) albedo and surface and EAC RG11 normals (APIPE-50c), at the same 16 bytes
/// a block.
fn compress(ctx: &CookCtx<'_>, impostor: &mut Impostor, compression: Compression) {
    let levels = impostor.level_count();
    let sizes: Vec<usize> = (0..levels)
        .map(|level| impostor.atlas_px(level) as usize)
        .collect();
    let encode = |plane: &mut ImpostorPlane, format: PlaneFormat| {
        for (level, px) in plane.levels.iter_mut().zip(&sizes) {
            let px = *px;
            let rows: Vec<usize> = (0..px / 4).collect();
            let rgba = &*level;
            let encoded = ctx.par_map(&rows, |by| {
                let mut out = Vec::with_capacity(px / 4 * 16);
                for bx in 0..px / 4 {
                    let texels: [[u8; 4]; 16] = std::array::from_fn(|i| {
                        let at = ((by * 4 + i / 4) * px + bx * 4 + i % 4) * 4;
                        [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
                    });
                    match format {
                        PlaneFormat::Bc5 => {
                            out.extend(bc4_encode_block(&texels.map(|t| t[0])));
                            out.extend(bc4_encode_block(&texels.map(|t| t[1])));
                        }
                        PlaneFormat::Etc2Rgba8 => {
                            out.extend(eac_encode_block(&texels.map(|t| t[3])));
                            out.extend(etc2_rgb_encode_block(&texels));
                        }
                        PlaneFormat::EacRg11 => {
                            // Eleven bits from eight, as the texture cook's 8-bit sources.
                            let to11 = |v: u8| ((u32::from(v) * 2047 + 127) / 255) as u16;
                            out.extend(eac11_encode_block(&texels.map(|t| to11(t[0]))));
                            out.extend(eac11_encode_block(&texels.map(|t| to11(t[1]))));
                        }
                        _ => out.extend(bc7_encode_block(&texels)),
                    }
                }
                out
            });
            *level = encoded.concat();
        }
        plane.format = format;
    };
    let (colour, normal) = if compression == Compression::Etc2 {
        (PlaneFormat::Etc2Rgba8, PlaneFormat::EacRg11)
    } else {
        (PlaneFormat::Bc7, PlaneFormat::Bc5)
    };
    encode(&mut impostor.albedo, colour);
    encode(&mut impostor.normal, normal);
    encode(&mut impostor.surface, colour);
}

// --- The packed output: what the cache holds for one impostor ---

/// The bake's counters and then the `MIMP` bytes.
fn pack(stats: &ImpostorStats, impostor: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.u32(stats.frames);
    w.u16(stats.frame_px);
    w.u32(stats.atlas_px);
    w.u8(stats.levels);
    w.u32(stats.triangles);
    w.f32(stats.coverage);
    w.u32(stats.empty_frames);
    let mut out = w.finish();
    out.extend(impostor);
    out
}

fn unpack(bytes: &[u8]) -> Result<(ImpostorStats, Vec<u8>), String> {
    let mut r = Reader::new(bytes, "cached impostor");
    let e = |e: euc_asset_format::FormatError| e.to_string();
    let stats = ImpostorStats {
        frames: r.u32().map_err(e)?,
        frame_px: r.u16().map_err(e)?,
        atlas_px: r.u32().map_err(e)?,
        levels: r.u8().map_err(e)?,
        triangles: r.u32().map_err(e)?,
        coverage: r.f32().map_err(e)?,
        empty_frames: r.u32().map_err(e)?,
    };
    let impostor = r.take(r.remaining()).map_err(e)?.to_vec();
    // The cache checks an entry's hash on every read; this checks that it is an impostor.
    Impostor::decode(&impostor).map_err(|e| e.to_string())?;
    Ok((stats, impostor))
}

// The declared ranges of the two settings sit inside what the format allows.
const _: () = assert!(MIN_FRAMES <= 4 && MAX_FRAMES >= 32);
