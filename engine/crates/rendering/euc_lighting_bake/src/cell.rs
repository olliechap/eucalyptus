//! Bakes from cooked content (LGT-22): a leaf cell of a cooked world turned into a
//! [`BakeScene`], then its probe volumes, lightmaps and reflection captures baked through the
//! existing cook steps.
//!
//! [`cell_scene`] reads only cooked bytes: the world manifest, the `static_meshes` (`MSTM`) and
//! `static_lighting` (`MSLG`) payloads of every cell whose content comes within
//! [`CellBakeSettings::margin_m`] of the cell, at any level, and the cooked meshes (`MSH2`) and
//! materials those name, through [`BakeContent`]. The scene's origin is the cell's centre, so a
//! cell far from the world origin keeps its precision. Instances are transformed with plain
//! `f32` arithmetic in manifest and payload order, so the scene's bytes do not depend on the
//! machine or on the order the content answers in, and they are what every step is keyed by: a
//! rebake after an edit traces again only the cells whose scene the edit changed.
//!
//! Interiors (WPART-46) are in every scene they come near: a room's walls and furniture shade the
//! leaf cells' probes. [`interior_scene`] is the scene round one interior, and
//! [`CellBaker::bake_interior`] bakes an atlas for its lightmapped meshes over it and probes of the
//! room's own (LGT-67), which stream with the interior. What is in the room reads those and not its
//! cells', whose neighbours are outside of the walls. A door that moves is no static mesh, so its
//! opening is baked open.
//!
//! [`CellBaker::bake_cell`] bakes, per time-of-day key ([`TimeKey`]), a probe volume over the
//! cell (`euc.lighting.probe_bake`) and, for the cell's lightmapped instances (those whose cooked
//! mesh has a second UV set), a lightmap atlas (`euc.lighting.lightmap_bake`); then each of the
//! cell's authored captures (`euc.lighting.capture_bake`) under the first key, relit at every
//! key's sun (LGT-31). Everything goes through the cook's step runner, so it is cached, local or
//! shared, double-cook sampled, and the same bytes on any worker count.

use std::collections::BTreeMap;
use std::path::Path;

use euc_asset_db::AssetId;
use euc_asset_pipeline::decode_cooked_mesh;
use euc_ddc::StepRunner;
use euc_lighting::captures::CaptureDesc;
use euc_lighting::units;
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::{SettingValue, Values};
use euc_world::{
    room_of, CellId, InteriorId, InteriorRecord, StaticLightShape, StaticLighting, StaticMeshes,
    WorldManifest, STATIC_LIGHTING_KIND, STATIC_MESHES_KIND,
};

use crate::capture::{CaptureBakeCook, CaptureBakeSettings, CaptureBaker, SunKeys};
use crate::lighting_payload::capture_desc;
use crate::lightmap::{
    LightmapBaker, LightmapCook, LightmapInstance, LightmapReceivers, LightmapSettings,
    MAX_SAMPLES_PER_TEXEL,
};
use crate::scene::V3;
use crate::uv::{LightmapMesh, MAX_LIGHTMAP_SIZE};
use crate::{
    BakeError, BakeMaterial, BakePoint, BakeScene, BakeSun, ProbeBakeCook, ProbeBakeSettings,
    ProbeBaker, MAX_RAYS_PER_PROBE,
};
use euc_lighting::probes::MAX_PROBES;
use euc_lighting::ProbeVolume;

/// Most time-of-day keys a bake takes (the module spec's example: 8 keys interpolated).
pub const MAX_TIME_KEYS: usize = 8;

/// The project settings the cell bake reads, by key (`config/lighting-gi.ron`).
pub mod keys {
    pub const PROBE_MIN_SPACING_M: &str = "r.gi.bake_probe_min_spacing_m";
    pub const PROBE_MAX_SPACING_M: &str = "r.gi.bake_probe_max_spacing_m";
    pub const MAX_PROBES_PER_CELL: &str = "r.gi.bake_max_probes_per_cell";
    pub const RAYS_PER_PROBE: &str = "r.gi.bake_rays_per_probe";
    pub const MARGIN_M: &str = "r.gi.bake_margin_m";
    pub const LIGHTMAP_TEXELS_PER_M: &str = "r.gi.lightmap_texels_per_m";
    pub const LIGHTMAP_MAX_SIZE: &str = "r.gi.lightmap_max_size";
}

/// Where a cell bake reads cooked content from.
pub trait BakeContent: Sync {
    /// A cell payload's bytes (decompressed), by the asset the manifest names.
    fn payload(&self, asset: AssetId) -> Result<Vec<u8>, String>;
    /// A cooked mesh's bytes (`MSH2`).
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>;
    /// What a cooked material is to the bake: its base colour and emission as Lambert.
    /// [`AssetId::NONE`] is the default material.
    fn material(&self, material: AssetId) -> Result<BakeMaterial, String>;
}

/// The sky and sun of one time of day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeKey {
    pub sun: Option<BakeSun>,
    /// Sky radiance above the horizon, nits.
    pub sky_upper: V3,
    /// Sky radiance below the horizon, nits.
    pub sky_lower: V3,
}

/// How a cell is baked. The defaults are those of the `r.gi.bake_*` and `r.gi.lightmap_*`
/// settings.
#[derive(Clone, Debug, PartialEq)]
pub struct CellBakeSettings {
    /// One to [`MAX_TIME_KEYS`]; each bakes its own probe volume and lightmap.
    pub keys: Vec<TimeKey>,
    /// The finest probe spacing (`r.gi.bake_probe_min_spacing_m`).
    pub min_spacing_m: f32,
    /// The widest (`r.gi.bake_probe_max_spacing_m`): the spacing of a cell with no geometry of
    /// its own, and the most the spacing doubles to.
    pub max_spacing_m: f32,
    /// The spacing doubles while a cell would have more probes (`r.gi.bake_max_probes_per_cell`).
    pub max_probes: u32,
    /// `r.gi.bake_rays_per_probe`.
    pub rays_per_probe: u32,
    /// How far beyond the cell the scene reaches (`r.gi.bake_margin_m`).
    pub margin_m: f32,
    /// `None` bakes no lightmaps.
    pub lightmap: Option<LightmapSettings>,
    /// Paths a capture texel traces; 0 bakes no captures.
    pub capture_samples: u32,
    pub seed: u32,
}

