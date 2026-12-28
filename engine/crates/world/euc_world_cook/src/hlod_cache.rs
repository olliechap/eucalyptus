//! The cached HLOD cook: each proxy is a cook step ([`euc_ddc::CookStep`]) keyed by what it is
//! built from, so a cook reads the proxies nothing changed under from the derived-data cache and
//! rebuilds only the chain of proxies above an edit.
//!
//! A proxy's step has these inputs, and so this key:
//!
//! - `recipe`: the grid, the world's id, the cell, the settings, whether objects with an
//!   impostor are placed or merged, and every object placed in the cell's children with its
//!   transform, its materials, its impostor asset and the **content hash** of its cooked mesh. The mesh bytes are not an input: the step reads them through [`HlodMeshes`] and
//!   refuses bytes that do not hash to what the recipe names, so the output is still a function
//!   of the key, and a cache hit reads no mesh at all. With atlases on (WPART-16) the recipe
//!   adds the atlas side, the texture cook's version and the **content hash** of each object's
//!   cooked materials and their textures, read through [`HlodMaterials`] and checked the same
//!   way; an edit to a texture rebuilds the chain above every object that uses it.
//! - `child.<cell>`: each child's packed proxy, as the cache holds it. Below the impostor level
//!   a cell with impostor objects under it has two steps, with the two values of the recipe's
//!   flag: the proxy that is shown and the proxy its parent is built from.
//!
//! An edit to one object changes the recipe of the proxy above its cell. That proxy is cooked
//! again, its bytes change, and so does the `child` input of the proxy above it, up to the top
//! of the grid: one chain. Every other proxy keeps its key and is a cache hit. If the edit
//! leaves a proxy's bytes as they were (the object was too small to be in it), the chain stops
//! there.
//!
//! The simplifier is third-party floating-point code, so the step is keyed per kind of host
//! ([`Determinism::PerHost`]): one host never serves another's proxies from a shared cache.

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::TEXTURE_PROCESSOR_VERSION;
use euc_ddc::{CookCtx, CookStep, Determinism, StepError, StepInputs, StepRunner};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_world::{CellId, GridDesc, HlodDesc};

use crate::hlod::{
    build_proxy, check_inputs, hlod_asset_ids, walk_levels, HlodBuild, HlodError, HlodMeshes,
    HlodProxy, HlodProxyStats, HlodSettings, HlodSource, ProxyInput,
};
use crate::hlod_atlas::HlodMaterials;

/// The name of the proxy step in cache keys and cook reports.
pub const HLOD_STEP_NAME: &str = "euc.world.hlod_proxy";
/// The proxy step's version. Bump it on any change to a proxy's bytes for the same inputs.
///
/// 3: MHLD v3 descriptors, baked material atlases in the packed proxy (WPART-16).
/// 4: atlases with thinner padding or a larger side when crowded, fewer levels, and small
/// triangles baked (WPART-45).
pub const HLOD_STEP_VERSION: u32 = 4;

/// Cooks a world's HLOD proxies through the derived-data cache.
#[derive(Clone, Copy)]
pub struct HlodCooker<'a> {
    pub grid: &'a GridDesc,
    /// The world's asset id; the proxies are its sub-assets.
    pub world: AssetId,
    pub meshes: &'a dyn HlodMeshes,
    /// The cooked materials atlases are baked from; [`crate::NoHlodMaterials`] when
    /// `settings.atlas_px` is 0.
    pub materials: &'a dyn HlodMaterials,
    pub settings: HlodSettings,
    /// The cook's step runner (`Cooker::step_runner`): its cache, local and shared, its
    /// double-cook sample and its host tag.
    pub runner: &'a StepRunner,
    /// Threads that cook the cells of one level side by side. The proxies never depend on it.
    pub workers: usize,
}

/// Result of [`HlodCooker::cook`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HlodCook {
    /// Every proxy, in manifest order: the same as [`crate::build_hlod`] gives.
    pub build: HlodBuild,
    /// The cells whose proxy step was cooked this time, in manifest order.
    pub rebuilt: Vec<CellId>,
    /// Proxy steps answered from the cache. A cell below the impostor level with impostor
    /// objects under it has two steps.
    pub cached: u32,
    /// Proxy steps the double-cook sample cooked a second time and found the same.
    pub verified: u32,
    /// Every proxy step, in manifest order (a cell's two steps, when it has two, merged one
    /// first): what it was keyed on, for [`rebuild_reasons`] on the next cook.
    pub steps: Vec<HlodStepRecord>,
}

