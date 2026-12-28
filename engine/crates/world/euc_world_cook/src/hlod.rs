//! The HLOD builder: for every cell at level 1 and above with content below it, one proxy mesh
//! that stands in for that content while it is not loaded.
//!
//! The grid's levels are the HLOD levels. A cell's proxy is built from its four children: the
//! objects placed in them, and the children's own proxies, which stand for everything further
//! down. So a level 1 proxy merges the objects of its level 0 cells, a level 2 proxy merges four
//! level 1 proxies and the objects placed at level 1, and so on to the top of the grid. Each
//! proxy is merged, cut to a triangle budget with the asset pipeline's simplifier
//! ([`euc_asset_pipeline::simplify_mesh`]) and written as a regular cooked mesh, with an
//! [`HlodDesc`] that names its materials. Every level has the same budget and four times the
//! ground, so detail thins by a quarter per level, and no proxy is built from more than its own
//! children whatever the size of the world.
//!
//! From the impostor level up (level 2 by default), an object that has an impostor asset is not
//! merged: the proxy's descriptor lists where its impostor is drawn, and the mesh holds the
//! rest. This cook never bakes an impostor; geometry does, and an object only names the asset.
//! Below the impostor level a cell that has such objects is built twice: the proxy that is
//! shown, with everything merged, and the proxy its parent is built from, with the impostors
//! left as placements.
//!
//! A proxy keeps positions, normals and the first UV set, and one submesh per source material,
//! in material id order. It has no tangents, second UVs, colours, skin or blend shapes.
//!
//! With [`HlodSettings::atlas_px`] above 0 a proxy with a mesh is merged scene-aware instead
//! (WPART-16): every material goes into one group before simplification, so edges between
//! materials weld, and the proxy gets a baked material atlas ([`crate::hlod_atlas_id`], the
//! `hlod_atlas` payload). Its one submesh's first UV set is the atlas's and it names no
//! material. An object's triangles are baked from its cooked material ([`HlodMaterials`],
//! checked against [`HlodSource::material_hashes`] as meshes are), a child proxy's from the
//! child's atlas.
//!
//! Cook output is deterministic: sources are taken in guid order and children in cell order, so
//! the same world gives the same bytes whatever order its objects arrive in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{
    decode_cooked_mesh, encode_cooked_mesh, generate_normals, simplify_mesh, MeshIr,
    SimplifySettings,
};
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::{SettingValue, Values};
use euc_world::{
    hlod_origin, is_hlod_atlas_px, CellId, GridDesc, HlodDesc, HlodImpostor, PayloadRecord,
    HLOD_ATLAS_KIND, HLOD_DESC_KIND, HLOD_MESH_KIND,
};

use crate::hlod_atlas::{hlod_atlas_id, BakeSet, BakeTri, HlodMaterials};
use crate::ManifestBuilder;

/// One placed object the HLOD cook can stand in for: a static mesh with a transform.
#[derive(Clone, Debug, PartialEq)]
pub struct HlodSource {
    /// The object's persistent identity (`EntityGuid`'s value).
    pub guid: u64,
    /// The cell the object is assigned to ([`crate::assign_objects`]).
    pub cell: CellId,
    /// The object's cooked mesh.
    pub mesh: AssetId,
    /// The hash of that cooked mesh's bytes. The cook refuses a mesh whose bytes do not match,
    /// so a proxy is a function of the hashes its sources name.
    pub mesh_hash: ContentHash,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
    /// The object's materials, by the material index of the mesh's submeshes. A submesh with no
    /// index, or one past the end, gets the default material ([`AssetId::NONE`]).
    pub materials: Vec<AssetId>,
    /// The content hash of each of `materials`' cooked bytes
    /// ([`crate::HlodMaterialBytes::content_hash`]), in the same order. Read only when atlases
    /// are baked: the cook then refuses a material whose bytes do not match, as it does a mesh.
    pub material_hashes: Vec<ContentHash>,
    /// The object's impostor asset, if geometry bakes one for it. From the impostor level up
    /// the object is drawn as this impostor and left out of the merged mesh.
    pub impostor: Option<AssetId>,
}

/// Where the HLOD cook reads cooked meshes from.
pub trait HlodMeshes: Sync {
    /// The cooked bytes (`MSH2`) of `mesh`, or why there are none.
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>;
}

impl HlodMeshes for BTreeMap<AssetId, Vec<u8>> {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.get(&mesh)
            .cloned()
            .ok_or_else(|| "no such mesh".to_string())
    }
}

/// The side of a proxy's atlas when a project's settings do not say (`world.hlod_atlas_px`).
pub const HLOD_ATLAS_PX_DEFAULT: u16 = 512;

/// How proxies are built. [`HlodSettings::load`] reads a project's `world.hlod_*` settings. The
/// `Default` is for a caller with no materials to bake from: the settings' own defaults, but no
/// atlas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HlodSettings {
    /// Most triangles in one proxy (`world.hlod_max_triangles`). A hard cap.
    pub max_triangles: u32,
    /// How far the simplifier may move a surface before it stops being careful, as a share of
    /// the proxy's extent (`world.hlod_max_error`). Past it the triangle cap still holds.
    pub max_error: f32,
    /// An object smaller than this share of the proxy's cell is left out
    /// (`world.hlod_min_size_ratio`).
    pub min_size_ratio: f32,
    /// The lowest cell level whose proxy draws objects that have an impostor as impostors
    /// (`world.hlod_impostor_level`). A level above the grid's top means never.
    pub impostor_level: u8,
    /// The side of each proxy's baked material atlas, in texels (`world.hlod_atlas_px`): 0 for
    /// none, else a power of two from 64 to 4096. An atlas whose charts do not fit it gets
    /// thinner padding, then a larger side.
    pub atlas_px: u16,
}