impl CellBakeSettings {
    pub fn new(keys: Vec<TimeKey>) -> Self {
        Self {
            keys,
            min_spacing_m: 2.0,
            max_spacing_m: 8.0,
            max_probes: 32_768,
            rays_per_probe: 1024,
            margin_m: 16.0,
            lightmap: Some(LightmapSettings::new()),
            capture_samples: 64,
            seed: 0,
        }
    }

    /// The defaults with the project's values, each clamped to its declared range.
    pub fn from_values(keys: Vec<TimeKey>, values: &Values) -> Self {
        let mut out = Self::new(keys);
        let num = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        if let Some(v) = num(keys::PROBE_MIN_SPACING_M, 0.5, 32.0) {
            out.min_spacing_m = v as f32;
        }
        if let Some(v) = num(keys::PROBE_MAX_SPACING_M, 0.5, 32.0) {
            out.max_spacing_m = v as f32;
        }
        if let Some(v) = num(keys::MAX_PROBES_PER_CELL, 64.0, f64::from(MAX_PROBES)) {
            out.max_probes = v as u32;
        }
        if let Some(v) = num(keys::RAYS_PER_PROBE, 16.0, 65_536.0) {
            out.rays_per_probe = v as u32;
        }
        if let Some(v) = num(keys::MARGIN_M, 0.0, 256.0) {
            out.margin_m = v as f32;
        }
        if let Some(lightmap) = &mut out.lightmap {
            if let Some(v) = num(keys::LIGHTMAP_TEXELS_PER_M, 0.25, 64.0) {
                lightmap.texels_per_m = v as f32;
            }
            if let Some(v) = num(keys::LIGHTMAP_MAX_SIZE, 256.0, f64::from(MAX_LIGHTMAP_SIZE)) {
                lightmap.max_size = v as u32;
            }
        }
        out
    }

    /// [`Self::from_values`] with the project's `config/lighting-gi.ron`; a missing file
    /// keeps the defaults.
    pub fn load(keys: Vec<TimeKey>, project_root: &Path) -> Result<Self, BakeError> {
        let path = project_root.join(crate::MeshGiSettings::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(keys, &values))
                .map_err(|e| BakeError::BadSettings(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::new(keys)),
            Err(e) => Err(BakeError::BadSettings(format!("{}: {e}", path.display()))),
        }
    }

    /// Why these settings cannot bake, if they cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: &str| Err(BakeError::BadSettings(why.to_string()));
        if self.keys.is_empty() || self.keys.len() > MAX_TIME_KEYS {
            return bad("a cell bake needs 1 to 8 time keys");
        }
        if !(self.min_spacing_m.is_finite()
            && self.min_spacing_m > 0.0
            && self.max_spacing_m.is_finite()
            && self.max_spacing_m >= self.min_spacing_m)
        {
            return bad("the probe spacings must be positive, the widest no finer than the finest");
        }
        if self.max_probes == 0 || self.max_probes > MAX_PROBES {
            return bad("a cell's probe budget must be 1 to 2^20");
        }
        if self.rays_per_probe == 0 || self.rays_per_probe > MAX_RAYS_PER_PROBE {
            return bad("rays per probe must be 1 to 2^20");
        }
        if !(self.margin_m.is_finite() && self.margin_m >= 0.0) {
            return bad("the margin must be finite and not negative");
        }
        if self.capture_samples > crate::MAX_SAMPLES_PER_CAPTURE_TEXEL {
            return bad("capture samples must be 0 to 2^16");
        }
        if let Some(lightmap) = &self.lightmap {
            lightmap.check()?;
            if lightmap.samples_per_texel > MAX_SAMPLES_PER_TEXEL {
                return bad("lightmap samples per texel must be 1 to 2^16");
            }
        }
        for key in &self.keys {
            let mut scene = BakeScene::default();
            apply_key(&mut scene, key);
            scene.check()?;
        }
        Ok(())
    }
}

/// A cell's bake scene and what is baked over it.
#[derive(Clone, Debug, PartialEq)]
pub struct CellScene {
    pub cell: CellId,
    /// Lit by the first key.
    pub scene: BakeScene,
    /// The cell's probe grid, adaptively spaced; rays and seed from the settings.
    pub probes: ProbeBakeSettings,
    /// The cell's lightmapped instances.
    pub receivers: LightmapReceivers,
    /// Each receiver instance's index in the cell's `static_meshes` payload, in order.
    pub receiver_instances: Vec<u32>,
    /// The cell's other static instances' indices in its `static_meshes` payload: casters only.
    pub caster_instances: Vec<u32>,
    /// Where each of the scene's point lights came from, in its order: the cell and the light's
    /// index in that cell's `static_lighting` payload (LGT-37 names the shadow channels' lights
    /// by them).
    pub point_sources: Vec<(CellId, u32)>,
    /// The cell's authored captures.
    pub captures: Vec<CaptureDesc>,
    /// Triangles of the cell's own instances (the rest are its neighbours').
    pub own_triangles: usize,
}

/// An interior's bake scene and what is baked over it (WPART-46): its own lightmapped meshes, and
/// its own probes for the rest of the room (LGT-67).
#[derive(Clone, Debug, PartialEq)]
pub struct InteriorScene {
    pub interior: InteriorId,
    pub host: CellId,
    /// Lit by the first key; its origin is the middle of the interior's bounds.
    pub scene: BakeScene,
    /// The room's probe grid, all of it in the bounds; rays and seed from the settings.
    pub probes: ProbeBakeSettings,
    /// The interior's lightmapped instances.
    pub receivers: LightmapReceivers,
    /// Each receiver instance's index in the interior's `static_meshes` payload, in order.
    pub receiver_instances: Vec<u32>,
    /// The interior's other static instances: casters only.
    pub caster_instances: Vec<u32>,
    /// As [`CellScene::point_sources`].
    pub point_sources: Vec<(CellId, u32)>,
}

fn apply_key(scene: &mut BakeScene, key: &TimeKey) {
    scene.sun = key.sun;
    scene.sky_upper = key.sky_upper;
    scene.sky_lower = key.sky_lower;
}

/// The rotation matrix of a unit quaternion, rows; plain `f32`.
fn rotation(q: Quat) -> [V3; 3] {
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    [
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)],
        [2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)],
        [2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)],
    ]
}

fn relative(p: WorldPos, origin: WorldPos) -> V3 {
    let d = p.relative_to(origin);
    [d.x, d.y, d.z]
}

