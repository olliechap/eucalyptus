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
//! Interiors and the portals into them (WPART-41) are two more optional lists, and an object
//! inside an interior names it in place of its cell:
//!
//! ```ron
//! interiors: [(id: 1, bounds: ((10.0, 0.0, 10.0), (18.0, 3.0, 16.0)))],
//! portals: [(
//!     id: 1, from: 1, to: None, kind: Door, starts_open: false, starts_sealed: false,
//!     door: Some(77), centre: (14.0, 1.1, 10.0), normal: (0.0, 0.0, -1.0),
//!     half_extents: (0.5, 1.1),
//! )],
//! objects: [(guid: 9, interior: Some(1), mesh: "props/table.gltf",
//!            position: (12.0, 0.0, 12.0))],
//! ```
//!
//! A portal's `to` (the exterior when left out), `door` (none), `starts_open` and
//! `starts_sealed` (false) are optional. The cook computes an interior's host cell from its
//! bounds, so an object has `cell` or `interior`, never both, and one in an interior has no
//! `layer` and no `impostor`; its pivot is inside the interior's bounds. Interiors never feed the
//! HLOD. What [`ManifestBuilder::finish`] refuses, the command refuses, with or without `--out`
//! when the world has interiors or portals.
//!
//! Every object is a static mesh (WPART-35): the command writes each cell's and data layer's
//! `static_meshes` payload ([`crate::build_static_meshes`]), drawn with the object's first
//! material and its `flags`, the renderer's instance flags (none when left out). Only base
//! objects feed the HLOD: a layer's objects come and go with the layer, and a proxy would draw
//! them while it is off. With `--out` it writes the payloads and the world manifest, which
//! lists them beside the proxies.
//!
//! An object whose mesh's source has a `collision` importer setting also collides (PHYS-06c):
//! the command writes each cell's and data layer's `static_colliders` payload
//! ([`crate::build_static_colliders`]) from the colliders the same cook made, with the object's
//! scale baked in, for the project's `physics.region_size_m` (`config/physics.ron`): cook the
//! world again when that changes. `collides: false` leaves an object out, and `physics_material`,
//! `collision_layer` and `user_tag` (0 when left out) are what physics is told of it. The
//! colliders of an object in an interior are its host cell's: they are there whenever the host
//! is, not only while the interior is.
//!
//! A material is a content path, or `path#material/Name` for a material inside a scene (an
//! OBJ's or a glTF's). With [`HlodSettings::atlas_px`] above 0 the command bakes each proxy's
//! material atlas (WPART-16) from the same cook's cooked materials and textures, and writes it
//! beside the proxy's mesh and descriptor.
//!
//! Each cook keeps its steps in `.eucalyptus/hlod/<world>.rec` under the project, so the next
//! one reports why each proxy it cooked again was cooked ([`rebuild_reasons`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_asset_db::{types, AssetDb, AssetId, DbSettings};
use euc_asset_pipeline::collider_cook::ColliderCookSettings;
use euc_asset_pipeline::{CookMode, CookTarget, Cooker};
use euc_ecs::EntityGuid;
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::Values;
use euc_world::{
    CellId, DataLayerId, DataLayerKind, GridDesc, InteriorId, ManifestLayer, PortalId, PortalKind,
    PORTAL_STARTS_OPEN, PORTAL_STARTS_SEALED,
};
use serde::Deserialize;

