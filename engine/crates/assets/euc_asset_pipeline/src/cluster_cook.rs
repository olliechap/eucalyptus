//! The cluster step (GEOM-14): a cooked mesh becomes a cooked cluster mesh (`MCLM`,
//! `euc_geometry_format`) and its fallback mesh (`MFBK`) through geometry's cluster builder
//! (`euc_geometry_build`).
//!
//! The step is a cook step ([`euc_ddc::CookStep`]) with one input, its recipe: the build
//! settings, the fallback budget and the mesh's id and **content hash**. The mesh bytes are
//! not an input: the step reads them through [`ClusterAssets`] and refuses bytes that do not
//! hash to what the recipe names, so the output is still a function of the key, and a cache hit
//! reads no mesh. The step's version carries the builder's ([`CLUSTER_BUILDER_VERSION`]).
//!
//! The groups of each level are simplified through [`CookCtx::par_map`] and put together in
//! order, so the bytes do not depend on the worker count. meshoptimizer's simplifier and meshlet
//! builder are third-party floating-point code, so the step is [`Determinism::PerHost`]: the
//! runner's host tag is in the key and one kind of machine never serves another's cluster
//! meshes from a shared cache.

use std::path::Path;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_format::wire::{Reader, Writer};
use euc_ddc::{CookCtx, CookStep, Determinism, StepError, StepInputs, StepRunner};
use euc_geometry_build::fallback::{
    FallbackStats, FALLBACK_BUDGET_KEY, MAX_FALLBACK_BUDGET, MIN_FALLBACK_BUDGET,
};
use euc_geometry_build::{
    build_cluster_mesh_with, build_fallback, BuildStats, ClusterBuildSettings, GroupMap,
    GroupOutput, Section, SourceMesh, CLUSTER_BUILDER_VERSION,
};
use euc_geometry_format::FallbackMesh;
use euc_reflect::settings::{SettingValue, Values};

use crate::mesh::decode_cooked_mesh;
use crate::AssetError;

/// The name of the cluster step in cache keys and cook reports.
pub const CLUSTER_STEP_NAME: &str = "euc.geometry.clusters";
/// The step's own version: the recipe and the packed output. The step's version in cache keys
/// also carries the builder's ([`CLUSTER_BUILDER_VERSION`]).
pub const CLUSTER_STEP_VERSION: u32 = 1;

/// The asset id of a mesh's cluster mesh: a sub-asset of the mesh.
pub fn cluster_mesh_asset_id(mesh: AssetId) -> AssetId {
    AssetId::derive(mesh, "clusters")
}

/// The asset id of a mesh's fallback mesh: a sub-asset of the mesh.
pub fn fallback_mesh_asset_id(mesh: AssetId) -> AssetId {
    AssetId::derive(mesh, "fallback")
}

/// Where the cluster step reads cooked meshes from.
pub trait ClusterAssets: Sync {
    /// The cooked bytes (`MSH2`) of `mesh`, or why there are none.
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>;
}

/// Cooked meshes in one map, by asset id.
impl ClusterAssets for std::collections::BTreeMap<AssetId, Vec<u8>> {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.get(&mesh)
            .cloned()
            .ok_or_else(|| "no such mesh".to_string())
    }
}

/// What to build: a cooked mesh by id and the hash of its cooked bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClusterSource {
    pub mesh: AssetId,
    pub mesh_hash: ContentHash,
}

/// How cluster meshes are cooked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClusterCookSettings {
    pub build: ClusterBuildSettings,
    /// `geo.build.fallback_triangle_budget`.
    pub fallback_triangle_budget: u32,
}

impl Default for ClusterCookSettings {
    fn default() -> Self {
        Self {
            build: ClusterBuildSettings::default(),
            fallback_triangle_budget: euc_geometry_build::fallback::DEFAULT_FALLBACK_BUDGET,
        }
    }
}

impl ClusterCookSettings {
    /// Where a project keeps geometry's cook settings.
    pub const CONFIG_PATH: &'static str = "config/geometry.ron";

    /// The settings from project values: `geo.build.fallback_triangle_budget`, clamped to its
    /// declared range. Missing or unusable values keep the defaults.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        if let Some(v) = values
            .get(FALLBACK_BUDGET_KEY)
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite())
        {
            out.fallback_triangle_budget =
                v.clamp(MIN_FALLBACK_BUDGET as f64, MAX_FALLBACK_BUDGET as f64) as u32;
        }
        out
    }

    /// The settings in `project_root`'s [`Self::CONFIG_PATH`], or the defaults without one.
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