impl Default for HlodSettings {
    fn default() -> Self {
        Self {
            max_triangles: 20_000,
            max_error: 0.005,
            min_size_ratio: 1.0 / 128.0,
            impostor_level: 2,
            atlas_px: 0,
        }
    }
}

impl HlodSettings {
    /// The project's saved values for the world partition module, relative to the project.
    pub const CONFIG_PATH: &'static str = "config/world-partition.ron";

    /// The project's `world.hlod_*` cook settings. A key that is unset or outside its declared
    /// range keeps the setting's default, [`HLOD_ATLAS_PX_DEFAULT`] for the atlas. An atlas side
    /// that is no power of two is passed on, so the cook refuses it and says why.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self {
            atlas_px: HLOD_ATLAS_PX_DEFAULT,
            ..Self::default()
        };
        let num = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| (min..=max).contains(v))
        };
        if let Some(v) = num("world.hlod_max_triangles", 256.0, 1_000_000.0) {
            out.max_triangles = v as u32;
        }
        if let Some(v) = num("world.hlod_max_error", 0.0, 0.1) {
            out.max_error = v as f32;
        }
        if let Some(v) = num("world.hlod_min_size_ratio", 0.0, 0.25) {
            out.min_size_ratio = v as f32;
        }
        if let Some(v) = num("world.hlod_impostor_level", 1.0, 16.0) {
            out.impostor_level = v as u8;
        }
        if let Some(v) = num("world.hlod_atlas_px", 0.0, 4096.0) {
            out.atlas_px = v as u16;
        }
        out
    }

    /// [`HlodSettings::from_values`] of the project's file. A missing file is one with nothing
    /// set.
    pub fn load(project: &Path) -> Result<Self, String> {
        let path = project.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self::from_values(&Values::default()))
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }
}

/// Why the HLOD cook stopped.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum HlodError {
    #[error("bad HLOD settings: {0}")]
    BadSettings(String),
    #[error("bad cell grid: {0}")]
    BadGrid(String),
    #[error("two objects have the guid {0:016x}")]
    DuplicateGuid(u64),
    #[error("object {guid:016x} is in cell {cell}, which is not in the world's grid")]
    CellOutsideGrid { guid: u64, cell: CellId },
    #[error("object {guid:016x} has a transform the cook cannot use: {reason}")]
    BadTransform { guid: u64, reason: &'static str },
    #[error("object {guid:016x}: mesh {mesh}: {reason}")]
    Mesh {
        guid: u64,
        mesh: AssetId,
        reason: String,
    },
    #[error(
        "object {guid:016x}: mesh {mesh} is not the bytes the object names \
         (it was cooked again since the object's hash was taken)"
    )]
    StaleMesh { guid: u64, mesh: AssetId },
    #[error(
        "object {guid:016x}: material {material} is not the bytes the object names \
         (it was cooked again since the object's hash was taken)"
    )]
    StaleMaterial { guid: u64, material: AssetId },
    #[error("the atlas of cell {cell} could not be baked: {reason}")]
    Atlas { cell: CellId, reason: String },
    #[error("the proxy of cell {cell} could not be built: {reason}")]
    Proxy { cell: CellId, reason: String },
    /// A proxy's cook step failed ([`crate::HlodCooker`]). The reason is the step's own error.
    #[error("the HLOD step of cell {cell} failed: {reason}")]
    Step { cell: CellId, reason: String },
    /// Two cooks of one proxy gave different bytes. Nothing was cached.
    #[error("the HLOD step of cell {cell} is not deterministic: {detail}")]
    NotDeterministic { cell: CellId, detail: String },
    #[error("the derived-data cache: {0}")]
    Cache(String),
}

/// What one proxy was built from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HlodProxyStats {
    /// Objects placed in the cell's children that are in the proxy.
    pub direct_sources: u32,
    /// Objects placed in the cell's children that were too small to keep.
    pub skipped_small: u32,
    /// Child proxies merged in.
    pub child_proxies: u32,
    /// Triangles before and after simplification.
    pub triangles_in: u32,
    pub triangles_out: u32,
    /// Objects the proxy draws as impostors.
    pub impostors: u32,
    /// Charts in the proxy's atlas; 0 without one.
    pub charts: u32,
    /// Atlas texels inside a proxy triangle that found what they stand for, and those that
    /// did not (they take their neighbours' values).
    pub texels_baked: u32,
    pub texels_unmatched: u32,
    /// Texels kept clear round each chart of the atlas: 4, or 2 or 1 when its charts only fit
    /// so; 0 without one.
    pub atlas_padding: u32,
}

/// One cell's cooked HLOD proxy.
#[derive(Clone, Debug, PartialEq)]
pub struct HlodProxy {
    pub cell: CellId,
    /// Sub-assets of the world: `hlod/<cell>/mesh` and `hlod/<cell>/desc`.
    pub mesh_id: AssetId,
    pub desc_id: AssetId,
    /// The proxy mesh, a cooked mesh (`MSH2`) with meshlets. Empty when the proxy is impostors
    /// alone.
    pub mesh: Vec<u8>,
    /// The encoded [`HlodDesc`].
    pub desc_bytes: Vec<u8>,
    /// `hlod/<cell>/atlas`, a sub-asset of the world.
    pub atlas_id: AssetId,
    /// The baked material atlas (`MHAT`); empty when the proxy has none.
    pub atlas: Vec<u8>,
    pub desc: HlodDesc,
    pub stats: HlodProxyStats,
}