fn instance_transform(
    origin: WorldPos,
    position: WorldPos,
    rot: Quat,
    scale: Vec3,
) -> LightmapInstance {
    let r = rotation(rot);
    let t = relative(position, origin);
    let s = [scale.x, scale.y, scale.z];
    LightmapInstance {
        mesh: 0,
        transform: std::array::from_fn(|row| {
            [r[row][0] * s[0], r[row][1] * s[1], r[row][2] * s[2], t[row]]
        }),
    }
}

/// `p` moved by `r` (rows) and `t`.
fn place(r: &[V3; 3], t: V3, p: V3) -> V3 {
    std::array::from_fn(|row| r[row][0] * p[0] + r[row][1] * p[1] + r[row][2] * p[2] + t[row])
}

/// The first quadrant of a sixteen-gon's corner directions, exact to `f32`.
const QUADRANT: [f32; 5] = [1.0, 0.923_879_5, 0.707_106_77, 0.382_683_43, 0.0];

/// Corner `k` of sixteen round a unit circle: `(cos, sin)` of `k × 22.5°`.
fn disc_corner(k: usize) -> (f32, f32) {
    let (q, i) = (k / 4 % 4, k % 4);
    match q {
        0 => (QUADRANT[i], QUADRANT[4 - i]),
        1 => (-QUADRANT[4 - i], QUADRANT[i]),
        2 => (-QUADRANT[i], -QUADRANT[4 - i]),
        _ => (QUADRANT[4 - i], -QUADRANT[i]),
    }
}

/// An axis-aligned box in scene space.
#[derive(Clone, Copy)]
struct Reach {
    min: V3,
    max: V3,
}

impl Reach {
    fn holds(&self, p: V3) -> bool {
        (0..3).all(|k| p[k] >= self.min[k] && p[k] <= self.max[k])
    }

    fn touches(&self, tri: &[V3; 3]) -> bool {
        (0..3).all(|k| {
            let lo = tri[0][k].min(tri[1][k]).min(tri[2][k]);
            let hi = tri[0][k].max(tri[1][k]).max(tri[2][k]);
            hi >= self.min[k] && lo <= self.max[k]
        })
    }
}

/// Reads cooked meshes and materials once each for one scene.
struct Loader<'a> {
    content: &'a dyn BakeContent,
    meshes: BTreeMap<AssetId, (LightmapMesh, bool)>,
    materials: BTreeMap<AssetId, u32>,
}

impl Loader<'_> {
    /// The mesh's triangles, and whether it has lightmap UVs.
    fn mesh(&mut self, id: AssetId) -> Result<&(LightmapMesh, bool), BakeError> {
        if !self.meshes.contains_key(&id) {
            let bad =
                |e: &dyn std::fmt::Display| BakeError::BadMesh(format!("mesh {:x}: {e}", id.0));
            let bytes = self.content.cooked_mesh(id).map_err(|e| bad(&e))?;
            let ir = decode_cooked_mesh(&bytes).map_err(|e| bad(&e))?;
            let mesh = LightmapMesh::from_mesh(&ir, 0);
            let lit = mesh.uvs.is_some();
            let mesh = if lit {
                mesh
            } else {
                LightmapMesh::new(mesh.positions, mesh.indices)
            };
            mesh.check().map_err(|e| bad(&e))?;
            self.meshes.insert(id, (mesh, lit));
        }
        Ok(&self.meshes[&id])
    }

    fn material(&mut self, scene: &mut BakeScene, id: AssetId) -> Result<u32, BakeError> {
        if let Some(index) = self.materials.get(&id) {
            return Ok(*index);
        }
        let material = self
            .content
            .material(id)
            .map_err(|e| BakeError::BadScene(format!("material {:x}: {e}", id.0)))?;
        let index = scene.material(material);
        self.materials.insert(id, index);
        Ok(index)
    }
}

/// The bake scene of leaf cell `cell` of `manifest`, lit by `settings`' first key, with its
/// probe grid, its lightmap receivers and its captures. The cell's height covers every interior
/// over its footprint, so a basement has probes.
pub fn cell_scene<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    content: &dyn BakeContent,
    cell: CellId,
    settings: &CellBakeSettings,
) -> Result<CellScene, BakeError> {
    settings.check()?;
    let grid = manifest.grid();
    let in_cell = |why: String| BakeError::BadScene(format!("cell {cell}: {why}"));
    let record = manifest
        .find(cell)
        .ok_or_else(|| in_cell("not in the world's manifest".into()))?;
    let footprint = cell.bounds(grid);
    let (mut low, mut high) = (f64::from(record.min_y), f64::from(record.max_y));
    if !(low.is_finite() && high.is_finite() && high >= low) {
        (low, high) = (0.0, 0.0);
    }
    let mut has_rooms = false;
    for room in manifest.interiors() {
        if over_footprint(&room, footprint) {
            low = low.min(room.bounds.min.0.y);
            high = high.max(room.bounds.max.0.y);
            has_rooms = true;
        }
    }
    let cell_min = DVec3::new(footprint.min.0.x, low, footprint.min.0.z);
    let cell_max = DVec3::new(footprint.max.0.x, high, footprint.max.0.z);
    let origin = WorldPos(DVec3::new(
        (cell_min.x + cell_max.x) * 0.5,
        (cell_min.y + cell_max.y) * 0.5,
        (cell_min.z + cell_max.z) * 0.5,
    ));
    let reach_world = grown(cell_min, cell_max, settings.margin_m);
    let Gathered {
        scene,
        receivers,
        receiver_instances,
        caster_instances,
        point_sources,
        captures,
        own_triangles,
    } = gather(
        manifest,
        content,
        settings,
        origin,
        reach_world,
        Own::Cell(cell),
    )?;
    scene.check().map_err(|e| in_cell(e.to_string()))?;
    let probes = probe_grid(cell_min, cell_max, own_triangles > 0 || has_rooms, settings)
        .map_err(|e| in_cell(e.to_string()))?;
    Ok(CellScene {
        cell,
        scene,
        probes,
        receivers,
        receiver_instances,
        caster_instances,
        point_sources,
        captures,
        own_triangles,
    })
}