/// One proxy step of a cook: the hashes of what it was keyed on and of what it gave. Kept
/// between cooks ([`HlodCookRecord`]) to tell why a step was cooked again (WPART-28).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HlodStepRecord {
    pub cell: CellId,
    /// Whether objects with an impostor were placed as impostors (`true`) or merged. A cell
    /// below the impostor level with impostor objects under it has a step of each.
    pub impostors: bool,
    /// The hash of the recipe: the grid, the world, the cell, the settings and every object
    /// placed in the cell's children.
    pub recipe: ContentHash,
    /// Each child proxy the step was built from, with the hash of its packed bytes, in cell
    /// order.
    pub children: Vec<(CellId, ContentHash)>,
    /// The hash of the packed proxy.
    pub output: ContentHash,
    pub cache_hit: bool,
}

/// Why a proxy step was cooked instead of read from the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebuildReason {
    /// The previous cook had no such step: the first cook, or a cell that gained content.
    New,
    /// The objects in the cell's children, the settings or the grid changed.
    Recipe,
    /// A child proxy changed, was added or went away: these cells.
    Children(Vec<CellId>),
    /// The inputs are those of the previous cook, so the cache did not hold the step: it was
    /// evicted or cleared, or the step's version or this host's tag changed.
    NotCached,
}

impl std::fmt::Display for RebuildReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RebuildReason::New => f.write_str("new"),
            RebuildReason::Recipe => f.write_str("its objects or settings changed"),
            RebuildReason::Children(cells) => {
                f.write_str("child proxies changed:")?;
                for cell in cells {
                    write!(f, " {cell}")?;
                }
                Ok(())
            }
            RebuildReason::NotCached => f.write_str("same inputs, not in the cache"),
        }
    }
}

/// A rebuilt step and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HlodRebuild {
    pub cell: CellId,
    pub impostors: bool,
    pub reason: RebuildReason,
}

/// Why each step of `now` that was cooked (not a cache hit) was cooked, against the steps of
/// the `previous` cook of the same world, in `now`'s order.
pub fn rebuild_reasons(previous: &[HlodStepRecord], now: &[HlodStepRecord]) -> Vec<HlodRebuild> {
    let before: std::collections::BTreeMap<(CellId, bool), &HlodStepRecord> = previous
        .iter()
        .map(|step| ((step.cell, step.impostors), step))
        .collect();
    now.iter()
        .filter(|step| !step.cache_hit)
        .map(|step| {
            let reason = match before.get(&(step.cell, step.impostors)) {
                None => RebuildReason::New,
                Some(old) if old.recipe != step.recipe => RebuildReason::Recipe,
                Some(old) if old.children != step.children => {
                    let mut cells: Vec<CellId> = old
                        .children
                        .iter()
                        .filter(|child| !step.children.contains(child))
                        .chain(
                            step.children
                                .iter()
                                .filter(|child| !old.children.contains(child)),
                        )
                        .map(|(cell, _)| *cell)
                        .collect();
                    cells.sort_unstable();
                    cells.dedup();
                    RebuildReason::Children(cells)
                }
                Some(_) => RebuildReason::NotCached,
            };
            HlodRebuild {
                cell: step.cell,
                impostors: step.impostors,
                reason,
            }
        })
        .collect()
}

/// The steps of a world's last HLOD cook, as the command keeps them between cooks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HlodCookRecord {
    pub world: AssetId,
    pub steps: Vec<HlodStepRecord>,
}

/// The first four bytes of an encoded [`HlodCookRecord`].
const RECORD_MAGIC: [u8; 4] = *b"MHRC";
const RECORD_VERSION: u16 = 1;

