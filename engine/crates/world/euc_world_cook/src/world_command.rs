//! The world cook commands (WPART-28): `eucalyptus-cook world hlod` cooks a world's HLOD
//! proxies through the project's [`Cooker`]: its cache, local and shared, its double-cook
//! sample and its host tag ([`Cooker::step_runner`]), with the meshes the same cook makes.
//!
//! Until a world cook writes one, the world comes from a RON file that lists what
//! [`HlodSource`] holds, with content paths for the assets:
//!
//! ```ron
//! (
//!     world: "e0c41157",                       // the world's asset id, hex
//!     grid: (leaf_size_m: 128.0, levels: 8, size_log2: 10, slab_height_m: 64.0),
//!     objects: [
//!         (guid: 1, cell: (0, 512, 512, 0), mesh: "props/box.obj",
//!          position: (10.0, 0.0, 10.0)),     // rotation, scale, materials, impostor optional
//!     ],
//! )
//! ```
//!
//! Each cook keeps its steps in `.eucalyptus/hlod/<world>.rec` under the project, so the next
//! one reports why each proxy it cooked again was cooked ([`rebuild_reasons`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_asset_db::{types, AssetDb, AssetId, DbSettings};
use euc_asset_pipeline::{CookMode, CookTarget, Cooker};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_world::{CellId, GridDesc};
use serde::Deserialize;

use crate::{rebuild_reasons, HlodCookRecord, HlodCooker, HlodRebuild, HlodSettings, HlodSource};

/// Where a world's last HLOD cook record is kept, under the project.
pub const HLOD_RECORD_DIR: &str = ".eucalyptus/hlod";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldFile {
    world: String,
    #[serde(default)]
    grid: GridFile,
    objects: Vec<ObjectFile>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct GridFile {
    leaf_size_m: f64,
    levels: u8,
    size_log2: u8,
    slab_height_m: f64,
}

impl Default for GridFile {
    fn default() -> Self {
        let grid = GridDesc::default();
        Self {
            leaf_size_m: grid.leaf_size_m,
            levels: grid.levels,
            size_log2: 10,
            slab_height_m: grid.slab_height_m,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectFile {
    guid: u64,
    /// `(level, x, y, slab)`.
    cell: (u8, u32, u32, u8),
    /// The mesh's source, a content path.
    mesh: String,
    /// Which mesh of that source (`mesh/Body`) when it has more than one.
    #[serde(default)]
    sub: Option<String>,
    position: (f64, f64, f64),
    #[serde(default = "identity")]
    rotation: (f32, f32, f32, f32),
    #[serde(default = "unit")]
    scale: (f32, f32, f32),
    /// Content paths, by material index.
    #[serde(default)]
    materials: Vec<String>,
    /// A content path.
    #[serde(default)]
    impostor: Option<String>,
}

fn identity() -> (f32, f32, f32, f32) {
    (0.0, 0.0, 0.0, 1.0)
}

fn unit() -> (f32, f32, f32) {
    (1.0, 1.0, 1.0)
}

/// What `world hlod` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldHlodReport {
    pub world: AssetId,
    pub proxies: usize,
    pub steps: usize,
    pub cached: u32,
    pub verified: u32,
    /// The steps cooked this time, and why.
    pub rebuilt: Vec<HlodRebuild>,
    /// Where the cook record went.
    pub record: PathBuf,
}

impl WorldHlodReport {
    /// Short lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "world {:x} hlod: {} proxies, {} steps, cache {} hits / {} rebuilt, {} verified",
            self.world.0,
            self.proxies,
            self.steps,
            self.cached,
            self.rebuilt.len(),
            self.verified
        )];
        for rebuild in &self.rebuilt {
            let which = if rebuild.impostors { "" } else { " (merged)" };
            out.push(format!(
                "rebuilt {}{which}: {}",
                rebuild.cell, rebuild.reason
            ));
        }
        out
    }
}