/// The box from `min` to `max` and `by` metres round it.
fn grown(min: DVec3, max: DVec3, by: f32) -> DAabb {
    let by = f64::from(by);
    DAabb {
        min: WorldPos(DVec3::new(min.x - by, min.y - by, min.z - by)),
        max: WorldPos(DVec3::new(max.x + by, max.y + by, max.z + by)),
    }
}

/// Whether `room` is over or under some of `footprint`, seen from above.
pub(crate) fn over_footprint(room: &InteriorRecord, footprint: DAabb) -> bool {
    let (a, b) = (room.bounds, footprint);
    a.min.0.x < b.max.0.x && a.max.0.x > b.min.0.x && a.min.0.z < b.max.0.z && a.max.0.z > b.min.0.z
}

/// The bake scene of interior `interior` of `manifest` (WPART-46): everything within the margin of
/// its bounds, in cells and interiors, lit by `settings`' first key, with its lightmap receivers.
pub fn interior_scene<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    content: &dyn BakeContent,
    interior: InteriorId,
    settings: &CellBakeSettings,
) -> Result<InteriorScene, BakeError> {
    settings.check()?;
    let bad = |why: String| BakeError::BadScene(format!("interior {}: {why}", interior.0));
    let record = manifest
        .find_interior(interior)
        .ok_or_else(|| bad("not in the world's manifest".into()))?;
    let (min, max) = (record.bounds.min.0, record.bounds.max.0);
    let origin = WorldPos(DVec3::new(
        (min.x + max.x) * 0.5,
        (min.y + max.y) * 0.5,
        (min.z + max.z) * 0.5,
    ));
    let reach_world = grown(min, max, settings.margin_m);
    let own = Own::Interior(interior);
    let gathered = gather(manifest, content, settings, origin, reach_world, own)?;
    gathered.scene.check().map_err(|e| bad(e.to_string()))?;
    let probes = room_probe_grid(min, max, settings).map_err(|e| bad(e.to_string()))?;
    Ok(InteriorScene {
        interior,
        host: record.host,
        scene: gathered.scene,
        probes,
        receivers: gathered.receivers,
        receiver_instances: gathered.receiver_instances,
        caster_instances: gathered.caster_instances,
        point_sources: gathered.point_sources,
    })
}

/// Whose instances a gathered scene bakes over.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Own {
    Nothing,
    Cell(CellId),
    Interior(InteriorId),
}

/// What [`gather`] collects: a scene and, for its owner, what is baked over it.
struct Gathered {
    scene: BakeScene,
    receivers: LightmapReceivers,
    receiver_instances: Vec<u32>,
    caster_instances: Vec<u32>,
    point_sources: Vec<(CellId, u32)>,
    captures: Vec<CaptureDesc>,
    own_triangles: usize,
}

/// Collects a scene: [`gather`]'s state.
struct Gatherer<'a> {
    content: &'a dyn BakeContent,
    loader: Loader<'a>,
    reach: Reach,
    out: Gathered,
    receiver_meshes: BTreeMap<AssetId, u32>,
}

impl Gatherer<'_> {
    /// Adds a `static_meshes` payload's instances: `own` is whether they are the scene's owner's.
    fn static_meshes(&mut self, asset: AssetId, of: &str, own: bool) -> Result<(), BakeError> {
        let bytes = self
            .content
            .payload(asset)
            .map_err(|e| BakeError::BadScene(format!("{of}: static mesh payload: {e}")))?;
        let statics =
            StaticMeshes::decode(&bytes).map_err(|e| BakeError::BadScene(format!("{of}: {e}")))?;
        let out = &mut self.out;
        for (index, placed) in statics.meshes.iter().enumerate() {
            let mut instance = instance_transform(
                out.scene.origin,
                placed.position,
                placed.rotation,
                placed.scale,
            );
            let material = self.loader.material(&mut out.scene, placed.material)?;
            let (mesh, lit) = self.loader.mesh(placed.mesh)?;
            let receiver = own && *lit;
            for t in 0..mesh.triangle_count() {
                let tri = instance.corners(mesh, t);
                if receiver || self.reach.touches(&tri) {
                    out.scene.triangle(tri, material);
                    out.own_triangles += usize::from(own);
                }
            }
            if receiver {
                let next = out.receivers.meshes.len() as u32;
                let slot = *self.receiver_meshes.entry(placed.mesh).or_insert(next);
                if slot == next {
                    out.receivers.meshes.push(mesh.clone());
                }
                instance.mesh = slot;
                out.receivers.instances.push(instance);
                out.receiver_instances.push(index as u32);
            } else if own {
                out.caster_instances.push(index as u32);
            }
        }
        Ok(())
    }
}