impl HlodCookRecord {
    /// `magic "MHRC", version u16, world u128, step_count u32`, then per step: cell u64,
    /// impostors u8, recipe \[32\], output \[32\], child_count u32, child_count × (cell u64, hash
    /// \[32\]); little-endian. A cache file, not shipped.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&RECORD_MAGIC);
        out.extend_from_slice(&RECORD_VERSION.to_le_bytes());
        out.extend_from_slice(&self.world.0.to_le_bytes());
        out.extend_from_slice(&(self.steps.len() as u32).to_le_bytes());
        for step in &self.steps {
            out.extend_from_slice(&step.cell.to_bits().to_le_bytes());
            out.push(u8::from(step.impostors));
            out.extend_from_slice(&step.recipe.0);
            out.extend_from_slice(&step.output.0);
            out.extend_from_slice(&(step.children.len() as u32).to_le_bytes());
            for (cell, hash) in &step.children {
                out.extend_from_slice(&cell.to_bits().to_le_bytes());
                out.extend_from_slice(&hash.0);
            }
        }
        out
    }

    /// Reads [`Self::encode`]'s bytes, refusing anything else without panicking. The steps
    /// read back as cooked, not cache hits.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut cursor = Cursor { bytes, at: 0 };
        if cursor.take(4)? != RECORD_MAGIC {
            return Err("not an HLOD cook record".into());
        }
        let version = u16::from_le_bytes(cursor.array()?);
        if version != RECORD_VERSION {
            return Err(format!(
                "record version {version}, and this build reads {RECORD_VERSION}"
            ));
        }
        let world = AssetId(u128::from_le_bytes(cursor.array()?));
        let count = cursor.u32()?;
        let mut steps = Vec::new();
        for _ in 0..count {
            let cell = CellId::from_bits(u64::from_le_bytes(cursor.array()?));
            let impostors = match cursor.take(1)?[0] {
                0 => false,
                1 => true,
                _ => return Err("a step's impostor flag is not 0 or 1".into()),
            };
            let recipe = ContentHash(cursor.array()?);
            let output = ContentHash(cursor.array()?);
            let children_count = cursor.u32()?;
            let mut children = Vec::new();
            for _ in 0..children_count {
                let child = CellId::from_bits(u64::from_le_bytes(cursor.array()?));
                children.push((child, ContentHash(cursor.array()?)));
            }
            steps.push(HlodStepRecord {
                cell,
                impostors,
                recipe,
                children,
                output,
                cache_hit: false,
            });
        }
        if cursor.at != bytes.len() {
            return Err("bytes after the last step".into());
        }
        Ok(Self { world, steps })
    }
}

/// What a step reports beside its proxy.
#[derive(Clone)]
struct Ran {
    cache_hit: bool,
    verified: bool,
    record: HlodStepRecord,
}

impl HlodCooker<'_> {
    /// Cooks the HLOD proxy of every cell at level 1 and above that has an object below it,
    /// reading from the cache whatever it holds.
    pub fn cook(&self, sources: &[HlodSource]) -> Result<HlodCook, HlodError> {
        let by_parent = check_inputs(self.grid, sources, &self.settings)?;
        let step = ProxyStep {
            meshes: self.meshes,
            materials: self.materials,
        };
        let level = self.settings.impostor_level;
        let done = walk_levels(
            self.grid,
            &by_parent,
            level,
            self.workers,
            &|cell, input| {
                let recipe = encode_recipe(self, cell, input);
                let children = packed_children(input);
                let output = self
                    .runner
                    .run(&step, &step_inputs(&recipe, &children))
                    .map_err(|e| step_error(cell, e))?;
                let proxy = unpack(self.world, cell, &output.bytes)
                    .map_err(|reason| HlodError::Cache(format!("the proxy of {cell}: {reason}")))?;
                let record = HlodStepRecord {
                    cell,
                    impostors: input.impostors,
                    recipe: ContentHash::of(&recipe),
                    children: input
                        .children
                        .iter()
                        .zip(&children)
                        .map(|(child, (_, packed))| (child.cell, ContentHash::of(packed)))
                        .collect(),
                    output: ContentHash::of(&output.bytes),
                    cache_hit: output.cache_hit,
                };
                let ran = Ran {
                    cache_hit: output.cache_hit,
                    verified: output.verified == Some(true),
                    record,
                };
                Ok((proxy, ran))
            },
        )?;
        let mut cook = HlodCook::default();
        for walked in done {
            // A cell with two steps is rebuilt if either was cooked.
            if walked.ran.iter().any(|ran| !ran.cache_hit) {
                cook.rebuilt.push(walked.cell);
            }
            for ran in &walked.ran {
                cook.cached += u32::from(ran.cache_hit);
                cook.verified += u32::from(ran.verified);
            }
            let mut records: Vec<HlodStepRecord> =
                walked.ran.iter().map(|ran| ran.record.clone()).collect();
            records.sort_by_key(|record| record.impostors);
            cook.steps.extend(records);
            cook.build.proxies.extend(walked.shown);
        }
        Ok(cook)
    }

    /// Cooks every proxy step twice past the cache, with one worker and then with several, and
    /// returns the cells whose two cooks differ, in manifest order: none, for a cook that is a
    /// function of its inputs. The cache is read and filled as [`cook`](Self::cook) does, to
    /// give each step its children.
    pub fn double_cook(&self, sources: &[HlodSource]) -> Result<Vec<CellId>, HlodError> {
        let by_parent = check_inputs(self.grid, sources, &self.settings)?;
        let step = ProxyStep {
            meshes: self.meshes,
            materials: self.materials,
        };
        let level = self.settings.impostor_level;
        let done = walk_levels(
            self.grid,
            &by_parent,
            level,
            self.workers,
            &|cell, input| {
                let recipe = encode_recipe(self, cell, input);
                let children = packed_children(input);
                let inputs = step_inputs(&recipe, &children);
                let twice = self
                    .runner
                    .double_cook(&step, &inputs)
                    .map_err(|e| step_error(cell, e))?;
                let output = self
                    .runner
                    .run(&step, &inputs)
                    .map_err(|e| step_error(cell, e))?;
                let proxy = unpack(self.world, cell, &output.bytes)
                    .map_err(|reason| HlodError::Cache(format!("the proxy of {cell}: {reason}")))?;
                Ok((proxy, twice.same()))
            },
        )?;
        Ok(done
            .into_iter()
            .filter(|walked| walked.ran.iter().any(|same| !same))
            .map(|walked| walked.cell)
            .collect())
    }
}

