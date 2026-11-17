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
//!   of the key, and a cache hit reads no mesh at all.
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
use euc_ddc::{CookCtx, CookStep, Determinism, StepError, StepInputs, StepRunner};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_world::{CellId, GridDesc, HlodDesc};

use crate::hlod::{
    build_proxy, check_inputs, hlod_asset_ids, walk_levels, HlodBuild, HlodError, HlodMeshes,
    HlodProxy, HlodProxyStats, HlodSettings, HlodSource, ProxyInput,
};

/// The name of the proxy step in cache keys and cook reports.
pub const HLOD_STEP_NAME: &str = "euc.world.hlod_proxy";
/// The proxy step's version. Bump it on any change to a proxy's bytes for the same inputs.
pub const HLOD_STEP_VERSION: u32 = 2;

/// Cooks a world's HLOD proxies through the derived-data cache.
#[derive(Clone, Copy)]
pub struct HlodCooker<'a> {
    pub grid: &'a GridDesc,
    /// The world's asset id; the proxies are its sub-assets.
    pub world: AssetId,
    pub meshes: &'a dyn HlodMeshes,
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
}

/// What a step reports beside its proxy.
#[derive(Clone, Copy)]
struct Ran {
    cache_hit: bool,
    verified: bool,
}

impl HlodCooker<'_> {
    /// Cooks the HLOD proxy of every cell at level 1 and above that has an object below it,
    /// reading from the cache whatever it holds.
    pub fn cook(&self, sources: &[HlodSource]) -> Result<HlodCook, HlodError> {
        let by_parent = check_inputs(self.grid, sources, &self.settings)?;
        let step = ProxyStep {
            meshes: self.meshes,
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
                let ran = Ran {
                    cache_hit: output.cache_hit,
                    verified: output.verified == Some(true),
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

/// One proxy as a cook step. The meshes it reads through `meshes` are named by content hash in
/// its recipe and checked against it, so the field is not an input the key misses.
struct ProxyStep<'a> {
    meshes: &'a dyn HlodMeshes,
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
            &recipe.settings,
        )
        .map_err(|e| e.to_string())?;
        Ok(pack(proxy.as_ref()))
    }
}

// --- The packed proxy: what the cache holds for one cell ---

const PACK_HEADER: usize = 28;

/// A proxy as one run of bytes: its six counters, its descriptor's length, its descriptor and
/// its mesh. A cell with no proxy packs to nothing.
fn pack(proxy: Option<&HlodProxy>) -> Vec<u8> {
    let Some(proxy) = proxy else {
        return Vec::new();
    };
    let stats = proxy.stats;
    let mut out = Vec::with_capacity(PACK_HEADER + proxy.desc_bytes.len() + proxy.mesh.len());
    for value in [
        stats.direct_sources,
        stats.skipped_small,
        stats.child_proxies,
        stats.triangles_in,
        stats.triangles_out,
        stats.impostors,
        proxy.desc_bytes.len() as u32,
    ] {
        out.extend(value.to_le_bytes());
    }
    out.extend(&proxy.desc_bytes);
    out.extend(&proxy.mesh);
    out
}

fn unpack(world: AssetId, cell: CellId, bytes: &[u8]) -> Result<Option<HlodProxy>, String> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut cursor = Cursor { bytes, at: 0 };
    let mut counters = [0u32; 7];
    for counter in &mut counters {
        *counter = cursor.u32()?;
    }
    let desc_bytes = cursor.take(counters[6] as usize)?.to_vec();
    let mesh = bytes[cursor.at..].to_vec();
    let desc = HlodDesc::decode(&desc_bytes).map_err(|e| e.to_string())?;
    let (mesh_id, desc_id) = hlod_asset_ids(world, cell);
    let own_mesh = if mesh.is_empty() {
        AssetId::NONE
    } else {
        mesh_id
    };
    if desc.cell != cell || desc.mesh != own_mesh {
        return Err("it is another cell's proxy".into());
    }
    Ok(Some(HlodProxy {
        cell,
        mesh_id,
        desc_id,
        mesh,
        desc_bytes,
        desc,
        stats: HlodProxyStats {
            direct_sources: counters[0],
            skipped_small: counters[1],
            child_proxies: counters[2],
            triangles_in: counters[3],
            triangles_out: counters[4],
            impostors: counters[5],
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
/// keeps every proxy it does not change.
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
        // Not read by a single proxy's build: the flag below is.
        ..HlodSettings::default()
    };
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
        sources.push(HlodSource {
            guid,
            cell: source_cell,
            mesh,
            mesh_hash: ContentHash(hash),
            position,
            rotation,
            scale,
            materials,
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
