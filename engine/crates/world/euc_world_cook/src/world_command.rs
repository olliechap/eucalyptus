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
//!     layers: [(id: 3, kind: TimeOfDay)],      // optional; priority and replicated optional
//!     objects: [
//!         (guid: 1, cell: (0, 512, 512, 0), mesh: "props/box.obj",
//!          position: (10.0, 0.0, 10.0)),     // rotation, scale, materials, impostor optional
//!         (guid: 2, cell: (0, 512, 512, 0), mesh: "props/box.obj", layer: Some(3),
//!          position: (20.0, 0.0, 10.0), flags: 1),
//!     ],
//! )
//! ```
//!
//! Every object is a static mesh (WPART-35): the command writes each cell's and data layer's
//! `static_meshes` payload ([`crate::build_static_meshes`]), drawn with the object's first
//! material and its `flags`, the renderer's instance flags (none when left out). Only base
//! objects feed the HLOD: a layer's objects come and go with the layer, and a proxy would draw
//! them while it is off. With `--out` it writes the payloads and the world manifest, which
//! lists them beside the proxies.
//!
//! A material is a content path, or `path#material/Name` for a material inside a scene (an
//! OBJ's or a glTF's). With [`HlodSettings::atlas_px`] above 0 the command bakes each proxy's
//! material atlas (WPART-16) from the same cook's cooked materials and textures, and writes it
//! beside the proxy's mesh and descriptor.
//!
//! Each cook keeps its steps in `.eucalyptus/hlod/<world>.rec` under the project, so the next
//! one reports why each proxy it cooked again was cooked ([`rebuild_reasons`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_asset_db::{types, AssetDb, AssetId, DbSettings};
use euc_asset_pipeline::{CookMode, CookTarget, Cooker};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_world::{CellId, DataLayerId, DataLayerKind, GridDesc, ManifestLayer};
use serde::Deserialize;

use crate::{
    build_static_meshes, rebuild_reasons, HlodCookRecord, HlodCooker, HlodMaterialBytes,
    HlodRebuild, HlodSettings, HlodSource, ManifestBuilder, StaticMeshObject,
};