fn step_error(cell: CellId, error: StepError) -> HlodError {
    match error {
        StepError::Failed { reason, .. } => HlodError::Step { cell, reason },
        StepError::NonDeterministic { .. } => HlodError::NotDeterministic {
            cell,
            detail: error.to_string(),
        },
        StepError::Ddc(error) => HlodError::Cache(error.to_string()),
    }
}

/// Each child's input name and packed proxy, in cell order.
fn packed_children(input: &ProxyInput<'_>) -> Vec<(String, Vec<u8>)> {
    input
        .children
        .iter()
        .map(|child| (child_name(child.cell), pack(Some(child))))
        .collect()
}

fn child_name(cell: CellId) -> String {
    format!("child.{:016x}", cell.to_bits())
}

fn step_inputs<'a>(recipe: &'a [u8], children: &'a [(String, Vec<u8>)]) -> StepInputs<'a> {
    let mut inputs = StepInputs::new().with("recipe", recipe);
    for (name, bytes) in children {
        inputs = inputs.with(name, bytes);
    }
    inputs
}

/// One proxy as a cook step. The meshes and materials it reads through `meshes` and
/// `materials` are named by content hash in its recipe and checked against it, so the fields
/// are not inputs the key misses.
struct ProxyStep<'a> {
    meshes: &'a dyn HlodMeshes,
    materials: &'a dyn HlodMaterials,
}

impl CookStep for ProxyStep<'_> {
    fn name(&self) -> &'static str {
        HLOD_STEP_NAME
    }

    fn version(&self) -> u32 {
        HLOD_STEP_VERSION
    }

    fn determinism(&self) -> Determinism {
        Determinism::PerHost
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let recipe = decode_recipe(ctx.input("recipe")?)?;
        let mut children = Vec::new();
        for name in ctx.input_names() {
            let Some(hex) = name.strip_prefix("child.") else {
                continue;
            };
            let cell = u64::from_str_radix(hex, 16)
                .map(CellId::from_bits)
                .map_err(|_| format!("the input {name:?} does not name a cell"))?;
            let child = unpack(recipe.world, cell, ctx.input(name)?)
                .map_err(|reason| format!("the proxy of {cell}: {reason}"))?
                .ok_or_else(|| format!("the proxy of {cell} is empty"))?;
            children.push(child);
        }
        let input = ProxyInput {
            sources: recipe.sources.iter().collect(),
            children: children.iter().collect(),
            impostors: recipe.impostors,
        };
        let proxy = build_proxy(
            &recipe.grid,
            recipe.world,
            recipe.cell,
            &input,
            self.meshes,
            self.materials,
            &recipe.settings,
        )
        .map_err(|e| e.to_string())?;
        Ok(pack(proxy.as_ref()))
    }
}