/// Result of [`build_hlod`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HlodBuild {
    /// Every proxy, in manifest order ([`CellId::morton_key`]).
    pub proxies: Vec<HlodProxy>,
}

impl HlodBuild {
    pub fn proxy(&self, cell: CellId) -> Option<&HlodProxy> {
        self.proxies.iter().find(|p| p.cell == cell)
    }

    /// Lists every proxy in the world manifest: its mesh (if it has one), its descriptor and its
    /// atlas (if it has one) as payloads of its cell, its materials and impostor assets as the
    /// cell's dependencies, and its height range. An atlas proxy names no material.
    pub fn add_to_manifest(&self, manifest: &mut ManifestBuilder) {
        for proxy in &self.proxies {
            for (kind, asset, bytes) in [
                (HLOD_MESH_KIND, proxy.mesh_id, &proxy.mesh),
                (HLOD_DESC_KIND, proxy.desc_id, &proxy.desc_bytes),
                (HLOD_ATLAS_KIND, proxy.atlas_id, &proxy.atlas),
            ] {
                if bytes.is_empty() {
                    continue;
                }
                manifest.add_payload(
                    proxy.cell,
                    PayloadRecord {
                        kind,
                        layer: None,
                        asset,
                        level: 0,
                        stored_bytes: bytes.len() as u32,
                        raw_bytes: bytes.len() as u32,
                    },
                );
            }
            let impostors = proxy.desc.impostors.iter().map(|i| i.asset);
            let needs: BTreeSet<AssetId> = proxy
                .desc
                .materials
                .iter()
                .copied()
                .chain(impostors)
                .collect();
            for asset in needs {
                if asset != AssetId::NONE {
                    manifest.add_dependency(proxy.cell, asset);
                }
            }
            manifest.include_height(
                proxy.cell,
                proxy.desc.bounds_min[1],
                proxy.desc.bounds_max[1],
            );
        }
    }
}

/// The asset ids of a cell's proxy mesh and descriptor: sub-assets of `world`.
pub fn hlod_asset_ids(world: AssetId, cell: CellId) -> (AssetId, AssetId) {
    (
        AssetId::derive(world, &format!("hlod/{cell}/mesh")),
        AssetId::derive(world, &format!("hlod/{cell}/desc")),
    )
}

/// Builds the HLOD proxy of every cell at level 1 and above that has an object below it.
///
/// `world` is the world's asset id; the proxies are its sub-assets. A cell whose content is all
/// too small to keep gets no proxy. The result does not depend on the order of `sources`.
pub fn build_hlod(
    grid: &GridDesc,
    world: AssetId,
    sources: &[HlodSource],
    meshes: &dyn HlodMeshes,
    materials: &dyn HlodMaterials,
    settings: &HlodSettings,
) -> Result<HlodBuild, HlodError> {
    let by_parent = check_inputs(grid, sources, settings)?;
    let built = walk_levels(
        grid,
        &by_parent,
        settings.impostor_level,
        1,
        &|cell, input| {
            build_proxy(grid, world, cell, input, meshes, materials, settings)
                .map(|proxy| (proxy, ()))
        },
    )?;
    Ok(HlodBuild {
        proxies: built
            .into_iter()
            .filter_map(|walked| walked.shown)
            .collect(),
    })
}

/// Checks the settings, the grid and the sources, and groups the sources by the cell whose
/// proxy they go into.
pub(crate) fn check_inputs<'a>(
    grid: &GridDesc,
    sources: &'a [HlodSource],
    settings: &HlodSettings,
) -> Result<BTreeMap<CellId, Vec<&'a HlodSource>>, HlodError> {
    check_settings(settings)?;
    grid.validate()
        .map_err(|e| HlodError::BadGrid(e.to_string()))?;
    group_sources(grid, sources)
}

/// What [`walk_levels`] calls for each proxy: the cell, what the proxy is built from, and back
/// the proxy (or none) and whatever the caller wants to know about the build.
pub(crate) type BuildFn<'f, T> =
    dyn Fn(CellId, &ProxyInput<'_>) -> Result<(Option<HlodProxy>, T), HlodError> + Sync + 'f;

/// One cell's result in [`walk_levels`].
pub(crate) struct Walked<T> {
    pub(crate) cell: CellId,
    /// The cell's proxy: what the manifest lists.
    pub(crate) shown: Option<HlodProxy>,
    /// The proxy the cell's parent is built from, when it is not `shown`: a cell below the
    /// impostor level with impostor objects under it.
    upward: Option<Option<HlodProxy>>,
    /// What the caller's build returned, once per proxy built for the cell (one or two).
    pub(crate) ran: Vec<T>,
}

impl<T> Walked<T> {
    fn upward(&self) -> Option<&HlodProxy> {
        match &self.upward {
            Some(upward) => upward.as_ref(),
            None => self.shown.as_ref(),
        }
    }
}

struct Job<'a> {
    cell: CellId,
    sources: Vec<&'a HlodSource>,
    children_shown: Vec<&'a HlodProxy>,
    children_upward: Vec<&'a HlodProxy>,
}