/// Why a cluster mesh did not cook.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClusterCookError {
    #[error("the cluster mesh of {mesh}: {reason}")]
    Step { mesh: AssetId, reason: String },
    #[error("the cluster mesh of {mesh} is not deterministic: {detail}")]
    NotDeterministic { mesh: AssetId, detail: String },
    #[error("cluster cache: {0}")]
    Cache(String),
}

/// One mesh's row of the cook report.
#[derive(Clone, Debug, PartialEq)]
pub struct ClusterCookReport {
    pub mesh: AssetId,
    pub source_triangles: u32,
    pub levels: u16,
    pub clusters: u32,
    pub roots: u32,
    pub stuck_groups: u32,
    /// Bytes of the cooked cluster mesh.
    pub bytes: u64,
    pub bytes_per_source_triangle: f32,
    /// The smallest error of a cluster above level 0, and the largest of any cluster.
    pub min_error: f32,
    pub max_error: f32,
    pub fallback_triangles: u32,
    pub cache_hit: bool,
    pub warnings: Vec<String>,
}

/// A cooked cluster mesh and its fallback.
#[derive(Clone, Debug, PartialEq)]
pub struct CookedClusterMesh {
    /// [`cluster_mesh_asset_id`] of the mesh.
    pub asset: AssetId,
    /// The `MCLM` bytes.
    pub bytes: Vec<u8>,
    /// [`fallback_mesh_asset_id`] of the mesh.
    pub fallback_asset: AssetId,
    /// The `MFBK` bytes.
    pub fallback_bytes: Vec<u8>,
    pub stats: BuildStats,
    pub fallback: FallbackStats,
    /// The smallest error of a cluster above level 0.
    pub min_error: f32,
    pub cache_hit: bool,
    pub verified: Option<bool>,
    pub warnings: Vec<String>,
}

impl CookedClusterMesh {
    /// The mesh's row of the cook report.
    pub fn report(&self, mesh: AssetId) -> ClusterCookReport {
        let bytes = self.bytes.len() as u64;
        ClusterCookReport {
            mesh,
            source_triangles: self.stats.source_triangles,
            levels: self.stats.levels,
            clusters: self.stats.clusters,
            roots: self.stats.roots,
            stuck_groups: self.stats.stuck_groups,
            bytes,
            bytes_per_source_triangle: bytes as f32 / self.stats.source_triangles.max(1) as f32,
            min_error: self.min_error,
            max_error: self.stats.max_error,
            fallback_triangles: self.fallback.triangles,
            cache_hit: self.cache_hit,
            warnings: self.warnings.clone(),
        }
    }
}

/// Cooks cluster meshes through a step runner (`Cooker::step_runner`: the cache, the
/// double-cook sample, the workers and the host tag).
#[derive(Clone, Copy)]
pub struct ClusterCooker<'a> {
    pub runner: &'a StepRunner,
    pub assets: &'a dyn ClusterAssets,
    pub settings: ClusterCookSettings,
}

impl ClusterCooker<'_> {
    /// The cluster mesh and fallback of `source`, from the cache when its key is there.
    pub fn cook(&self, source: &ClusterSource) -> Result<CookedClusterMesh, ClusterCookError> {
        let recipe = encode_recipe(&self.settings, source);
        let step = ClusterStep {
            assets: self.assets,
        };
        let output = self
            .runner
            .run(&step, &StepInputs::new().with("recipe", &recipe))
            .map_err(|e| step_error(source.mesh, e))?;
        let packed = unpack(&output.bytes).map_err(|reason| {
            ClusterCookError::Cache(format!("the cluster mesh of {}: {reason}", source.mesh))
        })?;
        Ok(CookedClusterMesh {
            asset: cluster_mesh_asset_id(source.mesh),
            bytes: packed.clusters,
            fallback_asset: fallback_mesh_asset_id(source.mesh),
            fallback_bytes: packed.fallback,
            stats: packed.stats,
            fallback: packed.fallback_stats,
            min_error: packed.min_error,
            cache_hit: output.cache_hit,
            verified: output.verified,
            warnings: output.warnings,
        })
    }

    /// Cooks `source` twice past the cache, on one worker and on several, and says whether the
    /// bytes agree: the determinism job.
    pub fn double_cook(&self, source: &ClusterSource) -> Result<bool, ClusterCookError> {
        let recipe = encode_recipe(&self.settings, source);
        let step = ClusterStep {
            assets: self.assets,
        };
        self.runner
            .double_cook(&step, &StepInputs::new().with("recipe", &recipe))
            .map(|twice| twice.same())
            .map_err(|e| step_error(source.mesh, e))
    }
}