// --- The packed proxy: what the cache holds for one cell ---

const PACK_HEADER: usize = 48;

/// A proxy as one run of bytes: its ten counters, its descriptor's and its atlas's lengths, its
/// descriptor, its atlas and its mesh. A cell with no proxy packs to nothing.
fn pack(proxy: Option<&HlodProxy>) -> Vec<u8> {
    let Some(proxy) = proxy else {
        return Vec::new();
    };
    let stats = proxy.stats;
    let mut out = Vec::with_capacity(
        PACK_HEADER + proxy.desc_bytes.len() + proxy.atlas.len() + proxy.mesh.len(),
    );
    for value in [
        stats.direct_sources,
        stats.skipped_small,
        stats.child_proxies,
        stats.triangles_in,
        stats.triangles_out,
        stats.impostors,
        stats.charts,
        stats.texels_baked,
        stats.texels_unmatched,
        stats.atlas_padding,
        proxy.desc_bytes.len() as u32,
        proxy.atlas.len() as u32,
    ] {
        out.extend(value.to_le_bytes());
    }
    out.extend(&proxy.desc_bytes);
    out.extend(&proxy.atlas);
    out.extend(&proxy.mesh);
    out
}

fn unpack(world: AssetId, cell: CellId, bytes: &[u8]) -> Result<Option<HlodProxy>, String> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut cursor = Cursor { bytes, at: 0 };
    let mut counters = [0u32; 12];
    for counter in &mut counters {
        *counter = cursor.u32()?;
    }
    let desc_bytes = cursor.take(counters[10] as usize)?.to_vec();
    let atlas = cursor.take(counters[11] as usize)?.to_vec();
    let mesh = bytes[cursor.at..].to_vec();
    let desc = HlodDesc::decode(&desc_bytes).map_err(|e| e.to_string())?;
    let (mesh_id, desc_id) = hlod_asset_ids(world, cell);
    let own_mesh = if mesh.is_empty() {
        AssetId::NONE
    } else {
        mesh_id
    };
    let atlas_id = crate::hlod_atlas_id(world, cell);
    let own_atlas = if atlas.is_empty() {
        AssetId::NONE
    } else {
        atlas_id
    };
    if desc.cell != cell || desc.mesh != own_mesh || desc.atlas != own_atlas {
        return Err("it is another cell's proxy".into());
    }
    Ok(Some(HlodProxy {
        cell,
        mesh_id,
        desc_id,
        mesh,
        desc_bytes,
        atlas_id,
        atlas,
        desc,
        stats: HlodProxyStats {
            direct_sources: counters[0],
            skipped_small: counters[1],
            child_proxies: counters[2],
            triangles_in: counters[3],
            triangles_out: counters[4],
            impostors: counters[5],
            charts: counters[6],
            texels_baked: counters[7],
            texels_unmatched: counters[8],
            atlas_padding: counters[9],
        },
    }))
}

// --- The recipe: everything a proxy is built from but its children ---

struct Recipe {
    grid: GridDesc,
    world: AssetId,
    cell: CellId,
    settings: HlodSettings,
    /// Whether objects with an impostor are placed, not merged.
    impostors: bool,
    sources: Vec<HlodSource>,
}