/// Where a world's last HLOD cook record is kept, under the project.
pub const HLOD_RECORD_DIR: &str = ".eucalyptus/hlod";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldFile {
    world: String,
    #[serde(default)]
    grid: GridFile,
    /// The world's data layers.
    #[serde(default)]
    layers: Vec<LayerFile>,
    objects: Vec<ObjectFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerFile {
    id: u32,
    kind: DataLayerKind,
    #[serde(default)]
    priority: i16,
    #[serde(default)]
    replicated: bool,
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
    /// The data layer the object belongs to: one of the world's `layers`.
    #[serde(default)]
    layer: Option<u32>,
    /// The renderer's instance flags for its static mesh.
    #[serde(default)]
    flags: u32,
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
    /// The `static_meshes` payloads written, one per cell and layer with meshes (WPART-35).
    pub static_payloads: usize,
    /// The static meshes in them.
    pub static_meshes: usize,
    /// Where the world manifest went, with `--out`.
    pub manifest: Option<PathBuf>,
}

impl WorldHlodReport {
    /// Short lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "world {:x} hlod: {} proxies, {} steps, cache {} hits / {} rebuilt, {} verified; \
             {} static mesh payloads of {} meshes",
            self.world.0,
            self.proxies,
            self.steps,
            self.cached,
            self.rebuilt.len(),
            self.verified,
            self.static_payloads,
            self.static_meshes,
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

/// Cooks the HLOD and the static meshes of the world `world_file` describes for the project
/// at `project`, whose content is at `content`, with `settings`. With `out`, writes each
/// proxy's mesh, descriptor and atlas and each `static_meshes` payload there, named by asset
/// id, and the world manifest as `<world>.manifest`.
pub fn cook_world_hlod(
    project: &Path,
    content: &Path,
    world_file: &Path,
    out: Option<&Path>,
    settings: &HlodSettings,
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
    let layers: Vec<ManifestLayer> = file
        .layers
        .iter()
        .map(|layer| ManifestLayer {
            id: DataLayerId(layer.id),
            kind: layer.kind,
            priority: layer.priority,
            replicated: layer.replicated,
        })
        .collect();
    let mut meshes: BTreeMap<AssetId, Vec<u8>> = BTreeMap::new();
    let mut materials: BTreeMap<AssetId, HlodMaterialBytes> = BTreeMap::new();
    // Every cooked artifact by id, for the materials and the textures they name.
    let artifacts: BTreeMap<AssetId, &euc_asset_pipeline::Artifact> = report
        .sources
        .iter()
        .flat_map(|source| &source.artifacts)
        .map(|artifact| (artifact.id, artifact))
        .collect();
    let atlas = settings.atlas_px > 0;
    let mut sources = Vec::with_capacity(file.objects.len());
    let mut statics = Vec::with_capacity(file.objects.len());
    for object in &file.objects {
        let guid = object.guid;
        let layer = object.layer.map(DataLayerId);
        if let Some(layer) = layer
            && !layers.iter().any(|l| l.id == layer)
        {
            return Err(format!(
                "object {guid}: data layer {} is not in the world's layers",
                layer.0
            ));
        }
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
            if let Some((source, sub)) = path.split_once('#') {
                // A material inside a scene: the cook's artifact at that sub path.
                return report
                    .sources
                    .iter()
                    .filter(|s| s.path == source)
                    .flat_map(|s| &s.artifacts)
                    .find(|a| a.sub_path.as_deref() == Some(sub))
                    .map(|a| a.id)
                    .ok_or_else(|| format!("object {guid}: no asset at {path}"));
            }
            db.by_path(path)
                .ok_or_else(|| format!("object {guid}: no asset at {path}"))
        };
        let (level, x, y, slab) = object.cell;
        let cell = CellId::new(level, x, y, slab)
            .ok_or_else(|| format!("object {guid}: no cell {level}/{x}/{y}/{slab}"))?;
        let (px, py, pz) = object.position;
        let (rx, ry, rz, rw) = object.rotation;
        let (sx, sy, sz) = object.scale;
        let material_ids: Vec<AssetId> = object
            .materials
            .iter()
            .map(|path| asset(path))
            .collect::<Result<_, _>>()?;
        let mut material_hashes = Vec::new();
        if atlas {
            for (id, path) in material_ids.iter().zip(&object.materials) {
                let bytes = match materials.get(id) {
                    Some(bytes) => bytes.clone(),
                    None => {
                        let bytes = cooked_material(&artifacts, *id)
                            .map_err(|e| format!("object {guid}: material {path}: {e}"))?;
                        materials.insert(*id, bytes.clone());
                        bytes
                    }
                };
                material_hashes.push(bytes.content_hash());
            }
        }
        let source = HlodSource {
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
            materials: material_ids,
            material_hashes,
            impostor: object.impostor.as_deref().map(asset).transpose()?,
        };
        statics.push(StaticMeshObject {
            guid,
            cell,
            layer,
            mesh: source.mesh,
            material: source.materials.first().copied().unwrap_or(AssetId::NONE),
            position: source.position,
            rotation: source.rotation,
            scale: source.scale,
            flags: object.flags,
        });
        if layer.is_none() {
            sources.push(source);
        }
    }
    let statics = build_static_meshes(&grid, world, &statics).map_err(|e| e.to_string())?;

    let runner = cooker.step_runner();
    let cook = HlodCooker {
        grid: &grid,
        world,
        meshes: &meshes,
        materials: &materials,
        settings: *settings,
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
    let mut manifest = None;
    if let Some(out) = out {
        for payload in &statics.payloads {
            write(
                &out.join(format!("{:032x}.static_meshes", payload.asset.0)),
                &payload.bytes,
            )?;
        }
        let mut builder = ManifestBuilder::new(grid);
        for layer in &layers {
            builder.add_layer(*layer);
        }
        cook.build.add_to_manifest(&mut builder);
        statics.add_to_manifest(&mut builder);
        let bytes = builder.finish().map_err(|e| e.to_string())?;
        let path = out.join(format!("{:032x}.manifest", world.0));
        write(&path, &bytes)?;
        manifest = Some(path);
        for proxy in &cook.build.proxies {
            write(
                &out.join(format!("{:032x}.mesh", proxy.mesh_id.0)),
                &proxy.mesh,
            )?;
            write(
                &out.join(format!("{:032x}.hlod_desc", proxy.desc_id.0)),
                &proxy.desc_bytes,
            )?;
            if !proxy.atlas.is_empty() {
                write(
                    &out.join(format!("{:032x}.hlod_atlas", proxy.atlas_id.0)),
                    &proxy.atlas,
                )?;
            }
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
        static_payloads: statics.payloads.len(),
        static_meshes: statics.payloads.iter().map(|p| p.meshes).sum(),
        manifest,
    })
}

/// A cooked material and the cooked textures it names, from the cook's artifacts.
fn cooked_material(
    artifacts: &BTreeMap<AssetId, &euc_asset_pipeline::Artifact>,
    id: AssetId,
) -> Result<HlodMaterialBytes, String> {
    let artifact = artifacts
        .get(&id)
        .filter(|a| a.type_id == types::MATERIAL)
        .ok_or("the cook made no such material")?;
    // Every cooked texture's id, so the material's slots read whatever they name; then only
    // the textures it names are kept, in the order it names them.
    let all: Vec<AssetId> = artifacts
        .values()
        .filter(|a| a.type_id == types::TEXTURE)
        .map(|a| a.id)
        .collect();
    let material =
        euc_asset_pipeline::decode_material(&artifact.bytes, &all).map_err(|e| e.to_string())?;
    let mut textures: Vec<(AssetId, Vec<u8>)> = Vec::new();
    for slot in [
        material.base_color_texture,
        material.metallic_roughness_texture,
        material.normal_texture,
        material.occlusion_texture,
        material.emissive_texture,
    ]
    .into_iter()
    .flatten()
    {
        let texture = all[slot.texture as usize];
        if !textures.iter().any(|(t, _)| *t == texture) {
            textures.push((texture, artifacts[&texture].bytes.clone()));
        }
    }
    Ok(HlodMaterialBytes {
        material: artifact.bytes.clone(),
        textures,
    })
}