use crate::{
    build_interior_static_meshes, build_static_colliders, build_static_meshes,
    physics_region_size_m, rebuild_reasons, scale_cooked_shape, ColliderShape, HlodCookRecord,
    HlodCooker, HlodMaterialBytes, HlodRebuild, HlodSettings, HlodSource, InteriorDesc,
    InteriorStaticMesh, ManifestBuilder, PortalDesc, StaticColliderObject, StaticMeshError,
    StaticMeshObject,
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
    /// The world's interiors (WPART-41).
    #[serde(default)]
    interiors: Vec<InteriorFile>,
    /// The portals that join them to the exterior and to each other.
    #[serde(default)]
    portals: Vec<PortalFile>,
    objects: Vec<ObjectFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InteriorFile {
    id: u32,
    /// The low corner, then the high one, in metres.
    bounds: ((f64, f64, f64), (f64, f64, f64)),
}

impl InteriorFile {
    fn desc(&self) -> InteriorDesc {
        InteriorDesc {
            id: InteriorId(self.id),
            bounds: DAabb {
                min: world_pos(self.bounds.0),
                max: world_pos(self.bounds.1),
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PortalFile {
    id: u32,
    from: u32,
    /// `None` is the exterior.
    #[serde(default)]
    to: Option<u32>,
    kind: PortalKindFile,
    #[serde(default)]
    starts_open: bool,
    #[serde(default)]
    starts_sealed: bool,
    /// The door entity's guid.
    #[serde(default)]
    door: Option<u64>,
    centre: (f64, f64, f64),
    normal: (f32, f32, f32),
    half_extents: (f32, f32),
}

#[derive(Clone, Copy, Deserialize)]
enum PortalKindFile {
    Door,
    Opening,
}

impl PortalFile {
    fn desc(&self) -> PortalDesc {
        let flag = |on: bool, bit: u16| if on { bit } else { 0 };
        PortalDesc {
            id: PortalId(self.id),
            from: InteriorId(self.from),
            to: self.to.map(InteriorId),
            kind: match self.kind {
                PortalKindFile::Door => PortalKind::Door,
                PortalKindFile::Opening => PortalKind::Opening,
            },
            flags: flag(self.starts_open, PORTAL_STARTS_OPEN)
                | flag(self.starts_sealed, PORTAL_STARTS_SEALED),
            door: self.door.map(EntityGuid),
            centre: world_pos(self.centre),
            normal: self.normal.into(),
            half_extents: self.half_extents.into(),
        }
    }
}

fn world_pos((x, y, z): (f64, f64, f64)) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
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
    /// `(level, x, y, slab)`. For an object outside, and only for one: the cook computes the
    /// host cell of one in an interior.
    #[serde(default, deserialize_with = "present")]
    cell: Option<(u8, u32, u32, u8)>,
    /// The interior the object is in: one of the world's `interiors`.
    #[serde(default)]
    interior: Option<u32>,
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
    /// Whether its mesh's cooked collider, if it has one, is in the world.
    #[serde(default = "yes")]
    collides: bool,
    /// The physics material's id.
    #[serde(default)]
    physics_material: u16,
    /// 0 to 63.
    #[serde(default)]
    collision_layer: u8,
    /// What a physics query's hit on it reports as its user tag.
    #[serde(default)]
    user_tag: u32,
}

fn yes() -> bool {
    true
}

/// An optional field written without `Some`, as `cell` was before it became optional.
fn present<'de, D, T>(from: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(from).map(Some)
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
    /// The world's interiors and portals, and the static meshes inside interiors, which
    /// `static_payloads` and `static_meshes` do not count (WPART-41).
    pub interiors: usize,
    pub portals: usize,
    pub interior_static_meshes: usize,
    /// The `static_colliders` payloads written, one per cell and layer with colliders, and the
    /// colliders in them, interiors' included (PHYS-06c).
    pub collider_payloads: usize,
    pub static_colliders: usize,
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
        if self.interiors > 0 {
            out.push(format!(
                "{} interiors, {} portals, {} interior static meshes",
                self.interiors, self.portals, self.interior_static_meshes
            ));
        }
        if self.collider_payloads > 0 {
            out.push(format!(
                "{} static collider payloads of {} colliders",
                self.collider_payloads, self.static_colliders
            ));
        }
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
/// proxy's mesh, descriptor and atlas and each `static_meshes` payload there (a cell's, a
/// layer's or an interior's), named by asset id, and the world manifest as `<world>.manifest`.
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
    let interiors: Vec<InteriorDesc> = file.interiors.iter().map(InteriorFile::desc).collect();
    let portals: Vec<PortalDesc> = file.portals.iter().map(PortalFile::desc).collect();
    // What the world file alone can say is wrong is said before anything is cooked.
    let mut guids = BTreeSet::new();
    let mut places = Vec::with_capacity(file.objects.len());
    for object in &file.objects {
        if !guids.insert(object.guid) {
            return Err(StaticMeshError::DuplicateGuid(object.guid).to_string());
        }
        places.push(place(object, &grid, &interiors)?);
    }

    // The meshes come from the project's own cook, so they are the bytes a build ships.
    let cooker = Cooker::new(project, content).map_err(|e| e.to_string())?;
    let region_size_m = region_size_m(project)?;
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
    let mut interior_statics = Vec::new();
    // Each collider's object, its bytes with the object's scale in them, and its cell.
    let mut scaled: BTreeMap<ScaledCollider, Vec<u8>> = BTreeMap::new();
    let mut colliding: Vec<(&ObjectFile, CellId, ScaledCollider)> = Vec::new();
    for (object, &(cell, interior)) in file.objects.iter().zip(&places) {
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
        if object.collides
            && let Some(collider) = collider_of(&report.sources, &object.mesh, mesh)
        {
            let (x, y, z) = object.scale;
            let key = (collider.id, [x, y, z].map(f32::to_bits));
            if let std::collections::btree_map::Entry::Vacant(slot) = scaled.entry(key) {
                let bytes = scale_cooked_shape(&collider.bytes, Vec3::new(x, y, z))
                    .map_err(|e| format!("object {guid}: its collider {e}"))?;
                slot.insert(bytes);
            }
            colliding.push((object, cell, key));
        }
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
        let (rx, ry, rz, rw) = object.rotation;
        let (sx, sy, sz) = object.scale;
        let material_ids: Vec<AssetId> = object
            .materials
            .iter()
            .map(|path| asset(path))
            .collect::<Result<_, _>>()?;
        let mut material_hashes = Vec::new();
        // An interior's materials are never baked: it is no HLOD source.
        if atlas && interior.is_none() {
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
            position: world_pos(object.position),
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
        let mesh = StaticMeshObject {
            guid,
            cell,
            layer,
            mesh: source.mesh,
            material: source.materials.first().copied().unwrap_or(AssetId::NONE),
            position: source.position,
            rotation: source.rotation,
            scale: source.scale,
            flags: object.flags,
        };
        if let Some(interior) = interior {
            interior_statics.push(InteriorStaticMesh { interior, mesh });
            continue;
        }
        statics.push(mesh);
        if layer.is_none() {
            sources.push(source);
        }
    }
    let statics = build_static_meshes(&grid, world, &statics).map_err(|e| e.to_string())?;
    let colliders: Vec<StaticColliderObject<'_>> = colliding
        .iter()
        .map(|(object, cell, key)| {
            let (x, y, z, w) = object.rotation;
            StaticColliderObject {
                guid: object.guid,
                cell: *cell,
                layer: object.layer.map(DataLayerId),
                shape: ColliderShape::Cooked(&scaled[key]),
                position: world_pos(object.position),
                rotation: Quat { x, y, z, w },
                material: object.physics_material,
                collision_layer: object.collision_layer,
                user_tag: object.user_tag,
            }
        })
        .collect();
    let colliders = build_static_colliders(&grid, region_size_m, world, &colliders)
        .map_err(|e| e.to_string())?;
    let interior_statics =
        build_interior_static_meshes(&grid, world, &interiors, &interior_statics)
            .map_err(|e| e.to_string())?;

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

    // Finished before anything is written, and without `--out` too when the world has interiors
    // or portals: `finish` holds their rules.
    let manifest_bytes = if out.is_some() || !interiors.is_empty() || !portals.is_empty() {
        let mut builder = ManifestBuilder::new(grid);
        for layer in &layers {
            builder.add_layer(*layer);
        }
        cook.build.add_to_manifest(&mut builder);
        statics.add_to_manifest(&mut builder);
        colliders.add_to_manifest(&mut builder);
        for interior in &interiors {
            builder.add_interior(*interior);
        }
        for portal in &portals {
            builder.add_portal(*portal);
        }
        interior_statics.add_to_manifest(&mut builder);
        Some(builder.finish().map_err(|e| e.to_string())?)
    } else {
        None
    };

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
    if let (Some(out), Some(bytes)) = (out, manifest_bytes) {
        let cells = statics.payloads.iter().map(|p| (p.asset, &p.bytes));
        let rooms = interior_statics.payloads.iter();
        for (asset, bytes) in cells.chain(rooms.map(|p| (p.asset, &p.bytes))) {
            write(&out.join(format!("{:032x}.static_meshes", asset.0)), bytes)?;
        }
        for payload in &colliders.payloads {
            let name = format!("{:032x}.static_colliders", payload.asset.0);
            write(&out.join(name), &payload.bytes)?;
        }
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
        // By id: the manifest takes the same one listed twice as one.
        interiors: interiors
            .iter()
            .map(|i| i.id)
            .collect::<BTreeSet<_>>()
            .len(),
        portals: portals.iter().map(|p| p.id).collect::<BTreeSet<_>>().len(),
        interior_static_meshes: interior_statics.payloads.iter().map(|p| p.meshes).sum(),
        collider_payloads: colliders.payloads.len(),
        static_colliders: colliders.payloads.iter().map(|p| p.colliders).sum(),
        manifest,
    })
}

/// The project's physics region size, or the default's when it saves none.
fn region_size_m(project: &Path) -> Result<f64, String> {
    let path = project.join(ColliderCookSettings::CONFIG_PATH);
    let values = match std::fs::read_to_string(&path) {
        Ok(text) => Values::from_ron(&text).map_err(|e| format!("{}: {e}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Values::default(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    Ok(physics_region_size_m(&values))
}

/// A cooked collider and the bits of the scale an object gives it.
type ScaledCollider = (AssetId, [u32; 3]);

/// The collider the project's cook made for `mesh`, a mesh of the source at `path`: beside it at
/// `collider/<name>` when the source's `collision` setting asks for one.
fn collider_of<'a>(
    sources: &'a [euc_asset_pipeline::SourceCook],
    path: &str,
    mesh: &euc_asset_pipeline::Artifact,
) -> Option<&'a euc_asset_pipeline::Artifact> {
    let name = mesh.sub_path.as_deref()?.strip_prefix("mesh/")?;
    sources
        .iter()
        .filter(|source| source.path == path)
        .flat_map(|source| &source.artifacts)
        .find(|artifact| {
            artifact.type_id == types::COLLIDER
                && artifact
                    .sub_path
                    .as_deref()
                    .and_then(|sub| sub.strip_prefix("collider/"))
                    == Some(name)
        })
}

/// The cell `object` goes in, and its interior when it is in one: the cell is then the
/// interior's host. Its pivot and layer are checked by [`build_interior_static_meshes`].
fn place(
    object: &ObjectFile,
    grid: &GridDesc,
    interiors: &[InteriorDesc],
) -> Result<(CellId, Option<InteriorId>), String> {
    let guid = object.guid;
    let interior = match (object.cell, object.interior) {
        (Some((level, x, y, slab)), None) => {
            return CellId::new(level, x, y, slab)
                .map(|cell| (cell, None))
                .ok_or_else(|| format!("object {guid}: no cell {level}/{x}/{y}/{slab}"));
        }
        (None, Some(interior)) => InteriorId(interior),
        (Some(_), Some(_)) => {
            return Err(format!(
                "object {guid}: it has a `cell` and an `interior`; the cook computes the \
                 interior's cell"
            ))
        }
        (None, None) => {
            return Err(format!(
                "object {guid}: it has no `cell` and no `interior`; name one"
            ))
        }
    };
    if object.impostor.is_some() {
        return Err(format!(
            "object {guid}: it is in an interior and has an `impostor`; interiors never feed the \
             HLOD"
        ));
    }
    let Some(desc) = interiors.iter().find(|desc| desc.id == interior) else {
        return Err(StaticMeshError::UnknownInterior { guid, interior }.to_string());
    };
    Ok((grid.assign(desc.bounds).cell, Some(interior)))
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