/// The scene round `origin`: the triangles of every static instance of base content, from any
/// cell at any level and any interior, that touch `reach_world`, and every static light in it, lit
/// by the first key; with an owner, its lightmapped instances whole (its receivers), its other
/// instances as casters, and a cell's authored captures. Cells in manifest order, then interiors by
/// id, instances and lights in payload order, then the point lights that matter most to the owner
/// first.
fn gather<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    content: &dyn BakeContent,
    settings: &CellBakeSettings,
    origin: WorldPos,
    reach_world: DAabb,
    own: Own,
) -> Result<Gathered, BakeError> {
    let grid = manifest.grid();
    let reach = Reach {
        min: relative(reach_world.min, origin),
        max: relative(reach_world.max, origin),
    };
    let mut scene = BakeScene::new(origin);
    apply_key(&mut scene, &settings.keys[0]);
    let mut gatherer = Gatherer {
        content,
        loader: Loader {
            content,
            meshes: BTreeMap::new(),
            materials: BTreeMap::new(),
        },
        reach,
        out: Gathered {
            scene,
            receivers: LightmapReceivers::default(),
            receiver_instances: Vec::new(),
            caster_instances: Vec::new(),
            point_sources: Vec::new(),
            captures: Vec::new(),
            own_triangles: 0,
        },
        receiver_meshes: BTreeMap::new(),
    };
    let mut points = Vec::new();
    let mut black = None;
    let rooms: Vec<InteriorRecord> = manifest
        .interiors()
        .filter(|room| room.bounds.intersects(reach_world))
        .collect();

    for other in manifest.cells() {
        // A room's lamps are in its host's payload, and a deep room is under its host's content. A
        // lamp may be far over its cell's content, so the ground alone says whether lamps are near.
        let content_at = other.content_bounds(grid);
        let near = content_at.intersects(reach_world);
        let column = DAabb {
            min: WorldPos(DVec3::new(
                content_at.min.0.x,
                reach_world.min.0.y,
                content_at.min.0.z,
            )),
            max: WorldPos(DVec3::new(
                content_at.max.0.x,
                reach_world.max.0.y,
                content_at.max.0.z,
            )),
        };
        if !column.intersects(reach_world) && !rooms.iter().any(|room| room.host == other.id) {
            continue;
        }
        let own = Own::Cell(other.id) == own;
        for payload in manifest.payloads(&other) {
            if payload.layer.is_some() {
                continue;
            }
            if payload.kind == STATIC_MESHES_KIND && near {
                gatherer.static_meshes(payload.asset, &format!("cell {}", other.id), own)?;
            } else if payload.kind == STATIC_LIGHTING_KIND {
                let bytes = content.payload(payload.asset).map_err(|e| {
                    BakeError::BadScene(format!("cell {}: static lighting payload: {e}", other.id))
                })?;
                let scene = &mut gatherer.out.scene;
                let lighting = StaticLighting::decode(&bytes)
                    .map_err(|e| BakeError::BadScene(format!("cell {}: {e}", other.id)))?;
                if own {
                    let captures = lighting.captures.iter().map(capture_desc);
                    gatherer.out.captures.extend(captures);
                }
                for (light_index, light) in lighting.lights.iter().enumerate() {
                    let at = relative(light.position, origin);
                    if !reach.holds(at) {
                        continue;
                    }
                    let color = light.color;
                    let r = rotation(light.rotation);
                    let corners: Vec<V3> = match light.shape {
                        StaticLightShape::Point => {
                            let cd = units::point_intensity_cd(light.intensity);
                            points.push((
                                BakePoint {
                                    position: at,
                                    intensity: color.map(|c| c * cd),
                                },
                                (other.id, light_index as u32),
                                room_of(
                                    light.position,
                                    rooms.iter().map(|room| (room.id, room.bounds)),
                                ),
                            ));
                            continue;
                        }
                        StaticLightShape::Rect { width, height } => {
                            let (w, h) = (width * 0.5, height * 0.5);
                            vec![[-w, -h, 0.0], [w, -h, 0.0], [w, h, 0.0], [-w, h, 0.0]]
                        }
                        StaticLightShape::Disc { radius } => {
                            // The sixteen-gon of the disc's area.
                            let k = (std::f32::consts::PI / (8.0 * QUADRANT[3])).sqrt();
                            (0..16)
                                .map(|i| {
                                    let (c, s) = disc_corner(i);
                                    [c * radius * k, s * radius * k, 0.0]
                                })
                                .collect()
                        }
                    };
                    let glow =
                        scene.material(BakeMaterial::emissive(color.map(|c| c * light.intensity)));
                    // A one-sided light's back is dark, as the run time's is: a black twin a
                    // millimetre behind it (toward local +Z) stops what would leave its back.
                    let mut faces = vec![(glow, 0.0f32)];
                    if !light.two_sided {
                        let m = *black
                            .get_or_insert_with(|| scene.material(BakeMaterial::diffuse([0.0; 3])));
                        faces.push((m, 1e-3));
                    }
                    for (material, behind) in faces {
                        let p: Vec<V3> = corners
                            .iter()
                            .map(|c| place(&r, at, [c[0], c[1], c[2] + behind]))
                            .collect();
                        for i in 1..p.len() - 1 {
                            scene.triangle([p[0], p[i], p[i + 1]], material);
                        }
                    }
                }
            }
        }
    }
    for room in &rooms {
        for payload in manifest.interior_payloads(room) {
            if payload.kind == STATIC_MESHES_KIND {
                let of = format!("interior {}", room.id.0);
                gatherer.static_meshes(payload.asset, &of, Own::Interior(room.id) == own)?;
            } else if payload.kind == STATIC_LIGHTING_KIND {
                return Err(BakeError::BadScene(format!(
                    "interior {}: its static lights belong in its host cell {}'s \
                     `static_lighting` payload",
                    room.id.0, room.host
                )));
            }
        }
    }
    // Few point lights get a shadow channel, the first ones: the owner's own lamps, then those that
    // can give its box the most light (LGT-73). What owns nothing has the brightest first.
    let margin = settings.margin_m;
    let give = |p: &BakePoint| {
        let light = crate::trace::luminance(p.intensity);
        if own == Own::Nothing {
            return light;
        }
        let away: f32 = (0..3)
            .map(|i| {
                let (lo, hi) = (reach.min[i] + margin, reach.max[i] - margin);
                (lo - p.position[i])
                    .max(p.position[i] - hi)
                    .max(0.0)
                    .powi(2)
            })
            .sum();
        light / away.max(1.0)
    };
    let elsewhere = |home: Option<InteriorId>| match own {
        Own::Nothing => false,
        Own::Cell(_) => home.is_some(),
        Own::Interior(room) => home != Some(room),
    };
    points.sort_by(|(a, sa, ha), (b, sb, hb)| {
        elsewhere(*ha)
            .cmp(&elsewhere(*hb))
            .then_with(|| give(b).total_cmp(&give(a)))
            .then_with(|| {
                let bits = |p: &BakePoint| p.position.map(f32::to_bits);
                bits(a).cmp(&bits(b))
            })
            .then_with(|| sa.cmp(sb))
    });
    let mut out = gatherer.out;
    out.point_sources = points.iter().map(|(_, s, _)| *s).collect();
    out.scene.points = points.into_iter().map(|(p, _, _)| p).collect();
    Ok(out)
}