fn step_error(mesh: AssetId, error: StepError) -> ClusterCookError {
    match error {
        StepError::Failed { reason, .. } => ClusterCookError::Step { mesh, reason },
        StepError::NonDeterministic { .. } => ClusterCookError::NotDeterministic {
            mesh,
            detail: error.to_string(),
        },
        StepError::Ddc(error) => ClusterCookError::Cache(error.to_string()),
    }
}

// --- The recipe: everything the output depends on but the mesh bytes ---

fn encode_recipe(settings: &ClusterCookSettings, source: &ClusterSource) -> Vec<u8> {
    let b = &settings.build;
    let mut w = Writer::new();
    w.u32(b.max_triangles);
    w.u32(b.max_vertices);
    w.u32(b.group_size);
    w.f32(b.simplify_ratio);
    w.f32(b.stuck_ratio);
    w.f32(b.normal_weight);
    w.f32(b.uv_weight);
    match b.max_levels {
        Some(levels) => {
            w.u8(1);
            w.u16(levels);
        }
        None => w.u8(0),
    }
    w.u32(settings.fallback_triangle_budget);
    w.put(&source.mesh.to_bytes());
    w.put(&source.mesh_hash.0);
    w.finish()
}

fn decode_recipe(bytes: &[u8]) -> Result<(ClusterCookSettings, ClusterSource), String> {
    let mut r = Reader::new(bytes, "cluster recipe");
    let e = |e: euc_asset_format::FormatError| e.to_string();
    let build = ClusterBuildSettings {
        max_triangles: r.u32().map_err(e)?,
        max_vertices: r.u32().map_err(e)?,
        group_size: r.u32().map_err(e)?,
        simplify_ratio: r.f32().map_err(e)?,
        stuck_ratio: r.f32().map_err(e)?,
        normal_weight: r.f32().map_err(e)?,
        uv_weight: r.f32().map_err(e)?,
        max_levels: match r.u8().map_err(e)? {
            0 => None,
            1 => Some(r.u16().map_err(e)?),
            _ => return Err("the recipe has a bad level limit".into()),
        },
    };
    let fallback_triangle_budget = r.u32().map_err(e)?;
    let mesh = AssetId::from_bytes(r.get().map_err(e)?);
    let mesh_hash = ContentHash(r.get().map_err(e)?);
    r.end().map_err(e)?;
    Ok((
        ClusterCookSettings {
            build,
            fallback_triangle_budget,
        },
        ClusterSource { mesh, mesh_hash },
    ))
}

// --- The step ---

struct ClusterStep<'a> {
    assets: &'a dyn ClusterAssets,
}

/// The builder's groups through the step's workers.
struct CtxGroups<'c, 'b>(&'c CookCtx<'b>);

impl GroupMap for CtxGroups<'_, '_> {
    fn map(&self, count: usize, f: &(dyn Fn(usize) -> GroupOutput + Sync)) -> Vec<GroupOutput> {
        let items: Vec<usize> = (0..count).collect();
        self.0.par_map(&items, |i| f(*i))
    }
}

impl CookStep for ClusterStep<'_> {
    fn name(&self) -> &'static str {
        CLUSTER_STEP_NAME
    }

    fn version(&self) -> u32 {
        (CLUSTER_BUILDER_VERSION << 16) | CLUSTER_STEP_VERSION
    }

    fn determinism(&self) -> Determinism {
        Determinism::PerHost
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let (settings, source) = decode_recipe(ctx.input("recipe")?)?;
        let bytes = self.assets.cooked_mesh(source.mesh)?;
        if ContentHash::of(&bytes) != source.mesh_hash {
            return Err("the mesh is not the bytes the recipe names".into());
        }
        let mesh = decode_cooked_mesh(&bytes).map_err(|e| e.to_string())?;
        drop(bytes);
        let mut warnings = Vec::new();
        if mesh.is_skinned() {
            warnings.push("a skinned mesh is built in its bind pose".to_string());
        }
        let sections = mesh
            .submeshes
            .iter()
            .map(|s| Section {
                first_index: s.first_index,
                index_count: s.index_count,
            })
            .collect();
        let source_mesh = SourceMesh {
            positions: mesh.positions,
            normals: mesh.normals,
            uv0: mesh.uv0,
            indices: mesh.indices,
            sections,
        };
        let (clusters, stats) =
            build_cluster_mesh_with(&source_mesh, &settings.build, &CtxGroups(ctx))
                .map_err(|e| e.to_string())?;
        drop(source_mesh);
        let (fallback, fallback_stats) =
            build_fallback(&clusters, settings.fallback_triangle_budget)
                .map_err(|e| e.to_string())?;
        if stats.stuck_groups > 0 {
            warnings.push(format!(
                "{} groups would not simplify; the coarsest cut keeps {} triangles",
                stats.stuck_groups, stats.coarsest_triangles
            ));
        }
        if fallback_stats.truncated_sections > 0 {
            warnings.push(format!(
                "{} sections of the fallback were cut short to fit {} triangles",
                fallback_stats.truncated_sections, settings.fallback_triangle_budget
            ));
        }
        for warning in warnings {
            ctx.warn(warning);
        }
        let min_error = clusters
            .clusters
            .iter()
            .filter(|c| c.level > 0)
            .map(|c| c.error)
            .fold(f32::INFINITY, f32::min);
        let min_error = if min_error.is_finite() {
            min_error
        } else {
            0.0
        };
        Ok(pack(&Packed {
            stats,
            fallback_stats,
            min_error,
            clusters: euc_geometry_format::encode(&clusters),
            fallback: fallback.encode(),
        }))
    }
}