/// Builds every proxy, level by level from level 1 up, so each cell's children are built
/// before it. The cells of one level are built on up to `workers` threads; the result is in
/// manifest order and does not depend on `workers`.
pub(crate) fn walk_levels<T: Send>(
    grid: &GridDesc,
    by_parent: &BTreeMap<CellId, Vec<&HlodSource>>,
    impostor_level: u8,
    workers: usize,
    build: &BuildFn<'_, T>,
) -> Result<Vec<Walked<T>>, HlodError> {
    // The cells below the impostor level that have an object with an impostor under them:
    // their parents need them without those objects merged in.
    let mut twice: BTreeSet<CellId> = BTreeSet::new();
    for (parent, sources) in by_parent {
        if sources.iter().any(|s| s.impostor.is_some()) {
            let mut up = Some(*parent);
            while let Some(cell) = up.filter(|c| c.level() < impostor_level) {
                if !grid.contains_cell(cell) || !twice.insert(cell) {
                    break;
                }
                up = cell.parent();
            }
        }
    }
    let mut done: Vec<Walked<T>> = Vec::new();
    // Where the level below the one being built starts in `done`.
    let mut below = 0;
    for level in 1..=grid.top_level() {
        let mut jobs: BTreeMap<CellId, Job<'_>> = BTreeMap::new();
        let job = |cell: CellId| Job {
            cell,
            sources: Vec::new(),
            children_shown: Vec::new(),
            children_upward: Vec::new(),
        };
        for (cell, sources) in at_level(by_parent, level) {
            jobs.entry(*cell).or_insert_with(|| job(*cell)).sources = sources.clone();
        }
        for child in &done[below..] {
            let Some(parent) = child.cell.parent().filter(|p| grid.contains_cell(*p)) else {
                continue;
            };
            let entry = jobs.entry(parent).or_insert_with(|| job(parent));
            entry.children_shown.extend(child.shown.as_ref());
            entry.children_upward.extend(child.upward());
        }
        let jobs: Vec<Job<'_>> = jobs.into_values().collect();
        let impostors = level >= impostor_level;
        let twice = &twice;
        let built = par_map(workers, &jobs, &|job: &Job<'_>| {
            let run = |children: &[&HlodProxy], impostors: bool| {
                let input = ProxyInput {
                    sources: job.sources.clone(),
                    children: children.to_vec(),
                    impostors,
                };
                build(job.cell, &input)
            };
            if impostors {
                // From the impostor level up there is one proxy, built from what the children
                // hand up.
                let (shown, ran) = run(&job.children_upward, true)?;
                return Ok((shown, None, vec![ran]));
            }
            let (shown, ran) = run(&job.children_shown, false)?;
            if !twice.contains(&job.cell) {
                return Ok((shown, None, vec![ran]));
            }
            let (upward, ran_upward) = run(&job.children_upward, true)?;
            Ok((shown, Some(upward), vec![ran, ran_upward]))
        });
        let cells: Vec<CellId> = jobs.iter().map(|job| job.cell).collect();
        drop(jobs);
        below = done.len();
        // In cell order, so the first error is the same for any worker count.
        for (cell, result) in cells.into_iter().zip(built) {
            let (shown, upward, ran): (_, _, Vec<T>) = result?;
            done.push(Walked {
                cell,
                shown,
                upward,
                ran,
            });
        }
    }
    done.sort_by_key(|walked| walked.cell.morton_key());
    Ok(done)
}