/// The bake scene of capture `desc` (LGT-27): the content and static lights within
/// `settings.margin_m` (`r.gi.bake_margin_m`) of its box and its position, from every cell
/// whose content comes that near, whichever cell holds the capture; its origin is the capture's
/// position, and it is lit by the first key. A capture's bake step is keyed by these bytes, so
/// an edit traces again only the captures whose region it reaches.
pub fn capture_scene<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    content: &dyn BakeContent,
    desc: &CaptureDesc,
    settings: &CellBakeSettings,
) -> Result<BakeScene, BakeError> {
    settings.check()?;
    desc.check()
        .map_err(|e| BakeError::BadScene(format!("a capture: {e}")))?;
    let b = &desc.bounds;
    let axes = b.axes();
    let h = [b.half_extents.x, b.half_extents.y, b.half_extents.z];
    // The box's half size along the world axes.
    let ext = |k: usize| -> f64 {
        (0..3)
            .map(|i| {
                let a = [axes[i].x, axes[i].y, axes[i].z];
                f64::from(a[k].abs()) * f64::from(h[i])
            })
            .sum()
    };
    let (c, p) = (b.centre.0, desc.position.0);
    let margin = f64::from(settings.margin_m);
    let (ex, ey, ez) = (ext(0), ext(1), ext(2));
    let reach_world = DAabb {
        min: WorldPos(DVec3::new(
            (c.x - ex).min(p.x) - margin,
            (c.y - ey).min(p.y) - margin,
            (c.z - ez).min(p.z) - margin,
        )),
        max: WorldPos(DVec3::new(
            (c.x + ex).max(p.x) + margin,
            (c.y + ey).max(p.y) + margin,
            (c.z + ez).max(p.z) + margin,
        )),
    };
    let scene = gather(
        manifest,
        content,
        settings,
        desc.position,
        reach_world,
        Own::Nothing,
    )?
    .scene;
    scene.check()?;
    Ok(scene)
}

/// Probes over the cell's footprint and its content's height range with a spacing above it, at
/// the finest spacing the budget allows; the widest for a cell without geometry of its own.
fn probe_grid(
    min: DVec3,
    max: DVec3,
    has_geometry: bool,
    settings: &CellBakeSettings,
) -> Result<ProbeBakeSettings, BakeError> {
    let dims = |s: f32| -> [u32; 3] {
        let s = f64::from(s);
        let n = |extent: f64| ((extent / s).ceil() as u32).max(1);
        [n(max.x - min.x), n(max.y - min.y + s), n(max.z - min.z)]
    };
    let count = |d: [u32; 3]| d.iter().map(|v| u64::from(*v)).product::<u64>();
    let mut spacing = if has_geometry {
        settings.min_spacing_m
    } else {
        settings.max_spacing_m
    };
    while count(dims(spacing)) > u64::from(settings.max_probes)
        && spacing * 2.0 <= settings.max_spacing_m
    {
        spacing *= 2.0;
    }
    let d = dims(spacing);
    if count(d) > u64::from(settings.max_probes) {
        return Err(BakeError::BadSettings(format!(
            "{} probes at the widest spacing, more than the budget of {}",
            count(d),
            settings.max_probes
        )));
    }
    let half = f64::from(spacing) * 0.5;
    let origin = WorldPos(DVec3::new(min.x + half, min.y + half, min.z + half));
    let mut probes = ProbeBakeSettings::new(origin, spacing, d).with_rays(settings.rays_per_probe);
    probes.seed = settings.seed;
    probes.check()?;
    Ok(probes)
}

/// Most probes a room has.
const MAX_ROOM_PROBES: u64 = 4096;

/// Probes in a room of these bounds (LGT-67), from half the finest spacing of a cell's up, until
/// the room has few enough. They stand in its middle: all inside, none farther than half a spacing
/// from a wall beside it, and no layer above.
fn room_probe_grid(
    min: DVec3,
    max: DVec3,
    settings: &CellBakeSettings,
) -> Result<ProbeBakeSettings, BakeError> {
    let extent = [max.x - min.x, max.y - min.y, max.z - min.z];
    let mut spacing = settings.min_spacing_m * 0.5;
    let dims = |s: f32| extent.map(|l| ((l / f64::from(s)).ceil() as u32).max(1));
    while dims(spacing)
        .iter()
        .map(|n| u64::from(*n))
        .fold(1, u64::saturating_mul)
        > MAX_ROOM_PROBES
    {
        spacing *= 2.0;
    }
    let dims = dims(spacing);
    let first = |axis: usize| 0.5 * (extent[axis] - f64::from(dims[axis] - 1) * f64::from(spacing));
    let origin = WorldPos(DVec3::new(
        min.x + first(0),
        min.y + first(1),
        min.z + first(2),
    ));
    let mut probes =
        ProbeBakeSettings::new(origin, spacing, dims).with_rays(settings.rays_per_probe);
    probes.seed = settings.seed;
    probes.check()?;
    Ok(probes)
}

/// Gives each buried probe of a room the light of the nearest one that is not, the lower index
/// among equals: a read with no valid probe near it takes the sky. False if all are buried.
fn fill_buried(volume: &mut ProbeVolume) -> bool {
    let [nx, ny, _] = volume.dims;
    let place = |i: usize| {
        let i = i as u32;
        [i % nx, i / nx % ny, i / (nx * ny)].map(i64::from)
    };
    let valid: Vec<usize> = (0..volume.len()).filter(|i| volume.valid[*i]).collect();
    if valid.is_empty() {
        return false;
    }
    for i in 0..volume.len() {
        if volume.valid[i] {
            continue;
        }
        let at = place(i);
        let far = |j: &usize| -> i64 {
            let to = place(*j);
            (0..3).map(|a| (to[a] - at[a]) * (to[a] - at[a])).sum()
        };
        let from = *valid.iter().min_by_key(|j| (far(j), **j)).expect("some");
        volume.probes[i] = volume.probes[from];
        if !volume.shadow.is_empty() {
            volume.shadow[i] = volume.shadow[from];
        }
        volume.valid[i] = true;
    }
    true
}

/// What one cell's bake made.
#[derive(Clone, Debug)]
pub struct CellBake {
    pub cell: CellId,
    /// One volume per time key.
    pub probes: Vec<ProbeBakeCook>,
    /// One atlas per time key; none when the cell has no lightmapped instance.
    pub lightmaps: Vec<LightmapCook>,
    /// Each lightmap rect's instance, by its index in the cell's `static_meshes` payload.
    pub receiver_instances: Vec<u32>,
    /// The cell's other static instances (`CellScene::caster_instances`).
    pub caster_instances: Vec<u32>,
    /// The static lights of the shadow channels after the sun: the scene's first point lights
    /// (`CellScene::point_sources`) with their positions, at most four.
    pub channel_lights: Vec<(CellId, u32, WorldPos)>,
    /// One per authored capture, in the payload's order.
    pub captures: Vec<CaptureBakeCook>,
}

impl CellBake {
    /// Steps run or read.
    pub fn steps(&self) -> usize {
        self.probes.len() + self.lightmaps.len() + self.captures.len()
    }

