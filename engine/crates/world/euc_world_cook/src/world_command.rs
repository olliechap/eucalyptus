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
//!          position: (20.0, 0.0, 10.0), flags: 0),    // casts no shadow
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
//! material and its `flags`, the renderer's instance flags: 1, it casts a shadow, when left out,
//! and 0 turns that off (WPART-51). A value of your own replaces the 1: `flags: 5` is 4 and the
//! shadow. The light bake counts an object either way. Only base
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
//! `eucalyptus-cook terrain shelter` (`euc_terrain_cook`, TERR-43) reads the same file through
//! [`placed_world`] and adds each cell's `shelter` payload to the manifest this command wrote:
//! `shelters: false` leaves an object out of it. This command never carries those over, since a
//! roof may have moved, and says so when there were some: run the other one again.
//!
//! Static lamps and reflection captures (LGT-68) are two more optional lists, for the light bake
//! alone: they light nothing and reflect nothing while the game runs but through what it bakes.
//! That is a point light's bounced light only, and `euc_world_render`'s `WorldLamps` sets the rest
//! at run time; a rectangle or a disc is baked whole, its direct light with it.
//!
//! ```ron
//! lights: [
//!     // Lumens; a bulb has 800 to 1,600. `color` is linear, white when left out; only its hue
//!     // counts.
//!     (position: (21.0, 2.4, 5.0), kind: Point(lumens: 800.0), color: (1.0, 0.8, 0.55)),
//!     // Nits. It shines along its own -Z; `rotation` is optional, `two_sided` false when left out.
//!     (position: (21.0, 2.9, 5.0), rotation: (-0.70710677, 0.0, 0.0, 0.70710677),
//!      kind: Rect(width: 1.2, height: 0.3, nits: 3000.0)),
//!     (position: (29.0, 3.0, 9.0), kind: Disc(radius: 0.2, nits: 8000.0), two_sided: true),
//! ],
//! captures: [
//!     // `centre` is the position when left out; `rotation`, `blend_m` (1.0) and `face_size` (128)
//!     // are optional.
//!     (position: (21.0, 1.5, 5.0), half_extents: (3.0, 1.5, 3.0)),
//! ],
//! ```
//!
//! The command finds the cell of each ([`crate::build_static_lighting`]) and writes one
//! `static_lighting` payload a cell that has any. They leave a cell's height range alone.
//!
//! `eucalyptus-cook light bake --list` (`euc_lighting_bake`, LGT-66) bakes the folder this command
//! writes with `--out`. For it the folder also holds each cooked mesh an object uses, as
//! `<asset>.mesh`, the colour of each material an object is drawn with, as
//! `<material>.bake_material` ([`crate::bake_colour`], LGT-68), and each cell's height range in the
//! manifest covers the boxes of its objects outside interiors, data layers' included, and the
//! bounds of the interiors it hosts. The file of a material that has no colour any more is removed.
//! Baked lighting is dropped like shelter masks, and the report says so. The order is this command,
//! `terrain shelter`, `light bake --list`. Every file is written whole or not at all, and the
//! manifest last, so it never lists a file that is not there.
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

use euc_asset_db::{types, write_atomic, AssetDb, AssetId, DbSettings};
use euc_asset_pipeline::collider_cook::ColliderCookSettings;
use euc_asset_pipeline::{CookMode, CookTarget, Cooker};
use euc_ecs::EntityGuid;
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::Values;
use euc_world::{
    payload_kind_hash, CellId, DataLayerId, DataLayerKind, GridDesc, InteriorId, ManifestLayer,
    PortalId, PortalKind, StaticCapture, StaticLight, StaticLightShape, WorldManifest,
    PORTAL_STARTS_OPEN, PORTAL_STARTS_SEALED, STATIC_LIGHTING_NAME,
};
use serde::Deserialize;