/// Maps `items` on up to `workers` threads and returns the results in input order.
fn par_map<I: Sync, R: Send>(workers: usize, items: &[I], f: &(dyn Fn(&I) -> R + Sync)) -> Vec<R> {
    let workers = workers.clamp(1, items.len().max(1));
    if workers == 1 {
        return items.iter().map(f).collect();
    }
    let chunk = items.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().map(f).collect::<Vec<R>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| match handle.join() {
                Ok(part) => part,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

fn check_settings(settings: &HlodSettings) -> Result<(), HlodError> {
    let bad = |what: &str| Err(HlodError::BadSettings(what.to_string()));
    if settings.max_triangles == 0 {
        return bad("a proxy needs a triangle budget of at least 1");
    }
    if !settings.max_error.is_finite() || !(0.0..=1.0).contains(&settings.max_error) {
        return bad("the error bound is a share of the proxy's extent, from 0 to 1");
    }
    if !settings.min_size_ratio.is_finite() || !(0.0..=1.0).contains(&settings.min_size_ratio) {
        return bad("the smallest object kept is a share of the cell, from 0 to 1");
    }
    if settings.impostor_level == 0 {
        return bad("level 0 cells have no proxy: the impostor level is 1 or above");
    }
    if settings.atlas_px != 0 && !is_hlod_atlas_px(settings.atlas_px) {
        return bad("the atlas side is 0 (none) or a power of two from 64 to 4096");
    }
    Ok(())
}

/// Every id of `level`, as a range of the id order (level is the id's top field).
/// The entries of `map` whose cell is at `level`, in cell order. A level no `CellId` can
/// have gives none: there is no range to ask `BTreeMap::range` for, which panics on an
/// inverted one.
fn at_level<T>(map: &BTreeMap<CellId, T>, level: u8) -> impl Iterator<Item = (&CellId, &T)> {
    let low = CellId::new(level, 0, 0, 0);
    let high = CellId::new(
        level,
        CellId::MAX_COORD,
        CellId::MAX_COORD,
        CellId::MAX_SLAB,
    );
    let range = low.zip(high).map(|(low, high)| low..=high);
    range.into_iter().flat_map(|range| map.range(range))
}

/// Checks the sources and groups them by the parent of their cell, each group in guid order.
/// An object in a top-level cell has no cell above it and is in no proxy.
fn group_sources<'a>(
    grid: &GridDesc,
    sources: &'a [HlodSource],
) -> Result<BTreeMap<CellId, Vec<&'a HlodSource>>, HlodError> {
    let mut ordered: Vec<&HlodSource> = sources.iter().collect();
    ordered.sort_unstable_by_key(|s| s.guid);
    if let Some(pair) = ordered.windows(2).find(|w| w[0].guid == w[1].guid) {
        return Err(HlodError::DuplicateGuid(pair[0].guid));
    }
    let mut by_parent: BTreeMap<CellId, Vec<&HlodSource>> = BTreeMap::new();
    for source in ordered {
        let guid = source.guid;
        if !grid.contains_cell(source.cell) {
            return Err(HlodError::CellOutsideGrid {
                guid,
                cell: source.cell,
            });
        }
        let bad = |reason| Err(HlodError::BadTransform { guid, reason });
        let p = source.position.0;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return bad("the position is not finite");
        }
        if !source.rotation.is_normalized() {
            return bad("the rotation is not a unit quaternion");
        }
        let s = source.scale;
        if ![s.x, s.y, s.z].iter().all(|v| v.is_finite() && *v != 0.0) {
            return bad("the scale is zero or not finite");
        }
        if source.impostor == Some(AssetId::NONE) {
            return Err(HlodError::Mesh {
                guid,
                mesh: source.mesh,
                reason: "its impostor is the zero asset id".into(),
            });
        }
        if let Some(parent) = source.cell.parent().filter(|p| grid.contains_cell(*p)) {
            by_parent.entry(parent).or_default().push(source);
        }
    }
    Ok(by_parent)
}

#[derive(Default)]
pub(crate) struct ProxyInput<'a> {
    /// Objects placed in the cell's children, in guid order.
    pub(crate) sources: Vec<&'a HlodSource>,
    /// The children's proxies, in cell order.
    pub(crate) children: Vec<&'a HlodProxy>,
    /// Whether an object with an impostor is placed as one, not merged.
    pub(crate) impostors: bool,
}

/// The triangles of one material, as they are merged.
#[derive(Default)]
struct Group {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uv0: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

/// The index ranges of a mesh and the material index each is drawn with.
pub(crate) fn submesh_ranges(mesh: &MeshIr) -> Vec<Submesh> {
    if mesh.submeshes.is_empty() {
        vec![Submesh {
            first_index: 0,
            index_count: mesh.indices.len() as u32,
            material: Some(0),
        }]
    } else {
        mesh.submeshes.clone()
    }
}

/// Where [`append`] also puts each triangle when an atlas is baked: the bake set and the
/// sampler the triangle is drawn with.
type BakeTo<'b> = Option<(&'b mut BakeSet, u32)>;

/// Appends one submesh of `mesh` to `group`, each vertex it uses once, placed by `place`.
/// `remap` (one slot per vertex of `mesh`, `u32::MAX` for none yet) is where each vertex went:
/// shared across a mesh's submeshes, they share vertices. `flip` reverses the winding (a
/// mirrored object). With `bake`, each placed triangle goes into the bake set too.
#[allow(clippy::too_many_arguments)]
fn append(
    group: &mut Group,
    remap: &mut [u32],
    mesh: &MeshIr,
    normals: &[[f32; 3]],
    range: &Submesh,
    flip: bool,
    place: &dyn Fn([f32; 3], [f32; 3]) -> ([f32; 3], [f32; 3]),
    mut bake: BakeTo<'_>,
) {
    let start = range.first_index as usize;
    let indices = &mesh.indices[start..start + range.index_count as usize];
    for triangle in indices.as_chunks::<3>().0 {
        let mut corners = *triangle;
        if flip {
            corners.swap(1, 2);
        }
        for corner in corners {
            let v = corner as usize;
            if remap[v] == u32::MAX {
                remap[v] = group.positions.len() as u32;
                let (position, normal) = place(mesh.positions[v], normals[v]);
                group.positions.push(position);
                group.normals.push(normal);
                group
                    .uv0
                    .push(mesh.uv0.get(v).copied().unwrap_or([0.0, 0.0]));
            }
            group.indices.push(remap[v]);
        }
        if let Some((set, sampler)) = bake.as_mut() {
            let at = |k: usize| group.indices[group.indices.len() - 3 + k] as usize;
            set.tris.push(BakeTri {
                p: [0, 1, 2].map(|k| group.positions[at(k)]),
                n: [0, 1, 2].map(|k| group.normals[at(k)]),
                uv: [0, 1, 2].map(|k| group.uv0[at(k)]),
                sampler: *sampler,
            });
        }
    }
}

fn normalize(n: Vec3) -> [f32; 3] {
    let unit = n.normalize_or_zero();
    if unit == Vec3::ZERO {
        [0.0, 1.0, 0.0]
    } else {
        [unit.x, unit.y, unit.z]
    }
}