    /// Steps read from the cache.
    pub fn cache_hits(&self) -> usize {
        self.probes.iter().filter(|c| c.cache_hit).count()
            + self.lightmaps.iter().filter(|c| c.cache_hit).count()
            + self.captures.iter().filter(|c| c.cache_hit).count()
    }

    /// Steps whose double-cook sample baked them again and found other bytes.
    pub fn mismatches(&self) -> usize {
        let bad = |v: Option<bool>| usize::from(v == Some(false));
        self.probes.iter().map(|c| bad(c.verified)).sum::<usize>()
            + self
                .lightmaps
                .iter()
                .map(|c| bad(c.verified))
                .sum::<usize>()
            + self.captures.iter().map(|c| bad(c.verified)).sum::<usize>()
    }
}

/// What one interior's bake made (WPART-46).
#[derive(Clone, Debug)]
pub struct InteriorBake {
    pub interior: InteriorId,
    pub host: CellId,
    /// One volume of the room's own per time key (LGT-67), its buried probes filled from their
    /// neighbours; none when all of them are buried. `bytes` holds the filled volume, not what the
    /// cache has.
    pub probes: Vec<ProbeBakeCook>,
    /// One atlas per time key; none when the interior has no lightmapped instance.
    pub lightmaps: Vec<LightmapCook>,
    /// Each lightmap rect's instance, by its index in the interior's `static_meshes` payload.
    pub receiver_instances: Vec<u32>,
    /// The interior's other static instances.
    pub caster_instances: Vec<u32>,
    /// As [`CellBake::channel_lights`].
    pub channel_lights: Vec<(CellId, u32, WorldPos)>,
}

impl InteriorBake {
    /// Steps run or read.
    pub fn steps(&self) -> usize {
        self.probes.len() + self.lightmaps.len()
    }

    /// Steps read from the cache.
    pub fn cache_hits(&self) -> usize {
        self.probes.iter().filter(|c| c.cache_hit).count()
            + self.lightmaps.iter().filter(|c| c.cache_hit).count()
    }

    /// Steps whose double-cook sample baked them again and found other bytes.
    pub fn mismatches(&self) -> usize {
        let bad = |verified: &Option<bool>| *verified == Some(false);
        let probes = self.probes.iter().map(|c| c.verified);
        let lightmaps = self.lightmaps.iter().map(|c| c.verified);
        probes.chain(lightmaps).filter(bad).count()
    }
}

/// The static lights of a scene's shadow channels after the sun: its first point lights, at most
/// four, with where each came from and stands.
fn channel_lights(scene: &BakeScene, sources: &[(CellId, u32)]) -> Vec<(CellId, u32, WorldPos)> {
    sources
        .iter()
        .zip(&scene.points)
        .take(euc_lighting::probes::PROBE_SHADOW_LIGHTS)
        .map(|((c, i), p)| {
            let [x, y, z] = p.position;
            (*c, *i, scene.origin.offset(Vec3::new(x, y, z)))
        })
        .collect()
}

/// Bakes cells and interiors of a cooked world through the derived-data cache.
#[derive(Clone, Copy)]
pub struct CellBaker<'a> {
    /// The cook's step runner (`Cooker::step_runner`).
    pub runner: &'a StepRunner,
    pub content: &'a dyn BakeContent,
}