/// The recipe's bytes. Every field is fixed-size or length-prefixed, and sources are in guid
/// order, so one set of inputs has one recipe.
///
/// The impostor level is not in it, only whether this proxy places impostors: moving the level
/// keeps every proxy it does not change. Material hashes are in it only with atlases on, so a
/// material edit rebuilds no proxy that does not bake from it.
fn encode_recipe(cooker: &HlodCooker<'_>, cell: CellId, input: &ProxyInput<'_>) -> Vec<u8> {
    let sources = &input.sources;
    let mut out = Vec::with_capacity(96 + sources.len() * 176);
    let grid = cooker.grid;
    out.extend(grid.leaf_size_m.to_le_bytes());
    out.push(grid.levels);
    out.extend(grid.world_half_extent_m.to_le_bytes());
    out.extend(grid.slab_height_m.to_le_bytes());
    out.extend(cooker.world.to_bytes());
    out.extend(cell.to_bits().to_le_bytes());
    out.extend(cooker.settings.max_triangles.to_le_bytes());
    out.extend(cooker.settings.max_error.to_le_bytes());
    out.extend(cooker.settings.min_size_ratio.to_le_bytes());
    out.extend(cooker.settings.atlas_px.to_le_bytes());
    // The atlas's textures are the texture cook's bytes.
    let texture_version = if cooker.settings.atlas_px > 0 {
        TEXTURE_PROCESSOR_VERSION
    } else {
        0
    };
    out.extend(texture_version.to_le_bytes());
    out.push(u8::from(input.impostors));
    out.extend((sources.len() as u32).to_le_bytes());
    for source in sources {
        out.extend(source.guid.to_le_bytes());
        out.extend(source.cell.to_bits().to_le_bytes());
        out.extend(source.mesh.to_bytes());
        out.extend(source.mesh_hash.0);
        let p = source.position.0;
        for value in [p.x, p.y, p.z] {
            out.extend(value.to_le_bytes());
        }
        let (r, s) = (source.rotation, source.scale);
        for value in [r.x, r.y, r.z, r.w, s.x, s.y, s.z] {
            out.extend(value.to_le_bytes());
        }
        out.extend((source.materials.len() as u32).to_le_bytes());
        for material in &source.materials {
            out.extend(material.to_bytes());
        }
        // The zero id is no asset, so it can stand for none.
        out.extend(source.impostor.unwrap_or(AssetId::NONE).to_bytes());
        let hashes: &[ContentHash] = if cooker.settings.atlas_px > 0 {
            &source.material_hashes
        } else {
            &[]
        };
        out.extend((hashes.len() as u32).to_le_bytes());
        for hash in hashes {
            out.extend(hash.0);
        }
    }
    out
}