/// Cooks the HLOD of the world `world_file` describes for the project at `project`, whose
/// content is at `content`. With `out`, writes each proxy's mesh and descriptor there, named
/// by asset id.
pub fn cook_world_hlod(
    project: &Path,
    content: &Path,
    world_file: &Path,
    out: Option<&Path>,
) -> Result<WorldHlodReport, String> {
    let text = std::fs::read_to_string(world_file)
        .map_err(|e| format!("{}: {e}", world_file.display()))?;
    let file: WorldFile =
        euc_reflect::from_ron(&text).map_err(|e| format!("{}: {e}", world_file.display()))?;
    let world = u128::from_str_radix(file.world.trim_start_matches("0x"), 16)
        .map(AssetId)
        .map_err(|_| format!("world {:?} is not a hex asset id", file.world))?;
    let grid = GridDesc::new(
        file.grid.leaf_size_m,
        file.grid.levels,
        file.grid.size_log2,
        file.grid.slab_height_m,
    )
    .map_err(|e| e.to_string())?;

    // The meshes come from the project's own cook, so they are the bytes a build ships.
    let cooker = Cooker::new(project, content).map_err(|e| e.to_string())?;
    let mut db = AssetDb::open(
        content,
        DbSettings::load(project).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let report = cooker
        .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
        .map_err(|e| e.to_string())?;
    let mut meshes: BTreeMap<AssetId, Vec<u8>> = BTreeMap::new();
    let mut sources = Vec::with_capacity(file.objects.len());
    for object in &file.objects {
        let guid = object.guid;
        let found: Vec<_> = report
            .sources
            .iter()
            .filter(|source| source.path == object.mesh)
            .flat_map(|source| &source.artifacts)
            .filter(|artifact| artifact.type_id == types::MESH)
            .filter(|artifact| {
                object
                    .sub
                    .as_ref()
                    .is_none_or(|sub| artifact.sub_path.as_ref() == Some(sub))
            })
            .collect();
        let mesh = match found.as_slice() {
            [one] => *one,
            [] => {
                return Err(format!(
                    "object {guid}: {} cooked no mesh{}",
                    object.mesh,
                    object
                        .sub
                        .as_ref()
                        .map_or(String::new(), |sub| format!(" called {sub}"))
                ))
            }
            _ => {
                return Err(format!(
                    "object {guid}: {} cooked {} meshes; name one with `sub`",
                    object.mesh,
                    found.len()
                ))
            }
        };
        meshes.insert(mesh.id, mesh.bytes.clone());
        let asset = |path: &str| {
            db.by_path(path)
                .ok_or_else(|| format!("object {guid}: no asset at {path}"))
        };
        let (level, x, y, slab) = object.cell;
        let cell = CellId::new(level, x, y, slab)
            .ok_or_else(|| format!("object {guid}: no cell {level}/{x}/{y}/{slab}"))?;
        let (px, py, pz) = object.position;
        let (rx, ry, rz, rw) = object.rotation;
        let (sx, sy, sz) = object.scale;
        sources.push(HlodSource {
            guid,
            cell,
            mesh: mesh.id,
            mesh_hash: mesh.hash,
            position: WorldPos(DVec3::new(px, py, pz)),
            rotation: Quat {
                x: rx,
                y: ry,
                z: rz,
                w: rw,
            },
            scale: Vec3::new(sx, sy, sz),
            materials: object
                .materials
                .iter()
                .map(|path| asset(path))
                .collect::<Result<_, _>>()?,
            impostor: object.impostor.as_deref().map(asset).transpose()?,
        });
    }

    let runner = cooker.step_runner();
    let cook = HlodCooker {
        grid: &grid,
        world,
        meshes: &meshes,
        settings: HlodSettings::default(),
        runner: &runner,
        workers: cooker.settings().workers(),
    }
    .cook(&sources)
    .map_err(|e| e.to_string())?;

    let record_path = project
        .join(HLOD_RECORD_DIR)
        .join(format!("{:032x}.rec", world.0));
    // A missing or unreadable record is a first cook: every step is new.
    let previous = std::fs::read(&record_path)
        .ok()
        .and_then(|bytes| HlodCookRecord::decode(&bytes).ok())
        .filter(|record| record.world == world)
        .unwrap_or_default();
    let rebuilt = rebuild_reasons(&previous.steps, &cook.steps);
    let record = HlodCookRecord {
        world,
        steps: cook.steps.clone(),
    };
    let write = |path: &Path, bytes: &[u8]| {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    write(&record_path, &record.encode())?;
    if let Some(out) = out {
        for proxy in &cook.build.proxies {
            write(
                &out.join(format!("{:032x}.mesh", proxy.mesh_id.0)),
                &proxy.mesh,
            )?;
            write(
                &out.join(format!("{:032x}.hlod_desc", proxy.desc_id.0)),
                &proxy.desc_bytes,
            )?;
        }
    }
    Ok(WorldHlodReport {
        world,
        proxies: cook.build.proxies.len(),
        steps: cook.steps.len(),
        cached: cook.cached,
        verified: cook.verified,
        rebuilt,
        record: record_path,
    })
}