impl CellBaker<'_> {
    /// Bakes leaf cell `cell`.
    pub fn bake_cell<B: AsRef<[u8]>>(
        &self,
        manifest: &WorldManifest<B>,
        cell: CellId,
        settings: &CellBakeSettings,
    ) -> Result<CellBake, BakeError> {
        if cell.level() != 0 {
            return Err(BakeError::BadSettings(format!(
                "cell {cell} is not a leaf cell; probes and lightmaps are baked per leaf"
            )));
        }
        let built = cell_scene(manifest, self.content, cell, settings)?;
        let mut out = CellBake {
            cell,
            probes: Vec::new(),
            lightmaps: Vec::new(),
            receiver_instances: built.receiver_instances.clone(),
            caster_instances: built.caster_instances.clone(),
            channel_lights: channel_lights(&built.scene, &built.point_sources),
            captures: Vec::with_capacity(built.captures.len()),
        };
        out.probes = self.probes(&built.scene, &built.probes, settings)?;
        out.lightmaps = self.lightmaps(&built.scene, &built.receivers, settings)?;
        if settings.capture_samples > 0 && !built.captures.is_empty() {
            let suns: Vec<V3> = settings
                .keys
                .iter()
                .filter_map(|k| k.sun.map(|s| s.direction))
                .take(euc_lighting::captures::MAX_SUN_KEYS)
                .collect();
            let captures = CaptureBaker {
                runner: self.runner,
            };
            for desc in &built.captures {
                let mut capture =
                    CaptureBakeSettings::new(*desc).with_samples(settings.capture_samples);
                capture.seed = settings.seed;
                if !suns.is_empty() {
                    capture = capture.with_relight(SunKeys::new(&suns)?);
                }
                // Each capture over its own scene (LGT-27): what its box reaches.
                let scene = capture_scene(manifest, self.content, desc, settings)?;
                out.captures.push(captures.bake(&scene, &capture)?);
            }
        }
        Ok(out)
    }

    /// A volume a key of `grid` over `scene`.
    fn probes(
        &self,
        scene: &BakeScene,
        grid: &ProbeBakeSettings,
        settings: &CellBakeSettings,
    ) -> Result<Vec<ProbeBakeCook>, BakeError> {
        let baker = ProbeBaker {
            runner: self.runner,
        };
        let mut scene = scene.clone();
        settings
            .keys
            .iter()
            .map(|key| {
                apply_key(&mut scene, key);
                baker.bake(&scene, grid)
            })
            .collect()
    }

    /// An atlas a key for `receivers` over `scene`; none without receivers or with lightmaps off.
    fn lightmaps(
        &self,
        scene: &BakeScene,
        receivers: &LightmapReceivers,
        settings: &CellBakeSettings,
    ) -> Result<Vec<LightmapCook>, BakeError> {
        let Some(lightmap) = &settings.lightmap else {
            return Ok(Vec::new());
        };
        if receivers.instances.is_empty() {
            return Ok(Vec::new());
        }
        let baker = LightmapBaker {
            runner: self.runner,
        };
        let mut scene = scene.clone();
        settings
            .keys
            .iter()
            .map(|key| {
                apply_key(&mut scene, key);
                baker.bake(&scene, receivers, lightmap)
            })
            .collect()
    }

    /// Bakes one interior's lightmaps (WPART-46) and probes (LGT-67). Its captures are its cells'.
    pub fn bake_interior<B: AsRef<[u8]>>(
        &self,
        manifest: &WorldManifest<B>,
        interior: InteriorId,
        settings: &CellBakeSettings,
    ) -> Result<InteriorBake, BakeError> {
        let built = interior_scene(manifest, self.content, interior, settings)?;
        let mut probes = self.probes(&built.scene, &built.probes, settings)?;
        // After the cached step, so that its bytes are a cell's. Which are buried is the scene's,
        // so every key fills the same ones from the same.
        for cook in &mut probes {
            if cook.volume.valid.iter().all(|v| *v) {
                continue;
            }
            if !fill_buried(&mut cook.volume) {
                probes.clear();
                break;
            }
            cook.bytes = cook.volume.to_bytes();
        }
        Ok(InteriorBake {
            interior,
            host: built.host,
            probes,
            lightmaps: self.lightmaps(&built.scene, &built.receivers, settings)?,
            channel_lights: channel_lights(&built.scene, &built.point_sources),
            receiver_instances: built.receiver_instances,
            caster_instances: built.caster_instances,
        })
    }

    /// Bakes every interior of the manifest, by id.
    pub fn bake_interiors<B: AsRef<[u8]>>(
        &self,
        manifest: &WorldManifest<B>,
        settings: &CellBakeSettings,
    ) -> Result<Vec<InteriorBake>, BakeError> {
        manifest
            .interiors()
            .map(|room| self.bake_interior(manifest, room.id, settings))
            .collect()
    }

    /// Bakes every leaf cell of the manifest, in the manifest's order.
    pub fn bake_world<B: AsRef<[u8]>>(
        &self,
        manifest: &WorldManifest<B>,
        settings: &CellBakeSettings,
    ) -> Result<Vec<CellBake>, BakeError> {
        let leaves: Vec<CellId> = manifest
            .level_range(0)
            .filter_map(|i| manifest.cell(i))
            .map(|record| record.id)
            .collect();
        leaves
            .into_iter()
            .map(|cell| self.bake_cell(manifest, cell, settings))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LGT-67: from a cupboard to a hall, probes 1 m apart or as many times doubled as it takes, all
    /// in the room, evenly, and a wall never farther than half a spacing.
    #[test]
    fn a_rooms_probes_are_all_in_it() {
        let settings = CellBakeSettings::new(Vec::new());
        let sizes = [0.5, 0.9, 1.0, 2.7, 6.0, 15.9, 17.0, 40.0];
        let min = [-1000.3, 7.2, 55.5];
        for x in sizes {
            for y in sizes {
                for z in sizes {
                    let size = [x, y, z];
                    let corner = |k: f64| {
                        let at = |a: usize| min[a] + k * size[a];
                        DVec3::new(at(0), at(1), at(2))
                    };
                    let got = room_probe_grid(corner(0.0), corner(1.0), &settings).unwrap();
                    let s = f64::from(got.spacing_m);
                    let doublings = s.log2();
                    assert!(
                        doublings >= 0.0 && doublings.fract() == 0.0,
                        "{size:?}: {s}"
                    );
                    assert!(got.count() <= MAX_ROOM_PROBES, "{size:?}");
                    if s > 1.0 {
                        let finer: f64 = size.iter().map(|l| (l * 2.0 / s).ceil()).product();
                        assert!(finer > MAX_ROOM_PROBES as f64, "{size:?} fits a finer grid");
                    }
                    let o = got.origin.0;
                    for (a, first) in [o.x, o.y, o.z].into_iter().enumerate() {
                        let low = first - min[a];
                        let last = first + s * f64::from(got.dims[a] - 1);
                        let high = min[a] + size[a] - last;
                        assert!(low > 0.0 && low <= s / 2.0 + 1e-9, "{size:?}: {low}");
                        assert!((low - high).abs() < 1e-9, "{size:?}: {low} and {high}");
                    }
                }
            }
        }
    }

    #[test]
    fn buried_probes_take_the_nearest_ones_light() {
        let mut v = ProbeVolume::new(WorldPos(DVec3::new(0.0, 0.0, 0.0)), 1.0, [3, 2, 2]);
        for (i, p) in v.probes.iter_mut().enumerate() {
            p.coeffs[0] = [i as f32; 3];
        }
        v.shadow = (0..12).map(|i| [i as f32, 0.0, 0.0, 0.0]).collect();
        v.valid = vec![false; 12];
        let untouched = v.clone();
        assert!(!fill_buried(&mut v));
        assert_eq!(v, untouched);
        // Probes (1, 0, 0) and (2, 1, 1).
        v.valid[1] = true;
        v.valid[11] = true;
        assert!(fill_buried(&mut v));
        assert!(v.valid.iter().all(|v| *v));
        let from = v.probes.iter().map(|p| p.coeffs[0][0] as u32);
        // (2, 0, 1), index 8, is 2 from the one and 1 from the other; (1, 0, 1) is 1 from the
        // first; (1, 1, 0) too; (2, 1, 0) is 2 from one and 1 from the other.
        let want = [1, 1, 1, 1, 1, 11, 1, 1, 11, 1, 11, 11];
        assert_eq!(from.collect::<Vec<_>>(), want);
        assert!(v.shadow.iter().zip(want).all(|(s, w)| s[0] == w as f32));
    }

    #[test]
    fn the_disc_corners_are_unit_and_even() {
        for k in 0..16 {
            let (c, s) = disc_corner(k);
            assert!((c * c + s * s - 1.0).abs() < 1e-6, "{k}");
            let (c2, s2) = disc_corner((k + 1) % 16);
            // Neighbours are 22.5° apart.
            assert!((c * c2 + s * s2 - QUADRANT[1]).abs() < 1e-6, "{k}");
        }
    }

    #[test]
    fn rotation_matches_the_quaternion() {
        let q = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
        let r = rotation(q);
        let v = q.rotate(Vec3::new(1.0, 2.0, 3.0));
        let p = place(&r, [0.0; 3], [1.0, 2.0, 3.0]);
        assert!(
            (p[0] - v.x).abs() < 1e-5 && (p[1] - v.y).abs() < 1e-5 && (p[2] - v.z).abs() < 1e-5
        );
    }
}