fn decode_recipe(bytes: &[u8]) -> Result<Recipe, String> {
    let mut c = Cursor { bytes, at: 0 };
    let grid = GridDesc {
        leaf_size_m: c.f64()?,
        levels: c.take(1)?[0],
        world_half_extent_m: c.f64()?,
        slab_height_m: c.f64()?,
    };
    let world = c.asset()?;
    let cell = CellId::from_bits(c.u64()?);
    let settings = HlodSettings {
        max_triangles: c.u32()?,
        max_error: c.f32()?,
        min_size_ratio: c.f32()?,
        atlas_px: u16::from_le_bytes(c.array()?),
        // Not read by a single proxy's build: the flag below is.
        ..HlodSettings::default()
    };
    // The texture cook's version: a key, not read.
    c.u32()?;
    let impostors = c.take(1)?[0] != 0;
    let count = c.u32()?;
    let mut sources = Vec::new();
    for _ in 0..count {
        let guid = c.u64()?;
        let source_cell = CellId::from_bits(c.u64()?);
        let mesh = c.asset()?;
        let mut hash = [0u8; 32];
        hash.copy_from_slice(c.take(32)?);
        let position = WorldPos(DVec3::new(c.f64()?, c.f64()?, c.f64()?));
        let rotation = Quat {
            x: c.f32()?,
            y: c.f32()?,
            z: c.f32()?,
            w: c.f32()?,
        };
        let scale = Vec3::new(c.f32()?, c.f32()?, c.f32()?);
        let materials = (0..c.u32()?)
            .map(|_| c.asset())
            .collect::<Result<Vec<_>, _>>()?;
        let impostor = Some(c.asset()?).filter(|asset| *asset != AssetId::NONE);
        let material_hashes = (0..c.u32()?)
            .map(|_| c.array().map(ContentHash))
            .collect::<Result<Vec<_>, _>>()?;
        sources.push(HlodSource {
            guid,
            cell: source_cell,
            mesh,
            mesh_hash: ContentHash(hash),
            position,
            rotation,
            scale,
            materials,
            material_hashes,
            impostor,
        });
    }
    if c.at != bytes.len() {
        return Err("the recipe has bytes after its last object".into());
    }
    Ok(Recipe {
        grid,
        world,
        cell,
        settings,
        impostors,
        sources,
    })
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len());
        let end = end.ok_or_else(|| "it ends early".to_string())?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.array().map(u64::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32, String> {
        self.array().map(f32::from_le_bytes)
    }

    fn f64(&mut self) -> Result<f64, String> {
        self.array().map(f64::from_le_bytes)
    }

    fn asset(&mut self) -> Result<AssetId, String> {
        self.array().map(AssetId::from_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    const WORLD: AssetId = AssetId(0xE0C4_1157);

    fn cell() -> CellId {
        CellId::new(1, 3, 5, 0).unwrap()
    }

    fn proxy() -> HlodProxy {
        let (mesh_id, desc_id) = hlod_asset_ids(WORLD, cell());
        let desc = HlodDesc {
            cell: cell(),
            mesh: mesh_id,
            source_count: 3,
            triangle_count: 12,
            error_m: 0.25,
            bounds_min: [-1.0, 0.0, -1.0],
            bounds_max: [1.0, 2.0, 1.0],
            materials: vec![AssetId::NONE],
            impostors: Vec::new(),
            atlas: AssetId::NONE,
            atlas_px: 0,
            emissive_scale: 0.0,
        };
        HlodProxy {
            cell: cell(),
            mesh_id,
            desc_id,
            // `unpack` does not read the mesh; the cache's hash vouches for it.
            mesh: b"MSH2 stand-in mesh bytes".to_vec(),
            desc_bytes: desc.encode().unwrap(),
            atlas_id: crate::hlod_atlas_id(WORLD, cell()),
            atlas: Vec::new(),
            desc,
            stats: HlodProxyStats {
                direct_sources: 3,
                skipped_small: 1,
                child_proxies: 0,
                triangles_in: 40,
                triangles_out: 12,
                impostors: 0,
                charts: 0,
                texels_baked: 0,
                texels_unmatched: 0,
                atlas_padding: 0,
            },
        }
    }

    #[test]
    fn a_packed_proxy_unpacks_to_itself() {
        let proxy = proxy();
        let packed = pack(Some(&proxy));
        assert_eq!(unpack(WORLD, cell(), &packed), Ok(Some(proxy)));
        assert_eq!(unpack(WORLD, cell(), &[]), Ok(None));
    }

    #[test]
    fn a_packed_atlas_proxy_unpacks_to_itself_and_its_atlas_must_be_its_own() {
        let mut proxy = proxy();
        proxy.desc.materials.clear();
        proxy.desc.atlas = crate::hlod_atlas_id(WORLD, cell());
        proxy.desc.atlas_px = 64;
        proxy.stats.atlas_padding = 2;
        proxy.desc_bytes = proxy.desc.encode().unwrap();
        proxy.atlas = b"MHAT stand-in".to_vec();
        proxy.stats.charts = 9;
        proxy.stats.texels_baked = 3000;
        proxy.stats.texels_unmatched = 2;
        let packed = pack(Some(&proxy));
        assert_eq!(unpack(WORLD, cell(), &packed), Ok(Some(proxy.clone())));
        // A descriptor that names an atlas with none packed beside it.
        let mut bare = proxy.clone();
        bare.atlas.clear();
        assert!(unpack(WORLD, cell(), &pack(Some(&bare))).is_err());
    }

    #[test]
    fn damaged_packed_proxies_are_refused_without_a_panic() {
        let proxy = proxy();
        let good = pack(Some(&proxy));
        let mesh_at = good.len() - proxy.mesh.len();
        // Cut anywhere before the mesh: the header or the descriptor is short.
        for len in 1..mesh_at {
            assert!(unpack(WORLD, cell(), &good[..len]).is_err(), "length {len}");
        }
        // Random damage anywhere: refused or read, never a panic.
        let mut rng = Rng::stream(0x4D9C, StreamId(3));
        for case in 0..20_000u32 {
            let mut bytes = good.clone();
            if case % 4 == 0 {
                bytes = (0..rng.range_u32(0..300))
                    .map(|_| rng.next_u32() as u8)
                    .collect();
            } else {
                for _ in 0..rng.range_u32(1..5) {
                    let at = rng.range_u32(0..bytes.len() as u32) as usize;
                    bytes[at] = rng.next_u32() as u8;
                }
            }
            let _ = unpack(WORLD, cell(), &bytes);
        }
    }

    #[test]
    fn crafted_packed_proxies_are_refused() {
        let proxy = proxy();
        let good = pack(Some(&proxy));
        // A descriptor length past the end, and the largest one.
        for len in [good.len() as u32, u32::MAX] {
            let mut bytes = good.clone();
            bytes[40..44].copy_from_slice(&len.to_le_bytes());
            assert!(unpack(WORLD, cell(), &bytes).is_err(), "{len}");
        }
        // Another cell's proxy, or another world's, under this cell.
        let other = CellId::new(1, 4, 5, 0).unwrap();
        assert_eq!(
            unpack(WORLD, other, &good),
            Err("it is another cell's proxy".into())
        );
        assert!(unpack(AssetId(7), cell(), &good).is_err());
        // A mesh beside a descriptor that says there is none.
        let mut impostors_only = proxy.clone();
        impostors_only.desc.mesh = AssetId::NONE;
        impostors_only.desc.materials.clear();
        impostors_only.desc.triangle_count = 0;
        impostors_only.desc.impostors = vec![euc_world::HlodImpostor {
            asset: AssetId(55),
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }];
        impostors_only.desc_bytes = impostors_only.desc.encode().unwrap();
        assert!(unpack(WORLD, cell(), &pack(Some(&impostors_only))).is_err());
        // Header only, no descriptor.
        assert!(unpack(WORLD, cell(), &good[..PACK_HEADER]).is_err());
    }

    #[test]
    fn a_cook_record_round_trips_and_refuses_damage() {
        let hash = |b: u8| ContentHash([b; 32]);
        let record = HlodCookRecord {
            world: WORLD,
            steps: vec![
                HlodStepRecord {
                    cell: cell(),
                    impostors: false,
                    recipe: hash(1),
                    children: vec![],
                    output: hash(2),
                    cache_hit: false,
                },
                HlodStepRecord {
                    cell: CellId::new(2, 1, 2, 0).unwrap(),
                    impostors: true,
                    recipe: hash(3),
                    children: vec![(cell(), hash(2))],
                    output: hash(4),
                    cache_hit: false,
                },
            ],
        };
        let bytes = record.encode();
        assert_eq!(HlodCookRecord::decode(&bytes), Ok(record));
        for len in 0..bytes.len() {
            assert!(
                HlodCookRecord::decode(&bytes[..len]).is_err(),
                "length {len}"
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(HlodCookRecord::decode(&longer).is_err());
        let mut flag = bytes.clone();
        flag[4 + 2 + 16 + 4 + 8] = 2;
        assert!(HlodCookRecord::decode(&flag).is_err());
    }

    #[test]
    fn rebuild_reasons_tell_new_recipe_children_and_eviction_apart() {
        let hash = |b: u8| ContentHash([b; 32]);
        let leaf = |x: u32| CellId::new(1, x, 0, 0).unwrap();
        let top = CellId::new(2, 0, 0, 0).unwrap();
        let step = |cell, recipe, children: Vec<(CellId, ContentHash)>, hit| HlodStepRecord {
            cell,
            impostors: true,
            recipe: hash(recipe),
            children,
            output: hash(0),
            cache_hit: hit,
        };
        let before = vec![
            step(leaf(0), 1, vec![], false),
            step(leaf(1), 2, vec![], false),
            step(
                top,
                3,
                vec![(leaf(0), hash(10)), (leaf(1), hash(11))],
                false,
            ),
        ];
        let now = vec![
            step(leaf(0), 9, vec![], false),
            step(leaf(1), 2, vec![], true),
            step(leaf(2), 4, vec![], false),
            step(
                top,
                3,
                vec![
                    (leaf(0), hash(12)),
                    (leaf(1), hash(11)),
                    (leaf(2), hash(13)),
                ],
                false,
            ),
        ];
        let reasons: Vec<_> = rebuild_reasons(&before, &now)
            .into_iter()
            .map(|r| (r.cell, r.reason))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (leaf(0), RebuildReason::Recipe),
                (leaf(2), RebuildReason::New),
                (top, RebuildReason::Children(vec![leaf(0), leaf(2)])),
            ]
        );
        // The same inputs, cooked again: the cache lost them.
        let again: Vec<_> = before
            .iter()
            .cloned()
            .map(|mut s| {
                s.cache_hit = false;
                s
            })
            .collect();
        assert!(rebuild_reasons(&before, &again)
            .iter()
            .all(|r| r.reason == RebuildReason::NotCached));
    }
}