pub(crate) fn build_proxy(
    grid: &GridDesc,
    world: AssetId,
    cell: CellId,
    input: &ProxyInput<'_>,
    meshes: &dyn HlodMeshes,
    materials: &dyn HlodMaterials,
    settings: &HlodSettings,
) -> Result<Option<HlodProxy>, HlodError> {
    let fail = |reason: String| HlodError::Proxy { cell, reason };
    let atlas_fail = |reason: String| HlodError::Atlas { cell, reason };
    // With an atlas every material merges into one group (keyed by the zero id), and every
    // triangle goes into the bake set with its sampler.
    let mut bake: Option<BakeSet> = (settings.atlas_px > 0).then(BakeSet::default);
    // Each material's sampler and the hash of its bytes, once per proxy.
    let mut samplers: BTreeMap<AssetId, (Option<ContentHash>, u32)> = BTreeMap::new();
    let origin = hlod_origin(cell, grid).0;
    let mut groups: BTreeMap<AssetId, Group> = BTreeMap::new();
    let mut stats = HlodProxyStats::default();
    let mut source_count = 0u64;
    let mut child_error = 0.0f32;
    let mut impostors: Vec<HlodImpostor> = Vec::new();
    // The box around everything drawn as an impostor.
    let mut impostor_bounds: Option<([f32; 3], [f32; 3])> = None;
    let mut grow = |low: [f32; 3], high: [f32; 3]| {
        let (min, max) = impostor_bounds.get_or_insert((low, high));
        for axis in 0..3 {
            min[axis] = min[axis].min(low[axis]);
            max[axis] = max[axis].max(high[axis]);
        }
    };

    // The children's proxies first, in cell order: each moved from its own origin to this one.
    for child in &input.children {
        let from = hlod_origin(child.cell, grid).0;
        let shift = [(from.x - origin.x) as f32, 0.0, (from.z - origin.z) as f32];
        stats.child_proxies += 1;
        source_count += u64::from(child.desc.source_count);
        child_error = child_error.max(child.desc.error_m);
        if !child.desc.impostors.is_empty() {
            // The child's bounds hold its impostors' boxes.
            let (low, high) = (child.desc.bounds_min, child.desc.bounds_max);
            grow(
                [low[0] + shift[0], low[1], low[2] + shift[2]],
                [high[0] + shift[0], high[1], high[2] + shift[2]],
            );
        }
        impostors.extend(child.desc.impostors.iter().map(|impostor| HlodImpostor {
            position: [
                impostor.position[0] + shift[0],
                impostor.position[1],
                impostor.position[2] + shift[2],
            ],
            ..*impostor
        }));
        if child.mesh.is_empty() {
            continue;
        }
        let mesh = decode_cooked_mesh(&child.mesh)
            .map_err(|e| fail(format!("the proxy of {} does not decode: {e}", child.cell)))?;
        let ranges = submesh_ranges(&mesh);
        let shifted = |p: [f32; 3], n| ([p[0] + shift[0], p[1], p[2] + shift[2]], n);
        if let Some(set) = bake.as_mut() {
            // A child is baked from its own atlas, never from its materials.
            if child.desc.atlas == AssetId::NONE
                || mesh.normals.len() != mesh.positions.len()
                || mesh.uv0.len() != mesh.positions.len()
            {
                return Err(atlas_fail(format!(
                    "the proxy of {} has a mesh without an atlas",
                    child.cell
                )));
            }
            let sampler = set
                .atlas_sampler(&child.atlas, child.desc.emissive_scale)
                .map_err(|e| atlas_fail(format!("the atlas of {}: {e}", child.cell)))?;
            let mut remap = vec![u32::MAX; mesh.positions.len()];
            for range in &ranges {
                append(
                    groups.entry(AssetId::NONE).or_default(),
                    &mut remap,
                    &mesh,
                    &mesh.normals,
                    range,
                    false,
                    &shifted,
                    Some((&mut *set, sampler)),
                );
            }
            continue;
        }
        if mesh.normals.len() != mesh.positions.len() || ranges.len() != child.desc.materials.len()
        {
            return Err(fail(format!(
                "the proxy of {} does not match its descriptor",
                child.cell
            )));
        }
        for (range, material) in ranges.iter().zip(&child.desc.materials) {
            append(
                groups.entry(*material).or_default(),
                &mut vec![u32::MAX; mesh.positions.len()],
                &mesh,
                &mesh.normals,
                range,
                false,
                &shifted,
                None,
            );
        }
    }

    // Then the objects placed in the children, in guid order. A mesh many objects share is
    // read and decoded once.
    let min_size = settings.min_size_ratio * grid.cell_size_m(cell.level()) as f32;
    let mut decoded: BTreeMap<AssetId, (ContentHash, MeshIr, Vec<[f32; 3]>)> = BTreeMap::new();
    for source in &input.sources {
        let guid = source.guid;
        let mesh_error = |reason: String| HlodError::Mesh {
            guid,
            mesh: source.mesh,
            reason,
        };
        if let std::collections::btree_map::Entry::Vacant(slot) = decoded.entry(source.mesh) {
            let bytes = meshes.cooked_mesh(source.mesh).map_err(mesh_error)?;
            let mesh = decode_cooked_mesh(&bytes).map_err(|e| mesh_error(e.to_string()))?;
            mesh.validate().map_err(|e| mesh_error(e.to_string()))?;
            let normals = if mesh.normals.len() == mesh.positions.len() {
                mesh.normals.clone()
            } else {
                generate_normals(&mesh.positions, &mesh.indices)
            };
            slot.insert((ContentHash::of(&bytes), mesh, normals));
        }
        let (hash, mesh, normals) = &decoded[&source.mesh];
        if *hash != source.mesh_hash {
            return Err(HlodError::StaleMesh {
                guid,
                mesh: source.mesh,
            });
        }
        let Some((low, high)) = mesh.bounds() else {
            continue;
        };
        let scale = source.scale;
        let size = [scale.x, scale.y, scale.z]
            .iter()
            .enumerate()
            .map(|(axis, s)| (high[axis] - low[axis]) * s.abs())
            .fold(0.0f32, f32::max);
        if size < min_size {
            stats.skipped_small += 1;
            continue;
        }
        let rotation = source.rotation;
        let offset = [
            source.position.0.x - origin.x,
            source.position.0.y - origin.y,
            source.position.0.z - origin.z,
        ];
        let place = |p: [f32; 3], n: [f32; 3]| {
            let turned = rotation.rotate(Vec3::new(p[0] * scale.x, p[1] * scale.y, p[2] * scale.z));
            // The object's offset is added in f64, so a far cell keeps its precision.
            let position = [
                (f64::from(turned.x) + offset[0]) as f32,
                (f64::from(turned.y) + offset[1]) as f32,
                (f64::from(turned.z) + offset[2]) as f32,
            ];
            // A normal goes through the inverse scale.
            let normal = rotation.rotate(Vec3::new(n[0] / scale.x, n[1] / scale.y, n[2] / scale.z));
            (position, normalize(normal))
        };
        if let Some(asset) = source.impostor.filter(|_| input.impostors) {
            // Drawn as its impostor: only its place and the box it fills go into the proxy.
            for corner in 0..8 {
                let pick = |axis: usize| if corner >> axis & 1 == 0 { low } else { high }[axis];
                let (p, _) = place([pick(0), pick(1), pick(2)], [0.0, 1.0, 0.0]);
                grow(p, p);
            }
            impostors.push(HlodImpostor {
                asset,
                position: [offset[0] as f32, offset[1] as f32, offset[2] as f32],
                rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
                scale: [scale.x, scale.y, scale.z],
            });
            stats.direct_sources += 1;
            source_count += 1;
            continue;
        }
        let flip = scale.x * scale.y * scale.z < 0.0;
        // With an atlas, one remap for the whole object, so its submeshes share vertices.
        let mut shared = vec![u32::MAX; mesh.positions.len()];
        for range in submesh_ranges(mesh) {
            let slot = range.material.map(|index| index as usize);
            let material = slot
                .and_then(|index| source.materials.get(index))
                .copied()
                .unwrap_or(AssetId::NONE);
            let Some(set) = bake.as_mut() else {
                append(
                    groups.entry(material).or_default(),
                    &mut vec![u32::MAX; mesh.positions.len()],
                    mesh,
                    normals,
                    &range,
                    flip,
                    &place,
                    None,
                );
                continue;
            };
            let sampler = match samplers.get(&material) {
                Some((_, sampler)) => *sampler,
                None => {
                    let made = if material == AssetId::NONE {
                        (None, set.default_sampler())
                    } else {
                        let bytes = materials.cooked_material(material).map_err(|reason| {
                            atlas_fail(format!("object {guid:016x}: material {material}: {reason}"))
                        })?;
                        // Checked before it is decoded: stale bytes are refused as stale.
                        let hash = bytes.content_hash();
                        let named = slot.and_then(|index| source.material_hashes.get(index));
                        if named != Some(&hash) {
                            return Err(HlodError::StaleMaterial { guid, material });
                        }
                        let sampler = set.material_sampler(&bytes).map_err(|reason| {
                            atlas_fail(format!("object {guid:016x}: material {material}: {reason}"))
                        })?;
                        (Some(hash), sampler)
                    };
                    samplers.insert(material, made);
                    made.1
                }
            };
            if let Some(Some(hash)) = samplers.get(&material).map(|(hash, _)| *hash) {
                // The slot's hash is the one the object names for this material.
                let named = slot.and_then(|index| source.material_hashes.get(index));
                if named != Some(&hash) {
                    return Err(HlodError::StaleMaterial { guid, material });
                }
            }
            append(
                groups.entry(AssetId::NONE).or_default(),
                &mut shared,
                mesh,
                normals,
                &range,
                flip,
                &place,
                Some((&mut *set, sampler)),
            );
        }
        stats.direct_sources += 1;
        source_count += 1;
    }

    // One mesh, one submesh per material, in material order.
    let mut merged = MeshIr {
        name: format!("hlod {cell}"),
        ..MeshIr::default()
    };
    let mut materials: Vec<AssetId> = Vec::new();
    for (material, group) in &groups {
        if group.indices.is_empty() {
            continue;
        }
        let base = u32::try_from(merged.positions.len())
            .ok()
            .filter(|base| base.checked_add(group.positions.len() as u32).is_some())
            .ok_or_else(|| fail("its content has more than 2^32 vertices".into()))?;
        let first_index = u32::try_from(merged.indices.len())
            .ok()
            .filter(|first| first.checked_add(group.indices.len() as u32).is_some())
            .ok_or_else(|| fail("its content has more than 2^32 indices".into()))?;
        merged.positions.extend(&group.positions);
        merged.normals.extend(&group.normals);
        if bake.is_none() {
            // With an atlas the source UVs go: vertices that differ only by them weld, and
            // the atlas gives the proxy UVs of its own.
            merged.uv0.extend(&group.uv0);
        }
        merged
            .indices
            .extend(group.indices.iter().map(|i| i + base));
        merged.submeshes.push(Submesh {
            first_index,
            index_count: group.indices.len() as u32,
            material: Some(materials.len() as u32),
        });
        materials.push(*material);
    }
    if merged.positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err(fail("a vertex is not finite once placed".into()));
    }
    impostors.sort_by(|a, b| a.order(b));
    stats.impostors = u32::try_from(impostors.len())
        .map_err(|_| fail("it has more than 2^32 impostors".into()))?;
    let extent = merged
        .bounds()
        .map(|(low, high)| (0..3).map(|a| high[a] - low[a]).fold(0.0f32, f32::max))
        .unwrap_or(0.0);
    let mut cut = None;
    let mut atlas: Option<(Vec<u8>, u16, f32)> = None;
    if !merged.indices.is_empty() {
        let (mut mesh, simplified) = simplify_mesh(
            &merged,
            &SimplifySettings {
                max_triangles: settings.max_triangles as usize,
                max_error: settings.max_error,
                force_count: true,
            },
        )
        .map_err(|e| fail(e.to_string()))?;
        stats.triangles_in = simplified.triangles_in as u32;
        stats.triangles_out = simplified.triangles_out as u32;
        if !mesh.indices.is_empty() {
            let error_m = simplified.error * extent;
            if let Some(set) = &bake {
                let baked = set
                    .bake(&mesh, settings.atlas_px, error_m)
                    .map_err(atlas_fail)?;
                stats.charts = baked.charts;
                stats.texels_baked = baked.texels_baked;
                stats.texels_unmatched = baked.texels_unmatched;
                stats.atlas_padding = baked.padding;
                atlas = Some((baked.bytes, baked.px, baked.emissive_scale));
                cut = Some((baked.mesh, Vec::new(), error_m));
            } else {
                // The simplifier drops a submesh it leaves empty: keep the materials of those
                // that stay.
                let mut kept = Vec::with_capacity(mesh.submeshes.len());
                for (slot, submesh) in mesh.submeshes.iter_mut().enumerate() {
                    kept.push(materials[submesh.material.unwrap_or(0) as usize]);
                    submesh.material = Some(slot as u32);
                }
                cut = Some((mesh, kept, error_m));
            }
        }
    }
    let (mesh_id, desc_id) = hlod_asset_ids(world, cell);
    let atlas_id = hlod_atlas_id(world, cell);
    let (atlas_bytes, atlas_px, emissive_scale) = atlas.unwrap_or_default();
    let source_count = u32::try_from(source_count).unwrap_or(u32::MAX);
    let (mesh, desc) = match (cut, impostor_bounds) {
        (None, None) => return Ok(None),
        // Impostors alone: no mesh.
        (None, Some((bounds_min, bounds_max))) => (
            Vec::new(),
            HlodDesc {
                cell,
                mesh: AssetId::NONE,
                source_count,
                triangle_count: 0,
                error_m: child_error,
                bounds_min,
                bounds_max,
                materials: Vec::new(),
                impostors,
                atlas: AssetId::NONE,
                atlas_px: 0,
                emissive_scale: 0.0,
            },
        ),
        (Some((mesh, materials, error_m)), around) => {
            let (mut bounds_min, mut bounds_max) = mesh.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
            if let Some((low, high)) = around {
                for axis in 0..3 {
                    bounds_min[axis] = bounds_min[axis].min(low[axis]);
                    bounds_max[axis] = bounds_max[axis].max(high[axis]);
                }
            }
            let desc = HlodDesc {
                cell,
                mesh: mesh_id,
                source_count,
                triangle_count: mesh.triangle_count() as u32,
                error_m: child_error + error_m,
                bounds_min,
                bounds_max,
                materials,
                impostors,
                atlas: if atlas_bytes.is_empty() {
                    AssetId::NONE
                } else {
                    atlas_id
                },
                atlas_px,
                emissive_scale,
            };
            let mesh = encode_cooked_mesh(&mesh).map_err(|e| fail(e.to_string()))?;
            (mesh, desc)
        }
    };
    let desc_bytes = desc.encode().map_err(|e| fail(e.to_string()))?;
    Ok(Some(HlodProxy {
        cell,
        mesh_id,
        desc_id,
        mesh,
        desc_bytes,
        atlas_id,
        atlas: if desc.atlas == AssetId::NONE {
            Vec::new()
        } else {
            atlas_bytes
        },
        desc,
        stats,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_no_cell_can_have_gives_no_entries_and_no_panic() {
        let mut map = BTreeMap::new();
        for level in [0, 1, 1, 2, CellId::MAX_LEVEL] {
            for x in 0..3 {
                map.insert(CellId::new(level, x, 1, 0).unwrap(), level);
            }
        }
        // Past the last level: no range exists, so nothing, where an inverted range would
        // have panicked.
        assert_eq!(at_level(&map, CellId::MAX_LEVEL + 1).count(), 0);
        assert_eq!(at_level(&map, u8::MAX).count(), 0);
        // A real level gives its own cells and no others.
        let ones: Vec<u8> = at_level(&map, 1).map(|(_, v)| *v).collect();
        assert_eq!(ones, vec![1; 3]);
        assert_eq!(at_level(&map, CellId::MAX_LEVEL).count(), 3);
        assert_eq!(at_level(&map, 3).count(), 0);
    }
}