use crate::{
    bake_colour, build_interior_static_meshes, build_static_colliders, build_static_lighting,
    build_static_meshes, physics_region_size_m, rebuild_reasons, scale_cooked_shape, BakeColour,
    ColliderShape, HlodCookRecord, HlodCooker, HlodMaterialBytes, HlodRebuild, HlodSettings,
    HlodSource, InteriorDesc, InteriorStaticMesh, ManifestBuilder, PortalDesc,
    StaticColliderObject, StaticLightingBuild, StaticMeshBuild, StaticMeshError, StaticMeshObject,
    HLOD_ATLAS_PADDING_PX,
};

/// The payload kinds `eucalyptus-cook light bake --list` adds to a world. This crate does not
/// depend on lighting; `euc_lighting_bake`'s tests hold these to its names.
const LIGHTING_KINDS: [&str; 4] = [
    "baked_lighting",
    "baked_lighting_key",
    "reflection_captures",
    "reflection_capture",
];

/// The extension of the files that hold a material's colour for a light bake
/// ([`BakeColour::to_ron`]), named by the material's asset id.
pub const BAKE_MATERIAL_EXTENSION: &str = "bake_material";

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
    /// The world's static lights and reflection captures (LGT-68).
    #[serde(default)]
    lights: Vec<LightFile>,
    #[serde(default)]
    captures: Vec<CaptureFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LightFile {
    position: (f64, f64, f64),
    kind: LightKindFile,
    /// Linear; only its hue counts.
    #[serde(default = "unit")]
    color: (f32, f32, f32),
    /// An area light shines along its own -Z.
    #[serde(default, deserialize_with = "present")]
    rotation: Option<(f32, f32, f32, f32)>,
    #[serde(default)]
    two_sided: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
enum LightKindFile {
    Point { lumens: f32 },
    Rect { width: f32, height: f32, nits: f32 },
    Disc { radius: f32, nits: f32 },
}

impl LightFile {
    fn light(&self) -> Result<StaticLight, String> {
        let (shape, intensity) = match self.kind {
            LightKindFile::Point { .. } if self.rotation.is_some() || self.two_sided => {
                return Err("a point light has no `rotation` and no `two_sided`".into());
            }
            LightKindFile::Point { lumens } => (StaticLightShape::Point, lumens),
            LightKindFile::Rect {
                width,
                height,
                nits,
            } => (StaticLightShape::Rect { width, height }, nits),
            LightKindFile::Disc { radius, nits } => (StaticLightShape::Disc { radius }, nits),
        };
        Ok(StaticLight {
            position: world_pos(self.position),
            rotation: quat(self.rotation.unwrap_or_else(identity)),
            color: StaticLight::unit_color(self.color.into()),
            intensity,
            shape,
            two_sided: self.two_sided,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureFile {
    /// Where it is seen from.
    position: (f64, f64, f64),
    /// The middle of its box: `position` when left out.
    #[serde(default, deserialize_with = "present")]
    centre: Option<(f64, f64, f64)>,
    half_extents: (f32, f32, f32),
    /// The box's.
    #[serde(default = "identity")]
    rotation: (f32, f32, f32, f32),
    #[serde(default = "blend_m")]
    blend_m: f32,
    #[serde(default = "face_size")]
    face_size: u32,
}

impl CaptureFile {
    fn capture(&self) -> StaticCapture {
        let (x, y, z) = self.half_extents;
        StaticCapture {
            position: world_pos(self.position),
            centre: world_pos(self.centre.unwrap_or(self.position)),
            half_extents: Vec3::new(x, y, z),
            rotation: quat(self.rotation),
            blend_m: self.blend_m,
            face_size: self.face_size,
        }
    }
}

fn blend_m() -> f32 {
    1.0
}

fn face_size() -> u32 {
    128
}

fn quat((x, y, z, w): (f32, f32, f32, f32)) -> Quat {
    Quat { x, y, z, w }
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
    #[serde(default = "casts_shadow")]
    flags: u32,
    /// Whether its mesh's cooked collider, if it has one, is in the world.
    #[serde(default = "yes")]
    collides: bool,
    /// Whether it keeps the rain off what is under it, in `eucalyptus-cook terrain shelter`
    /// (TERR-43).
    #[serde(default = "yes")]
    shelters: bool,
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

impl ObjectFile {
    fn rotation(&self) -> Quat {
        quat(self.rotation)
    }

    fn scale(&self) -> Vec3 {
        let (x, y, z) = self.scale;
        Vec3::new(x, y, z)
    }

    /// Its static mesh in `cell`, drawn with `material`, its first one.
    fn static_mesh(
        &self,
        cell: CellId,
        mesh: AssetId,
        material: Option<AssetId>,
    ) -> StaticMeshObject {
        StaticMeshObject {
            guid: self.guid,
            cell,
            layer: self.layer.map(DataLayerId),
            mesh,
            material: material.unwrap_or(AssetId::NONE),
            position: world_pos(self.position),
            rotation: self.rotation(),
            scale: self.scale(),
            flags: self.flags,
        }
    }

    /// A corner of its mesh in the world, as the HLOD places it: the offset is added in `f64`, so a
    /// far cell keeps its precision.
    fn place(&self, corner: [f32; 3]) -> WorldPos {
        let scale = self.scale();
        let turned = self.rotation().rotate(Vec3::new(
            corner[0] * scale.x,
            corner[1] * scale.y,
            corner[2] * scale.z,
        ));
        let (x, y, z) = self.position;
        world_pos((
            x + f64::from(turned.x),
            y + f64::from(turned.y),
            z + f64::from(turned.z),
        ))
    }
}

/// The renderer's `FLAG_CAST_SHADOW`: what the bake counts is to stop light while the game runs too.
fn casts_shadow() -> u32 {
    1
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
    /// The static lights and reflection captures in the `static_lighting` payloads (LGT-68).
    pub static_lights: usize,
    pub static_captures: usize,
    /// The materials that give a light bake no colour, each as `material <path>: <why>` (LGT-68).
    pub colourless: Vec<String>,
    /// The world's interiors and portals, and the static meshes inside interiors, which
    /// `static_payloads` and `static_meshes` do not count (WPART-41).
    pub interiors: usize,
    pub portals: usize,
    pub interior_static_meshes: usize,
    /// The `static_colliders` payloads written, one per cell and layer with colliders, and the
    /// colliders in them, interiors' included (PHYS-06c).
    pub collider_payloads: usize,
    pub static_colliders: usize,
    /// The proxies whose atlas has thinner padding, or a larger side, than was asked for: their
    /// charts fit no other way (WPART-45).
    pub thin_atlases: usize,
    pub grown_atlases: usize,
    /// The `shelter` payloads the manifest that was there listed and the new one does not.
    pub shelter_dropped: usize,
    /// The baked lighting payloads the manifest that was there listed and the new one does not
    /// (LGT-66).
    pub lighting_dropped: usize,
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
        if self.static_lights + self.static_captures > 0 {
            out.push(format!(
                "{} static lights, {} captures",
                self.static_lights, self.static_captures
            ));
        }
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
        if self.thin_atlases + self.grown_atlases > 0 {
            out.push(format!(
                "crowded atlases: {} with thinner padding, {} with a larger side; a lower \
                 world.hlod_max_triangles gives fewer charts",
                self.thin_atlases, self.grown_atlases
            ));
        }
        for material in &self.colourless {
            out.push(format!(
                "{material}; list it in the bake file's `materials`"
            ));
        }
        if self.shelter_dropped > 0 {
            out.push(format!(
                "the new manifest leaves out {} shelter masks: run `eucalyptus-cook terrain \
                 shelter` again",
                self.shelter_dropped
            ));
        }
        if self.lighting_dropped > 0 {
            out.push(format!(
                "the new manifest leaves out {} baked lighting payloads: run `eucalyptus-cook \
                 light bake --list` again",
                self.lighting_dropped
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

/// A world file with what the project's own cook makes of its content: what the world commands
/// start from.
struct WorldRead {
    file: WorldFile,
    world: AssetId,
    grid: GridDesc,
    layers: Vec<ManifestLayer>,
    interiors: Vec<InteriorDesc>,
    /// Each object's cell, and its interior.
    places: Vec<(CellId, Option<InteriorId>)>,
    lighting: StaticLightingBuild,
    db: AssetDb,
    report: euc_asset_pipeline::CookReport,
}

impl WorldRead {
    fn cook(
        cooker: &Cooker,
        project: &Path,
        content: &Path,
        world_file: &Path,
    ) -> Result<WorldRead, String> {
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
        // What the world file alone can say is wrong is said before anything is cooked.
        let mut guids = BTreeSet::new();
        let mut places = Vec::with_capacity(file.objects.len());
        for object in &file.objects {
            if !guids.insert(object.guid) {
                return Err(StaticMeshError::DuplicateGuid(object.guid).to_string());
            }
            if let Some(layer) = object.layer
                && !layers.iter().any(|l| l.id.0 == layer)
            {
                return Err(format!(
                    "object {}: data layer {layer} is not in the world's layers",
                    object.guid
                ));
            }
            places.push(place(object, &grid, &interiors)?);
        }
        let lights = file.lights.iter().enumerate().map(|(i, light)| {
            let light = light.light();
            light.map_err(|why| format!("lights, entry {i}: {why}"))
        });
        let lights: Vec<StaticLight> = lights.collect::<Result<_, _>>()?;
        let captures: Vec<_> = file.captures.iter().map(CaptureFile::capture).collect();
        let lighting = build_static_lighting(&grid, world, &interiors, &lights, &captures)?;

        // The meshes come from the project's own cook, so they are the bytes a build ships.
        let mut db = AssetDb::open(
            content,
            DbSettings::load(project).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let report = cooker
            .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
            .map_err(|e| e.to_string())?;
        Ok(WorldRead {
            file,
            world,
            grid,
            layers,
            interiors,
            places,
            lighting,
            db,
            report,
        })
    }

    /// The cooked mesh `object` names.
    fn mesh(&self, object: &ObjectFile) -> Result<&euc_asset_pipeline::Artifact, String> {
        let guid = object.guid;
        let found: Vec<_> = self
            .report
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
        match found.as_slice() {
            [one] => Ok(*one),
            [] => Err(format!(
                "object {guid}: {} cooked no mesh{}",
                object.mesh,
                object
                    .sub
                    .as_ref()
                    .map_or(String::new(), |sub| format!(" called {sub}"))
            )),
            _ => Err(format!(
                "object {guid}: {} cooked {} meshes; name one with `sub`",
                object.mesh,
                found.len()
            )),
        }
    }

    /// The asset at a content path, or the material inside a scene at `path#material/Name`, that
    /// object `guid` names.
    fn asset(&self, guid: u64, path: &str) -> Result<AssetId, String> {
        let missing = || format!("object {guid}: no asset at {path}");
        if let Some((source, sub)) = path.split_once('#') {
            // A material inside a scene: the cook's artifact at that sub path.
            return self
                .report
                .sources
                .iter()
                .filter(|s| s.path == source)
                .flat_map(|s| &s.artifacts)
                .find(|a| a.sub_path.as_deref() == Some(sub))
                .map(|a| a.id)
                .ok_or_else(missing);
        }
        self.db.by_path(path).ok_or_else(missing)
    }
}

/// A static mesh of a world file outside its interiors, where it stands (TERR-43).
#[derive(Clone, PartialEq, Debug)]
pub struct PlacedMesh {
    pub guid: u64,
    /// The data layer it belongs to.
    pub layer: Option<DataLayerId>,
    /// Its `shelters` field: whether it keeps the rain off what is under it.
    pub shelters: bool,
    pub positions: Vec<WorldPos>,
    /// Three a triangle.
    pub indices: Vec<u32>,
}

/// A world file's meshes in world space, for the cooks of other modules (TERR-43).
#[derive(Clone, PartialEq, Debug)]
pub struct PlacedWorld {
    pub world: AssetId,
    pub grid: GridDesc,
    pub layers: Vec<ManifestLayer>,
    /// By guid, ascending.
    pub meshes: Vec<PlacedMesh>,
    /// The guids of the objects in interiors, which `meshes` leaves out.
    pub inside: BTreeSet<u64>,
    /// The `static_meshes` payloads `world hlod` writes for the same file.
    pub statics: StaticMeshBuild,
}

/// The world `world_file` describes, with the meshes the project's own cook makes: what
/// `eucalyptus-cook world hlod` places, as triangles in world space.
pub fn placed_world(
    cooker: &Cooker,
    project: &Path,
    content: &Path,
    world_file: &Path,
) -> Result<PlacedWorld, String> {
    let read = WorldRead::cook(cooker, project, content, world_file)?;
    let mut decoded: BTreeMap<AssetId, (Vec<[f32; 3]>, Vec<u32>)> = BTreeMap::new();
    let mut meshes = Vec::new();
    let mut inside = BTreeSet::new();
    let mut statics = Vec::new();
    for (object, &(cell, interior)) in read.file.objects.iter().zip(&read.places) {
        let guid = object.guid;
        if interior.is_some() {
            inside.insert(guid);
            continue;
        }
        let artifact = read.mesh(object)?;
        let first = object.materials.first();
        let material = first.map(|path| read.asset(guid, path)).transpose()?;
        statics.push(object.static_mesh(cell, artifact.id, material));
        if let std::collections::btree_map::Entry::Vacant(slot) = decoded.entry(artifact.id) {
            let mesh = euc_asset_pipeline::decode_cooked_mesh(&artifact.bytes)
                .map_err(|e| format!("object {guid}: its mesh {e}"))?;
            mesh.validate()
                .map_err(|e| format!("object {guid}: its mesh {e}"))?;
            let ranges = crate::hlod::submesh_ranges(&mesh);
            let indices = ranges.iter().flat_map(|range| {
                let first = range.first_index as usize;
                &mesh.indices[first..first + range.index_count as usize]
            });
            let indices = indices.copied().collect();
            slot.insert((mesh.positions, indices));
        }
        let (corners, indices) = &decoded[&artifact.id];
        meshes.push(PlacedMesh {
            guid,
            layer: object.layer.map(DataLayerId),
            shelters: object.shelters,
            positions: corners.iter().map(|p| object.place(*p)).collect(),
            indices: indices.clone(),
        });
    }
    meshes.sort_by_key(|mesh| mesh.guid);
    let statics =
        build_static_meshes(&read.grid, read.world, &statics).map_err(|e| e.to_string())?;
    Ok(PlacedWorld {
        world: read.world,
        grid: read.grid,
        layers: read.layers,
        meshes,
        inside,
        statics,
    })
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
    let cooker = Cooker::new(project, content).map_err(|e| e.to_string())?;
    let read = WorldRead::cook(&cooker, project, content, world_file)?;
    let (file, world, grid, report) = (&read.file, read.world, read.grid, &read.report);
    let (interiors, places, layers) = (&read.interiors, &read.places, &read.layers);
    let portals: Vec<PortalDesc> = file.portals.iter().map(PortalFile::desc).collect();
    let region_size_m = region_size_m(project)?;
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
    // Each drawn material's path, and its colour for `light bake` (LGT-68).
    let mut colours: BTreeMap<AssetId, (&str, Result<BakeColour, String>)> = BTreeMap::new();
    // Each collider's object, its bytes with the object's scale in them, and its cell.
    let mut scaled: BTreeMap<ScaledCollider, Vec<u8>> = BTreeMap::new();
    let mut colliding: Vec<(&ObjectFile, CellId, ScaledCollider)> = Vec::new();
    for (object, &(cell, interior)) in file.objects.iter().zip(places) {
        let guid = object.guid;
        let mesh = read.mesh(object)?;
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
        let asset = |path: &str| read.asset(guid, path);
        let material_ids: Vec<AssetId> = object
            .materials
            .iter()
            .map(|path| asset(path))
            .collect::<Result<_, _>>()?;
        if let (Some(id), Some(path)) = (material_ids.first(), object.materials.first()) {
            colours.entry(*id).or_insert_with(|| {
                let colour = cooked_material(&artifacts, *id).and_then(|m| bake_colour(&m));
                (path.as_str(), colour)
            });
        }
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
            rotation: object.rotation(),
            scale: object.scale(),
            materials: material_ids,
            material_hashes,
            impostor: object.impostor.as_deref().map(asset).transpose()?,
        };
        let first = source.materials.first().copied();
        let mesh = object.static_mesh(cell, source.mesh, first);
        if let Some(interior) = interior {
            interior_statics.push(InteriorStaticMesh { interior, mesh });
            continue;
        }
        statics.push(mesh);
        if object.layer.is_none() {
            sources.push(source);
        }
    }
    let statics = build_static_meshes(&grid, world, &statics).map_err(|e| e.to_string())?;
    let colliders: Vec<StaticColliderObject<'_>> = colliding
        .iter()
        .map(|(object, cell, key)| StaticColliderObject {
            guid: object.guid,
            cell: *cell,
            layer: object.layer.map(DataLayerId),
            shape: ColliderShape::Cooked(&scaled[key]),
            position: world_pos(object.position),
            rotation: object.rotation(),
            material: object.physics_material,
            collision_layer: object.collision_layer,
            user_tag: object.user_tag,
        })
        .collect();
    let colliders = build_static_colliders(&grid, region_size_m, world, &colliders)
        .map_err(|e| e.to_string())?;
    let interior_statics = build_interior_static_meshes(&grid, world, interiors, &interior_statics)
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
        for layer in layers {
            builder.add_layer(*layer);
        }
        cook.build.add_to_manifest(&mut builder);
        add_heights(&mut builder, &read, &meshes)?;
        statics.add_to_manifest(&mut builder);
        read.lighting.add_to_manifest(&mut builder);
        colliders.add_to_manifest(&mut builder);
        for interior in interiors {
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
    let (mut shelter_dropped, mut lighting_dropped) = (0, 0);
    if let (Some(out), Some(bytes)) = (out, manifest_bytes) {
        let write = |name: String, bytes: &[u8]| {
            write_atomic(&out.join(name), bytes).map_err(|e| e.to_string())
        };
        // Every mesh an object uses, for `light bake`.
        for (asset, bytes) in &meshes {
            write(format!("{:032x}.mesh", asset.0), bytes)?;
        }
        let cells = statics.payloads.iter().map(|p| (p.asset, &p.bytes));
        let rooms = interior_statics.payloads.iter();
        for (asset, bytes) in cells.chain(rooms.map(|p| (p.asset, &p.bytes))) {
            write(format!("{:032x}.static_meshes", asset.0), bytes)?;
        }
        for payload in &read.lighting.payloads {
            let name = format!("{:032x}.{STATIC_LIGHTING_NAME}", payload.asset.0);
            write(name, &payload.bytes)?;
        }
        for (material, (_, colour)) in &colours {
            let name = format!("{:032x}.{BAKE_MATERIAL_EXTENSION}", material.0);
            match colour {
                Ok(colour) => write(name, colour.to_ron().as_bytes())?,
                // The bake must not take the colour of an earlier cook.
                Err(_) => match std::fs::remove_file(out.join(&name)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(format!("{name}: {e}"));
                    }
                    _ => {}
                },
            }
        }
        for payload in &colliders.payloads {
            let name = format!("{:032x}.static_colliders", payload.asset.0);
            write(name, &payload.bytes)?;
        }
        for proxy in &cook.build.proxies {
            write(format!("{:032x}.mesh", proxy.mesh_id.0), &proxy.mesh)?;
            let desc = format!("{:032x}.hlod_desc", proxy.desc_id.0);
            write(desc, &proxy.desc_bytes)?;
            if !proxy.atlas.is_empty() {
                write(
                    format!("{:032x}.hlod_atlas", proxy.atlas_id.0),
                    &proxy.atlas,
                )?;
            }
        }
        let path = out.join(manifest_name(world));
        // One that does not open lists nothing.
        if let Some(old) = std::fs::read(&path)
            .ok()
            .and_then(|old| WorldManifest::open(old).ok())
        {
            let mut old = ManifestBuilder::from_manifest(&old);
            shelter_dropped = take_kinds(&mut old, &["shelter"]);
            lighting_dropped = take_kinds(&mut old, &LIGHTING_KINDS);
        }
        // Last: a manifest never lists a file that is not there.
        write(manifest_name(world), &bytes)?;
        manifest = Some(path);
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
        static_lights: read.lighting.payloads.iter().map(|p| p.lights).sum(),
        static_captures: read.lighting.payloads.iter().map(|p| p.captures).sum(),
        colourless: colours
            .values()
            .filter_map(|(path, colour)| {
                let why = colour.as_ref().err()?;
                Some(format!("material {path}: {why}"))
            })
            .collect(),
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
        thin_atlases: cook
            .build
            .proxies
            .iter()
            .filter(|p| !p.atlas.is_empty() && p.stats.atlas_padding < HLOD_ATLAS_PADDING_PX)
            .count(),
        grown_atlases: cook
            .build
            .proxies
            .iter()
            .filter(|p| p.desc.atlas_px > settings.atlas_px)
            .count(),
        shelter_dropped,
        lighting_dropped,
        manifest,
    })
}

/// Takes the payloads of `kinds` out of the cells and interiors, and counts them.
fn take_kinds(builder: &mut ManifestBuilder, kinds: &[&str]) -> usize {
    kinds.iter().fold(0, |count, kind| {
        let kind = payload_kind_hash(kind);
        count + builder.take_payloads(kind).len() + builder.take_interior_payloads(kind).len()
    })
}

/// Gives each cell of `builder` the height of what it holds (LGT-66): the box of each object
/// outside interiors, data layers' included, and the bounds of the interiors it hosts.
fn add_heights(
    builder: &mut ManifestBuilder,
    read: &WorldRead,
    meshes: &BTreeMap<AssetId, Vec<u8>>,
) -> Result<(), String> {
    let mut boxes: BTreeMap<AssetId, Option<[[f32; 3]; 2]>> = BTreeMap::new();
    for (object, &(cell, interior)) in read.file.objects.iter().zip(&read.places) {
        if interior.is_some() {
            continue;
        }
        let guid = object.guid;
        let id = read.mesh(object)?.id;
        if let std::collections::btree_map::Entry::Vacant(slot) = boxes.entry(id) {
            let mesh = euc_asset_pipeline::decode_cooked_mesh(&meshes[&id])
                .map_err(|e| format!("object {guid}: its mesh {e}"))?;
            slot.insert(mesh.positions.iter().fold(None, |bounds, p| {
                let [low, high] = bounds.unwrap_or([*p; 2]);
                Some([
                    std::array::from_fn(|i| low[i].min(p[i])),
                    std::array::from_fn(|i| high[i].max(p[i])),
                ])
            }));
        }
        let Some(bounds) = boxes[&id] else {
            continue;
        };
        let corners = (0..8usize).map(|corner| {
            object.place(std::array::from_fn(|axis| bounds[corner >> axis & 1][axis]))
        });
        let (low, high) = corners.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
            (low.min(at.0.y), high.max(at.0.y))
        });
        builder.include_height(cell, round_down(low), round_up(high));
    }
    for interior in &read.interiors {
        let host = read.grid.assign(interior.bounds).cell;
        let (low, high) = (interior.bounds.min.0.y, interior.bounds.max.0.y);
        builder.include_height(host, round_down(low), round_up(high));
    }
    Ok(())
}

/// The greatest `f32` that is not above `y`.
fn round_down(y: f64) -> f32 {
    let near = y as f32;
    if f64::from(near) > y {
        near.next_down()
    } else {
        near
    }
}

/// The least `f32` that is not below `y`.
fn round_up(y: f64) -> f32 {
    -round_down(-y)
}

/// The file name of `world`'s manifest in a cook's output folder.
pub fn manifest_name(world: AssetId) -> String {
    format!("{:032x}.manifest", world.0)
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