// --- The packed output: what the cache holds for one mesh ---

struct Packed {
    stats: BuildStats,
    fallback_stats: FallbackStats,
    min_error: f32,
    clusters: Vec<u8>,
    fallback: Vec<u8>,
}

fn pack(p: &Packed) -> Vec<u8> {
    let s = &p.stats;
    let mut w = Writer::new();
    w.u32(s.source_triangles);
    w.u32(s.clusters);
    w.u16(s.levels);
    w.u32(s.coarsest_triangles);
    w.u32(s.roots);
    w.u32(s.stuck_groups);
    w.f32(s.max_error);
    let f = &p.fallback_stats;
    w.u32(f.coarsest_triangles);
    w.u32(f.triangles);
    w.u32(f.sloppy_sections);
    w.u32(f.truncated_sections);
    w.f32(p.min_error);
    w.blob(&p.clusters);
    w.blob(&p.fallback);
    w.finish()
}

fn unpack(bytes: &[u8]) -> Result<Packed, String> {
    let mut r = Reader::new(bytes, "cached cluster mesh");
    let e = |e: euc_asset_format::FormatError| e.to_string();
    let stats = BuildStats {
        source_triangles: r.u32().map_err(e)?,
        clusters: r.u32().map_err(e)?,
        levels: r.u16().map_err(e)?,
        coarsest_triangles: r.u32().map_err(e)?,
        roots: r.u32().map_err(e)?,
        stuck_groups: r.u32().map_err(e)?,
        max_error: r.f32().map_err(e)?,
    };
    let fallback_stats = FallbackStats {
        coarsest_triangles: r.u32().map_err(e)?,
        triangles: r.u32().map_err(e)?,
        sloppy_sections: r.u32().map_err(e)?,
        truncated_sections: r.u32().map_err(e)?,
    };
    let min_error = r.f32().map_err(e)?;
    let clusters = r.blob().map_err(e)?;
    let fallback = r.blob().map_err(e)?;
    r.end().map_err(e)?;
    // The cache checks an entry's hash on every read; this checks what it holds.
    euc_geometry_format::decode(&clusters).map_err(|e| e.to_string())?;
    FallbackMesh::decode(&fallback).map_err(|e| e.to_string())?;
    Ok(Packed {
        stats,
        fallback_stats,
        min_error,
        clusters,
        fallback,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recipe_round_trips() {
        let settings = ClusterCookSettings {
            build: ClusterBuildSettings {
                max_levels: Some(3),
                ..ClusterBuildSettings::default()
            },
            fallback_triangle_budget: 500,
        };
        let source = ClusterSource {
            mesh: AssetId(7),
            mesh_hash: ContentHash::of(b"rock"),
        };
        let (s, src) = decode_recipe(&encode_recipe(&settings, &source)).unwrap();
        assert_eq!((s, src), (settings, source));
    }

    #[test]
    fn the_budget_is_read_and_clamped() {
        let values = Values::from_ron(r#"{"geo.build.fallback_triangle_budget": 12}"#).unwrap();
        assert_eq!(
            ClusterCookSettings::from_values(&values).fallback_triangle_budget,
            MIN_FALLBACK_BUDGET
        );
        let values = Values::from_ron(r#"{"geo.build.fallback_triangle_budget": 750}"#).unwrap();
        assert_eq!(
            ClusterCookSettings::from_values(&values).fallback_triangle_budget,
            750
        );
    }
}
