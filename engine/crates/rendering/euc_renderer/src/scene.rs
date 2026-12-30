//! The GPU scene: persistent per-instance data in structure-of-arrays storage buffers, updated
//! incrementally. Only instances that changed since the last upload are written, coalesced into
//! contiguous ranges.
//!
//! Group 1 of every scene pass (see [`crate::shaders::USER_FLAGS_WGSL`], whose accessors are the only
//! readers of the per-instance data). It is three storage buffers, visible to every stage, so a
//! pass keeps five of WebGPU's eight a stage for its own (REND-48, [`SCENE_STORAGE_BUFFERS`]):
//!
//! | Binding | Content | Bytes |
//! |---|---|---|
//! | 0 | the instance data: five tables packed in one buffer, after a 16-byte header that says where the last four start ([`SceneTableBytes`]) | |
//! | | per slot, a record: a compact static instance's ([`StaticInstance`]), or a full instance's index, palette offset, flags, geometry and material | 32 |
//! | | per full instance: transform and previous transform (3 affine rows each, relative to the scene origin), world bounding sphere, tint, added emission ([`InstanceOverrides`]) | 144 |
//! | | per static cell: its frame's origin from the scene origin and its step sizes | 32 |
//! | | joint palette and last frame's palette, 3 affine rows per joint | 48 each |
//! | 1 | materials ([`MaterialParams`]) | 48 each |
//! | 2 | geometry table ([`crate::mesh::GEOMETRY_STRIDE`]) | 112 each |
//!
//! A table that outgrows its room lays the buffer out again: a new buffer, written whole from
//! the CPU's copy, as a grown buffer was before.
//!
//! A removed material's entry goes back to the default parameters and is reused by the next
//! [`GpuScene::add_material`].
//!
//! Slots stay dense: removing an instance moves the last one into its slot, and removing a full
//! instance moves the last full one into its index. The previous transform is the transform at
//! the end of the previous frame, so motion vectors are right for anything moved once or many
//! times per frame.
//!
//! # Static instances (REND-10, REND-34)
//!
//! An instance spawned with [`GpuScene::spawn_static`] belongs to a static cell
//! ([`GpuScene::add_static_cell`]) and, when it fits, is kept as a 32-byte
//! [`StaticInstance`]: its position in step numbers of the cell's frame, not in world
//! coordinates. The CPU keeps that record in place of a full instance, the upload sends those
//! 32 bytes, and the GPU keeps nothing else for it: the accessors decode its transform, bounds
//! and info from the record and its cell's entry wherever a shader reads them. The scene keeps
//! where each cell is from the origin in a small table, so [`GpuScene::rebase`] rewrites one
//! entry per cell: static instances cost nothing per instance when the origin moves. Anything a
//! record cannot hold (a move, a skin, overrides, a non-uniform scale) puts the instance in the
//! full layout, where it behaves as any other.

use euc_math::{CellFrame, Quat, Vec3, WorldPos};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, Device, PipelineHandle,
    ShaderStages,
};
use serde::{Deserialize, Serialize};

use crate::deferred::BinPipelines;
use crate::forward_light::{ForwardBindings, ForwardLight};
use crate::math::{Mat4, Mat4Ext};
use crate::mesh::{GeometryId, MeshHandle, MeshPool, RangeAllocator};
use crate::shading_model::{ShadingModelDesc, ShadingModelTable};
use crate::static_instance::{
    cell_entry, StaticInstance, MAX_STATIC_CELLS, NO_CELL, STATIC_CELL_STRIDE,
    STATIC_INSTANCE_BYTES,
};
use crate::surface_weather::SurfaceTakes;
use crate::RenderError;

/// Instance flag: drawn into shadow views.
pub const FLAG_CAST_SHADOW: u32 = 1;
/// Instance flag: kept in the scene but not drawn.
pub const FLAG_HIDDEN: u32 = 2;
/// Instance flag: decals do not mark this instance's pixels (`euc_materials` decals, MAT-07).
pub const FLAG_NO_DECALS: u32 = 4;
/// Instance flag: the transform's determinant is negative (an odd number of negative scale
/// axes), so its triangles wind clockwise and draw in the mirrored draw bins (REND-13). The
/// scene sets it from the transform on spawn and in `set_transform`; [`GpuScene::set_flags`]
/// cannot set or clear it.
pub const FLAG_MIRRORED: u32 = 8;
/// Instance flag kept for the game (REND-69): the engine never sets it and never reads it, so a
/// game's own shaders and passes give it a meaning. The same bit on a material
/// ([`GpuScene::set_material_user_flags`]) marks every instance that wears it; in a shader,
/// `user_flags(slot)` ([`crate::shaders::USER_FLAGS_WGSL`]) is both together.
pub const FLAG_USER_0: u32 = 512;
/// The second instance flag kept for the game: see [`FLAG_USER_0`].
pub const FLAG_USER_1: u32 = 1024;
/// The third and last instance flag kept for the game: see [`FLAG_USER_0`].
pub const FLAG_USER_2: u32 = 2048;
/// Instance flag: it moves as a skinned thing does, though the scene holds no joints for it, as a
/// crowd's member. Puddles and snow lie on it only where its material says so (ENV-35).
pub const FLAG_MOVES: u32 = 64;
/// Every flag kept for the game.
pub const FLAG_USER_ALL: u32 = FLAG_USER_0 | FLAG_USER_1 | FLAG_USER_2;
/// Bytes per material entry.
pub const MATERIAL_STRIDE: u64 = 48;
/// Material flag: a render feature (a material graph in `euc_materials`) draws this material's
/// surfaces into the G-buffer, so the default G-buffer pipelines skip its instances. Depth-only
/// and overdraw pipelines still draw them. Stored in the entry's `params.z` as raw bits.
pub const MATERIAL_FLAG_FEATURE_DRAWN: u32 = 1;
/// Material flag: a feature resolves this material from the visibility buffer this frame
/// ([`crate::vis`]): id rasters draw its instances, and no G-buffer raster pass does.
pub const MATERIAL_FLAG_RESOLVED: u32 = 2;
/// Material flag: the material is drawn without back-face culling, so id rasters cull its
/// triangles by none.
pub const MATERIAL_FLAG_TWO_SIDED: u32 = 4;
/// Material flag: decals do not mark surfaces drawn with this material (MAT-07).
pub const MATERIAL_FLAG_NO_DECALS: u32 = 8;
/// Material flag: decals may mark these surfaces but never write their normal (MAT-07).
pub const MATERIAL_FLAG_NO_DECAL_NORMALS: u32 = 16;
/// The bits of the flag word that hold a material's [`MaterialWeather`]. They are put in at upload
/// and are never part of `MATERIAL_FLAG_*`.
const MATERIAL_WEATHER_BITS: u32 = 0x01ff_0000;
/// Material flag: the material's surfaces are translucent (REND-07). The renderer's G-buffer,
/// depth-only and shadow pipelines skip its instances, so they never write the G-buffer or depth
/// and cast no shadows; visibility-buffer id rasters (REND-06) must skip them too. The
/// translucency feature draws them with the material's [`TranslucentDraw`], or with the default
/// translucent pipeline from this entry's parameters (base colour alpha is the opacity).
pub const MATERIAL_FLAG_TRANSLUCENT: u32 = 32;

/// What the surfaces drawn with a material take of the weather (ENV-35): water, puddles and snow,
/// as the environment lays them over the finished G-buffer. The default takes all of it, but no
/// puddles and no snow on what is skinned or a crowd's member.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialWeather {
    /// How much water the surface soaks up: 0 none, so it only shines, to 1, so it is a fifth as
    /// bright when soaked. `None` is a guess from the roughness. Metal soaks up none either way.
    /// Kept in steps of a fourteenth.
    pub porosity: Option<f32>,
    /// Water wets it, and puddles lie on it. False keeps it dry; snow still lies on it.
    pub wets: bool,
    /// Whether puddles lie on it. `None` is yes for a thing that stands, no for a skinned one.
    pub puddles: Option<bool>,
    /// Whether snow lies on it. `None` as for `puddles`.
    pub snow: Option<bool>,
}

impl Default for MaterialWeather {
    fn default() -> Self {
        Self {
            porosity: None,
            wets: true,
            puddles: None,
            snow: None,
        }
    }
}

impl MaterialWeather {
    /// Bits 16 to 24 of the material's flag word: 16 to 19 the porosity (0 for none given, else
    /// one more than its fourteenths), 20 no water, 21 no puddles, 22 no snow, 23 and 24 puddles
    /// and snow though skinned. `env_takes_material` reads them.
    pub fn bits(self) -> u32 {
        // A NaN is no porosity.
        let porosity = self
            .porosity
            .filter(|p| !p.is_nan())
            .map_or(0, |p| (p.clamp(0.0, 1.0) * 14.0).round() as u32 + 1);
        let choice = |v: Option<bool>, no: u32, yes: u32| match v {
            None => 0,
            Some(false) => 1 << no,
            Some(true) => 1 << yes,
        };
        porosity << 16
            | u32::from(!self.wets) << 20
            | choice(self.puddles, 21, 23)
            | choice(self.snow, 22, 24)
    }

    /// What the bits say; the porosity comes back within 1/28.
    pub fn from_bits(bits: u32) -> Self {
        let porosity = bits >> 16 & 15;
        let choice = |no: u32, yes: u32| match (bits >> no & 1, bits >> yes & 1) {
            (0, 0) => None,
            (no, _) => Some(no == 0),
        };
        Self {
            porosity: (porosity > 0).then(|| (porosity - 1) as f32 / 14.0),
            wets: bits >> 20 & 1 == 0,
            puddles: choice(21, 23),
            snow: choice(22, 24),
        }
    }

    /// What a surface of the material takes, as the shader reads it back: the twin of
    /// `env_takes_material`. `moves` is true for a skinned instance or one with [`FLAG_MOVES`].
    pub fn takes(self, moves: bool) -> SurfaceTakes {
        let read = Self::from_bits(self.bits());
        let share = |v: Option<bool>| if v.unwrap_or(!moves) { 1.0 } else { 0.0 };
        SurfaceTakes {
            porosity: read.porosity,
            water: if read.wets { 1.0 } else { 0.0 },
            puddles: share(read.puddles),
            snow: share(read.snow),
        }
    }
}

/// An alpha-tested shadow caster pipeline a render feature registers for one material, so
/// shadow maps cut its surfaces out instead of drawing them solid (MAT-01). The pipelines take
/// the renderer's groups 0 to 2 (view, scene, visible list) and `bind_group` at group 3, and draw
/// only instances of `material`. Index 0 is static meshes, 1 skinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaskedShadowDraw {
    pub material: MaterialId,
    pub bind_group: BindGroup,
    pub pipelines: [PipelineHandle; 2],
    /// Moves whenever the material's parameters or bindings are written, so a shadow map kept
    /// from an earlier frame is drawn again (LGT-60). `None` when what the material cuts can
    /// change without a write (a virtual texture's pages): its casters are never kept.
    pub revision: Option<u64>,
}

/// A material's card-capture pipeline and group 3 (LGT-43), published by the material feature
/// for each material lighting asked for ([`GpuScene::request_card_captures`]) once it is ready.
/// The pipeline follows [`crate::card_capture`]'s contract: the static vertex layout,
/// [`crate::card_capture::CARD_CAPTURE_FORMATS`] and its depth, group 0 the capture uniform,
/// groups 1 and 2 empty, `bind_group` at group 3. `revision` moves whenever the material's
/// parameters or bindings are written, so a capture of it is redone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardCaptureDraw {
    pub material: MaterialId,
    pub bind_group: BindGroup,
    pub pipeline: PipelineHandle,
    /// Back faces are captured as front faces (normals flipped).
    pub two_sided: bool,
    pub revision: u64,
}

/// Pipelines and group 3 a material feature registers for one translucent material this frame
/// (REND-07). Each pipeline takes groups 0 (view), 1 (scene), 2
/// ([`crate::translucency::translucent_layout_desc`]) and 3 (`bind_group`), the renderer's
/// vertex layout for its draw bin, one `Rgba16Float` target with premultiplied blending, and
/// `Depth32Float` tested `GreaterEqual` without writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslucentDraw {
    pub material: MaterialId,
    pub bind_group: BindGroup,
    /// Per draw bin: a one-sided material's only pass, or a two-sided one's front faces
    /// (`CullMode::Back`, front face from [`crate::bin_front_face`]).
    pub pipelines: BinPipelines,
    /// Two-sided materials: the back faces (`CullMode::Front`), drawn before `pipelines` for
    /// each instance.
    pub back_faces: Option<BinPipelines>,
}

/// Palette offset meaning "not skinned".
pub const NO_SKIN: u32 = u32::MAX;

const INITIAL_INSTANCES: u32 = 1024;
const INITIAL_FULL: u32 = 256;
const INITIAL_CELLS: u32 = 16;
/// Storage buffers the scene binds in group 1, in every stage (REND-48): the packed instance
/// data, materials and geometries. WebGPU guarantees eight a stage, so a pass that binds the
/// scene has at least five for its own. A test holds the scene to this budget.
pub const SCENE_STORAGE_BUFFERS: u32 = 3;
/// Most storage buffers the scene may take in one stage (REND-48): what every pass that binds
/// it designs the rest of its bindings to.
pub const SCENE_STORAGE_BUDGET: u32 = 3;
/// Bytes of an entry of the packed instance data: one `vec4`.
const DATA_ENTRY: u64 = 16;
/// Entries a joint takes in each palette.
const JOINT_ENTRIES: u32 = 3;
/// Bytes of a full instance's data: transform and previous transform (three affine rows each),
/// the bounding sphere, the tint and the emission (REND-34).
pub const FULL_INSTANCE_BYTES: u64 = 144;
const INITIAL_MATERIALS: u32 = 64;
const INITIAL_JOINTS: u32 = 1024;
/// Dirty slots closer than this are uploaded as one range.
const COALESCE_GAP: u32 = 8;

/// An instance in the GPU scene. Ids order by index, then generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstanceId {
    index: u32,
    generation: u32,
}

impl InstanceId {
    /// The id as one number that orders as the id does: index, then generation. A stable tie
    /// for the translucency queue ([`crate::translucency::TranslucentItem::tie`]).
    pub fn to_bits(self) -> u64 {
        (u64::from(self.index) << 32) | u64::from(self.generation)
    }
}

/// A material slot. [`MaterialId::DEFAULT`] always exists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaterialId(pub u32);

impl MaterialId {
    /// The default opaque material: light grey, rough, not metallic.
    pub const DEFAULT: Self = Self(0);
}

/// Parameters of the default opaque material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialParams {
    /// Linear base colour and alpha.
    pub base_color: [f32; 4],
    /// Linear emitted radiance.
    pub emissive: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    /// Ambient occlusion baked into the material, 1 for none. It goes into the G-buffer's albedo
    /// alpha, and lighting multiplies it with screen-space AO.
    pub occlusion: f32,
}

impl Default for MaterialParams {
    fn default() -> Self {
        Self {
            base_color: [0.8, 0.8, 0.8, 1.0],
            emissive: [0.0; 3],
            roughness: 0.6,
            metallic: 0.0,
            occlusion: 1.0,
        }
    }
}

impl MaterialParams {
    fn to_bytes(self) -> [u8; MATERIAL_STRIDE as usize] {
        let values = [
            self.base_color[0],
            self.base_color[1],
            self.base_color[2],
            self.base_color[3],
            self.emissive[0],
            self.emissive[1],
            self.emissive[2],
            0.0,
            self.roughness.clamp(0.0, 1.0),
            self.metallic.clamp(0.0, 1.0),
            0.0,
            self.occlusion.clamp(0.0, 1.0),
        ];
        let mut out = [0u8; MATERIAL_STRIDE as usize];
        for (chunk, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            chunk.copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// Parameters one instance overrides without a material of its own: a tint that multiplies the
/// material's base colour, and emission added to the material's. The tint's alpha multiplies a
/// translucent surface's opacity (REND-07). The default changes nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstanceOverrides {
    pub tint: [f32; 4],
    /// Linear radiance added to the material's emission.
    pub emissive: [f32; 3],
}

impl Default for InstanceOverrides {
    fn default() -> Self {
        Self {
            tint: [1.0; 4],
            emissive: [0.0; 3],
        }
    }
}

/// What to spawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstanceDesc {
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
    pub geometry: GeometryId,
    pub material: MaterialId,
    pub flags: u32,
}

impl InstanceDesc {
    /// An unrotated, unscaled instance that casts shadows and uses the default material.
    pub fn new(geometry: GeometryId, position: WorldPos) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            geometry,
            material: MaterialId::DEFAULT,
            flags: FLAG_CAST_SHADOW,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    position: WorldPos,
    rotation: Quat,
    scale: Vec3,
}

/// A static cell of the scene: a frame static instances are placed in
/// ([`GpuScene::add_static_cell`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StaticCellId {
    index: u32,
    generation: u32,
}

/// The last move of the scene origin ([`GpuScene::last_rebase`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneRebase {
    pub from: WorldPos,
    pub to: WorldPos,
    /// [`GpuScene::origin_revision`] after the move.
    pub revision: u64,
}

impl SceneRebase {
    /// What to subtract from a position measured from the old origin to measure it from the
    /// new one. State kept in `f64` should be measured again instead: repeated subtractions
    /// round.
    pub fn delta(&self) -> Vec3 {
        self.to.relative_to(self.from)
    }
}

struct StaticCell {
    frame: CellFrame,
    /// Every instance spawned into the cell and still alive, compact or not.
    members: Vec<InstanceId>,
}

struct CellSlot {
    generation: u32,
    cell: Option<StaticCell>,
}

/// What a slot holds: a compact static instance, or a part drawn from an entry of `full`.
#[derive(Clone, Copy, Debug)]
enum SlotKind {
    Full(Part),
    Compact(StaticInstance),
}

/// A slot drawn from entry `at` of the full layout with its own geometry, material and flags.
/// An entry has one part, or one per part of a model that shares its transform (REND-38).
#[derive(Clone, Copy, Debug)]
struct Part {
    at: u32,
    geometry: GeometryId,
    material: MaterialId,
    flags: u32,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    id: u32,
    kind: SlotKind,
}

/// A slot's instance with nothing packed: what uploads and the CPU readers use.
#[derive(Clone, Copy)]
struct Unpacked {
    current: Pose,
    /// The model-space bounding sphere: its geometry's, or for a model's part the union of
    /// every part's (REND-38), so a model's parts cull as one.
    sphere: (Vec3, f32),
}

/// An entry of the full layout: what the GPU keeps per full instance (transforms, bounds,
/// overrides) and the joint palette, shared by every slot drawn from it. An ordinary instance is
/// one slot; a model spawned with [`GpuScene::spawn_parts`] or [`GpuScene::spawn_part`] is one
/// slot per part (REND-38).
#[derive(Clone, Debug)]
struct Instance {
    /// A slot drawn from this entry: the one marked when only the entry's data changed.
    slot: u32,
    /// The other slots drawn from it; empty unless the entry is a model of several parts.
    more: Vec<u32>,
    /// Index of the static cell it was spawned into, or `NO_CELL`.
    cell: u32,
    current: Pose,
    previous: Pose,
    /// `(palette offset, joints)`.
    skin: Option<(u32, u32)>,
    overrides: InstanceOverrides,
    /// [`GpuScene::frames`] when its transform or joints last changed, or it joined the full
    /// layout ([`GpuScene::slot_changed`]).
    changed: u64,
}

impl Instance {
    fn new(slot: u32, cell: u32, pose: Pose, changed: u64) -> Self {
        Self {
            changed,
            slot,
            more: Vec::new(),
            cell,
            current: pose,
            previous: pose,
            skin: None,
            overrides: InstanceOverrides::default(),
        }
    }

    /// Every slot drawn from the entry, `slot` first.
    fn members(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(self.slot).chain(self.more.iter().copied())
    }

    /// Records that the slot `from` moved to `to`.
    fn reslot(&mut self, from: u32, to: u32) {
        if self.slot == from {
            self.slot = to;
        } else if let Some(s) = self.more.iter_mut().find(|s| **s == from) {
            *s = to;
        }
    }
}

/// Upload counters, for tests and the stats overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneStats {
    pub instances: u32,
    pub capacity: u32,
    /// Instance slots written by the last upload.
    pub uploaded_slots: u32,
    /// Full-layout entries (transforms, bounds and overrides) written by the last upload: one
    /// per moved instance, and one per moved model however many parts it has (REND-38).
    pub uploaded_transforms: u32,
    /// Separate ranges the last upload wrote.
    pub upload_ranges: u32,
    /// Bytes written from the CPU by the last upload, the header of a new layout included.
    pub uploaded_bytes: u64,
    /// Bytes the last upload copied on the GPU, from the old instance data to a new layout's
    /// offsets, in place of writing them again from the CPU (REND-49).
    pub copied_bytes: u64,
    /// Instances kept in the compact static layout.
    pub compact_instances: u32,
    pub static_cells: u32,
}

/// Persistent instance, material, geometry and skinning data on the GPU.
pub struct GpuScene {
    /// The device the scene made its buffers, textures and bind group on, which it frees them
    /// on when dropped (REND-52).
    device: Device,
    meshes: MeshPool,
    materials: Vec<MaterialParams>,
    /// `MATERIAL_FLAG_*` bits per material.
    material_flags: Vec<u32>,
    /// `material_flags` as of the last upload: what this frame's shaders see.
    uploaded_flags: Vec<u32>,
    material_capacity: u32,
    materials_dirty: bool,
    /// How much of the fog each material takes ([`Self::set_material_fog`]).
    material_fog: Vec<f32>,
    /// What each material takes of the weather ([`Self::set_material_weather`]).
    material_weather: Vec<MaterialWeather>,
    /// Removed material entries, reused by the next `add_material`.
    free_materials: Vec<u32>,
    /// Per slot.
    slots: Vec<Slot>,
    /// The instances in the full layout, dense, each knowing its slot.
    full: Vec<Instance>,
    cells: Vec<CellSlot>,
    free_cells: Vec<u32>,
    live_cells: u32,
    cells_dirty: bool,
    /// Every full instance's data is written again at the next upload (an origin move): their
    /// records do not change, so their slots are not marked.
    full_moved: bool,
    compact_count: u32,
    /// `r.scene.compact_static`: off stores every static instance in the full layout.
    compact_static: bool,
    origin_revision: u64,
    last_rebase: Option<SceneRebase>,
    /// Per id index: `(slot or NO_SLOT, generation)`.
    ids: Vec<(u32, u32)>,
    free_ids: Vec<u32>,
    dirty: Vec<bool>,
    dirty_slots: Vec<u32>,
    moved_now: Vec<u32>,
    skinned_now: Vec<u32>,
    origin: WorldPos,
    capacity: u32,
    max_instances: u32,
    /// Group 1's binding 0: the header, then per slot a compact instance's record or a full
    /// instance's ([`full_record`]), per full instance by its index in `full`
    /// [`FULL_INSTANCE_BYTES`], per static cell [`STATIC_CELL_STRIDE`] bytes ([`cell_entry`]),
    /// and the two palettes. `tables` says where each starts.
    data: Buffer,
    tables: DataTables,
    /// The most bytes `data` may take: the device's storage binding and buffer limits, and
    /// `u32::MAX` entries. A spawn or palette that would need more fails instead.
    data_limit: u64,
    material_buffer: Buffer,
    /// Counts spawns, despawns and geometry changes ([`Self::draw_revision`]).
    draw_revision: u64,
    /// Counts changes of what material or bin an instance draws in ([`Self::material_revision`]).
    material_revision: u64,
    palette: Vec<[f32; 12]>,
    prev_palette: Vec<[f32; 12]>,
    palette_alloc: RangeAllocator,
    palette_dirty: bool,
    layout: BindGroupLayout,
    bind_group: Option<BindGroup>,
    bound: Option<(u64, u64)>,
    masked_shadow: Vec<MaskedShadowDraw>,
    /// The materials lighting wants card captures of, and the draws published for them.
    card_capture_requests: std::collections::BTreeSet<MaterialId>,
    card_capture: Vec<CardCaptureDraw>,
    /// Sorted by material.
    translucent: Vec<TranslucentDraw>,
    forward_light: ForwardLight,
    forward_light_buffer: Buffer,
    forward_fallbacks: ForwardBindings,
    shading_models: ShadingModelTable,
    epoch: u64,
    /// Frames ended ([`Self::end_frame`]).
    frames: u64,
    stats: SceneStats,
}

const NO_SLOT: u32 = u32::MAX;

impl Drop for GpuScene {
    /// Frees every GPU resource the scene made (REND-52): its mesh pool, data and material
    /// buffers, its bind group and the forward fallbacks. The device destroys each once the GPU
    /// has finished the work submitted so far.
    fn drop(&mut self) {
        let device = &self.device;
        if let Some(group) = self.bind_group.take() {
            device.destroy_bind_group(group);
        }
        self.meshes.destroy(device);
        device.destroy_buffer(self.data);
        device.destroy_buffer(self.material_buffer);
        self.forward_fallbacks.destroy(device);
        device.destroy_buffer(self.forward_light_buffer);
    }
}

fn storage(device: &Device, label: &str, size: u64) -> Result<Buffer, RenderError> {
    Ok(device.create_buffer(&BufferDesc::new(
        label,
        size.max(16),
        BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    ))?)
}

impl GpuScene {
    /// An empty scene holding at most `max_instances` instances (`r.max_instances`).
    pub fn new(device: &Device, max_instances: u32) -> Result<Self, RenderError> {
        let capacity = INITIAL_INSTANCES.min(max_instances.max(1));
        let forward_light_buffer = device.create_buffer(&BufferDesc::new(
            "renderer.forward_light",
            ForwardLight::BYTES,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        // A device with too few storage buffers in a stage for the scene's three (WebGL2 has
        // none) gets an empty layout, so a 2D renderer still opens on it: 2D pipelines never
        // bind the scene.
        let desc = if Self::bindable(device) {
            scene_layout_desc()
        } else {
            BindGroupLayoutDesc::new("renderer.scene", Vec::new())
        };
        let layout = device.create_bind_group_layout(&desc)?;
        let caps = device.caps();
        // A device without compute reports no storage binding size; it never binds the scene.
        let binding = match caps.max_storage_buffer_binding_size {
            0 => caps.max_buffer_size,
            size => size,
        };
        let data_limit = binding.min(caps.max_buffer_size).min(entry_bytes(u32::MAX));
        let initial = TableCounts {
            records: capacity,
            full: INITIAL_FULL,
            cells: INITIAL_CELLS,
            joints: INITIAL_JOINTS,
        };
        let tables = DataTables::new(plan_tables(initial, initial, max_instances, data_limit)?);
        let mut scene = Self {
            device: device.clone(),
            meshes: MeshPool::new(device)?,
            materials: vec![MaterialParams::default()],
            material_flags: vec![0],
            uploaded_flags: Vec::new(),
            material_capacity: INITIAL_MATERIALS,
            materials_dirty: true,
            material_fog: vec![1.0],
            material_weather: vec![MaterialWeather::default()],
            free_materials: Vec::new(),
            slots: Vec::new(),
            full: Vec::new(),
            cells: Vec::new(),
            free_cells: Vec::new(),
            live_cells: 0,
            cells_dirty: false,
            full_moved: false,
            compact_count: 0,
            compact_static: true,
            origin_revision: 0,
            last_rebase: None,
            ids: Vec::new(),
            free_ids: Vec::new(),
            dirty: Vec::new(),
            dirty_slots: Vec::new(),
            moved_now: Vec::new(),
            skinned_now: Vec::new(),
            origin: WorldPos::ORIGIN,
            capacity,
            max_instances: max_instances.max(1),
            data: storage(device, "renderer.scene.data", tables.bytes())?,
            tables,
            data_limit,
            material_buffer: storage(
                device,
                "renderer.scene.materials",
                INITIAL_MATERIALS as u64 * MATERIAL_STRIDE,
            )?,
            draw_revision: 0,
            material_revision: 0,
            palette: Vec::new(),
            prev_palette: Vec::new(),
            palette_alloc: RangeAllocator::new(INITIAL_JOINTS),
            palette_dirty: false,
            layout,
            bind_group: None,
            bound: None,
            masked_shadow: Vec::new(),
            card_capture_requests: std::collections::BTreeSet::new(),
            card_capture: Vec::new(),
            translucent: Vec::new(),
            forward_light: ForwardLight::default(),
            forward_light_buffer,
            forward_fallbacks: ForwardBindings::new(device, forward_light_buffer)?,
            shading_models: ShadingModelTable::default(),
            epoch: 0,
            frames: 1,
            stats: SceneStats::default(),
        };
        scene.palette.resize(INITIAL_JOINTS as usize, IDENTITY_ROWS);
        scene
            .prev_palette
            .resize(INITIAL_JOINTS as usize, IDENTITY_ROWS);
        device.write_buffer(scene.data, 0, &scene.tables.header())?;
        Ok(scene)
    }

    /// Whether `device` can bind the scene: [`SCENE_STORAGE_BUFFERS`] storage buffers in every
    /// stage.
    pub fn bindable(device: &Device) -> bool {
        device.caps().max_storage_buffers_per_stage >= SCENE_STORAGE_BUFFERS
    }

    pub fn meshes(&self) -> &MeshPool {
        &self.meshes
    }

    pub fn meshes_mut(&mut self) -> &mut MeshPool {
        &mut self.meshes
    }

    /// Adds a material, in the entry of a removed one when there is one.
    pub fn add_material(&mut self, params: MaterialParams) -> MaterialId {
        self.materials_dirty = true;
        if let Some(index) = self.free_materials.pop() {
            self.materials[index as usize] = params;
            self.material_flags[index as usize] = 0;
            self.material_fog[index as usize] = 1.0;
            self.material_weather[index as usize] = MaterialWeather::default();
            return MaterialId(index);
        }
        self.materials.push(params);
        self.material_flags.push(0);
        self.material_fog.push(1.0);
        self.material_weather.push(MaterialWeather::default());
        MaterialId(self.materials.len() as u32 - 1)
    }

    /// Removes a material: its entry returns to the default parameters and flags, and the next
    /// [`Self::add_material`] reuses it. The default material cannot be removed, nor one that
    /// an instance still uses.
    pub fn remove_material(&mut self, id: MaterialId) -> Result<(), RenderError> {
        let index = id.0 as usize;
        if id == MaterialId::DEFAULT
            || index >= self.materials.len()
            || self.free_materials.contains(&id.0)
        {
            return Err(RenderError::UnknownHandle(format!("material {}", id.0)));
        }
        if let Some(user) = self
            .slots
            .iter()
            .find(|s| self.kind_material(&s.kind) == id)
        {
            return Err(RenderError::UnknownHandle(format!(
                "material {} is still used by instance {}",
                id.0, user.id
            )));
        }
        self.materials[index] = MaterialParams::default();
        self.material_flags[index] = 0;
        self.material_fog[index] = 1.0;
        self.material_weather[index] = MaterialWeather::default();
        self.free_materials.push(id.0);
        self.materials_dirty = true;
        Ok(())
    }

    /// Material entries in use, the default included.
    pub fn material_count(&self) -> u32 {
        (self.materials.len() - self.free_materials.len()) as u32
    }

    /// One past the highest `MaterialId` ever handed out, freed entries included: the size of
    /// a table indexed by material, such as the visibility buffer's bins.
    pub fn material_slots(&self) -> u32 {
        self.materials.len() as u32
    }

    /// Sets the parameters `id` overrides. They reach the GPU at the next upload.
    pub fn set_overrides(
        &mut self,
        id: InstanceId,
        overrides: InstanceOverrides,
    ) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        if self.full_at(slot).is_none() && overrides == InstanceOverrides::default() {
            return Ok(());
        }
        self.room_to_promote(slot)?;
        self.full_mut(slot).overrides = overrides;
        self.mark(slot);
        Ok(())
    }

    pub fn overrides(&self, id: InstanceId) -> Option<InstanceOverrides> {
        let slot = self.slot(id)?;
        Some(
            self.full_at(slot)
                .map_or_else(InstanceOverrides::default, |i| i.overrides),
        )
    }

    /// The material an instance draws with.
    pub fn material_of(&self, id: InstanceId) -> Option<MaterialId> {
        self.slot_material(self.slot(id)?)
    }

    /// Sets a material's `MATERIAL_FLAG_*` bits. They reach the GPU at the next upload.
    pub fn set_material_flags(&mut self, id: MaterialId, flags: u32) -> Result<(), RenderError> {
        let slot = self
            .material_flags
            .get_mut(id.0 as usize)
            .ok_or_else(|| RenderError::UnknownHandle(format!("material {}", id.0)))?;
        if *slot != flags {
            *slot = flags;
            self.materials_dirty = true;
            self.material_revision += 1;
        }
        Ok(())
    }

    /// Sets the game's own flags ([`FLAG_USER_0`] to [`FLAG_USER_2`]) on a material, for every
    /// instance that wears it. Other bits are ignored, and the material's own flags stay. A change
    /// remakes the table that draws are sorted by, so flag instances for what changes often.
    pub fn set_material_user_flags(
        &mut self,
        id: MaterialId,
        flags: u32,
    ) -> Result<(), RenderError> {
        let own = self.material_flags(id) & !FLAG_USER_ALL;
        self.set_material_flags(id, own | (flags & FLAG_USER_ALL))
    }

    /// Sets the game's own flags ([`FLAG_USER_0`] to [`FLAG_USER_2`]) on an instance, whatever its
    /// others are. Other bits are ignored. A model's parts are set one by one.
    pub fn set_user_flags(&mut self, id: InstanceId, flags: u32) -> Result<(), RenderError> {
        let was = self.flags(id).unwrap_or(0) & !FLAG_USER_ALL;
        self.set_flags(id, was | (flags & FLAG_USER_ALL))
    }

    /// A material's `MATERIAL_FLAG_*` bits, or 0 for an unknown material.
    pub fn material_flags(&self, id: MaterialId) -> u32 {
        self.material_flags.get(id.0 as usize).copied().unwrap_or(0)
    }

    /// Sets how much of the fog the surfaces drawn with a material take: 1 all of it, as at
    /// first, and 0 none (ENV-45). An environment feature reads it from the material table's
    /// `emissive.w`, which holds 1 less this. It reaches the GPU at the next upload.
    pub fn set_material_fog(&mut self, id: MaterialId, fog: f32) -> Result<(), RenderError> {
        let slot = self
            .material_fog
            .get_mut(id.0 as usize)
            .ok_or_else(|| RenderError::UnknownHandle(format!("material {}", id.0)))?;
        let fog = if fog.is_finite() {
            fog.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if *slot != fog {
            *slot = fog;
            self.materials_dirty = true;
        }
        Ok(())
    }

    /// Whether some material takes less than all of the fog.
    pub fn has_material_fog(&self) -> bool {
        self.material_fog.iter().any(|&fog| fog < 1.0)
    }

    /// Sets what the surfaces drawn with a material take of the weather (ENV-35). It reaches the
    /// GPU at the next upload, beside the material's flags; unlike them it changes no draw order.
    pub fn set_material_weather(
        &mut self,
        id: MaterialId,
        weather: MaterialWeather,
    ) -> Result<(), RenderError> {
        let slot = self
            .material_weather
            .get_mut(id.0 as usize)
            .ok_or_else(|| RenderError::UnknownHandle(format!("material {}", id.0)))?;
        if slot.bits() != weather.bits() {
            self.materials_dirty = true;
        }
        *slot = weather;
        Ok(())
    }

    /// What a material takes of the weather.
    pub fn material_weather(&self, id: MaterialId) -> Option<MaterialWeather> {
        self.material_weather.get(id.0 as usize).copied()
    }

    /// A material's `MATERIAL_FLAG_*` bits as of the last [`Self::upload`], which is what this
    /// frame's shaders see; 0 for a material not uploaded yet.
    pub fn uploaded_material_flags(&self, id: MaterialId) -> u32 {
        self.uploaded_flags.get(id.0 as usize).copied().unwrap_or(0)
    }

    pub fn set_material_params(
        &mut self,
        id: MaterialId,
        params: MaterialParams,
    ) -> Result<(), RenderError> {
        let slot = self
            .materials
            .get_mut(id.0 as usize)
            .ok_or_else(|| RenderError::UnknownHandle(format!("material {}", id.0)))?;
        *slot = params;
        self.materials_dirty = true;
        Ok(())
    }

    pub fn material(&self, id: MaterialId) -> Option<MaterialParams> {
        self.materials.get(id.0 as usize).copied()
    }

    /// Adds an instance. Fails with [`RenderError::SceneFull`] at `r.max_instances`.
    pub fn spawn(&mut self, desc: InstanceDesc) -> Result<InstanceId, RenderError> {
        self.spawn_in(desc, None)
    }

    /// Spawns a model of several parts at `desc`'s place, one instance per part with its
    /// geometry and material, such as the geometries [`crate::MeshPool::upload_parts`] made
    /// from a mesh's submeshes; `desc.geometry` and `desc.material` are unused and every part
    /// takes `desc.flags`. The parts share one model transform (REND-38): moving, teleporting,
    /// skinning or overriding any of them does it to all, which uploads one transform, and they
    /// cull as one, against a sphere around every part. Each keeps its own geometry, material
    /// and flags, and is despawned on its own (the model goes with its last part). On an error
    /// none stays spawned.
    pub fn spawn_parts(
        &mut self,
        desc: InstanceDesc,
        parts: &[(GeometryId, MaterialId)],
    ) -> Result<Vec<InstanceId>, RenderError> {
        let Some((&(geometry, material), rest)) = parts.split_first() else {
            return Ok(Vec::new());
        };
        let first = self.spawn(InstanceDesc {
            geometry,
            material,
            ..desc
        })?;
        let mut out = Vec::with_capacity(parts.len());
        out.push(first);
        for &(geometry, material) in rest {
            match self.spawn_part(first, geometry, material, desc.flags) {
                Ok(id) => out.push(id),
                Err(e) => {
                    for id in out {
                        self.despawn(id);
                    }
                    return Err(e);
                }
            }
        }
        Ok(out)
    }

    /// Adds a part to `model`'s instance: a new instance with its own geometry, material and
    /// flags that shares `model`'s transform, previous transform, overrides and joint palette,
    /// and so moves with it (REND-38). Every part of a model can name it. A compact static
    /// instance moves to the full layout first; the part joins its static cell. Fails with
    /// [`RenderError::SceneFull`] at `r.max_instances`.
    pub fn spawn_part(
        &mut self,
        model: InstanceId,
        geometry: GeometryId,
        material: MaterialId,
        flags: u32,
    ) -> Result<InstanceId, RenderError> {
        let owner = self.slot_or_err(model)?;
        self.check_spawn(geometry, material)?;
        let promote = matches!(self.slots[owner as usize].kind, SlotKind::Compact(_));
        self.room_for(1, u32::from(promote), 0, 0)?;
        let at = self.full_index(owner);
        let (index, slot) = self.new_slot();
        self.slots.push(Slot {
            id: index,
            kind: SlotKind::Full(Part {
                at: at as u32,
                geometry,
                material,
                flags: flags & !FLAG_MIRRORED,
            }),
        });
        self.dirty.push(false);
        let entry = &mut self.full[at];
        entry.more.push(slot);
        let cell = entry.cell;
        // The new slot's record, and the entry's bounds, which now cover the part.
        self.mark(slot);
        self.draw_revision += 1;
        let id = InstanceId {
            index,
            generation: self.ids[index as usize].1,
        };
        if let Some(c) = self
            .cells
            .get_mut(cell as usize)
            .and_then(|c| c.cell.as_mut())
        {
            c.members.push(id);
        }
        Ok(id)
    }

    /// Every instance drawn with `id`'s transform: `id`'s model's parts
    /// ([`Self::spawn_parts`]), or `id` alone.
    pub fn model_parts(&self, id: InstanceId) -> Vec<InstanceId> {
        let Some(slot) = self.slot(id) else {
            return Vec::new();
        };
        match self.full_at(slot) {
            Some(entry) => entry
                .members()
                .filter_map(|s| self.slot_instance(s))
                .collect(),
            None => vec![id],
        }
    }

    /// Adds a static cell: a frame static instances are placed in, such as a streaming cell of
    /// world partition. Fails with [`RenderError::SceneFull`] past [`MAX_STATIC_CELLS`].
    pub fn add_static_cell(&mut self, frame: CellFrame) -> Result<StaticCellId, RenderError> {
        let index = match self.free_cells.pop() {
            Some(index) => index,
            None => {
                if self.cells.len() as u32 >= MAX_STATIC_CELLS {
                    return Err(RenderError::SceneFull {
                        capacity: MAX_STATIC_CELLS,
                    });
                }
                self.room_for(0, 0, 1, 0)?;
                self.cells.push(CellSlot {
                    generation: 0,
                    cell: None,
                });
                self.cells.len() as u32 - 1
            }
        };
        let slot = &mut self.cells[index as usize];
        slot.cell = Some(StaticCell {
            frame,
            members: Vec::new(),
        });
        self.live_cells += 1;
        self.cells_dirty = true;
        Ok(StaticCellId {
            index,
            generation: slot.generation,
        })
    }

    /// Removes a static cell and every instance spawned into it that is still alive, as when
    /// its streaming cell unloads. Returns how many instances went.
    pub fn remove_static_cell(&mut self, cell: StaticCellId) -> u32 {
        let Some(slot) = self
            .cells
            .get_mut(cell.index as usize)
            .filter(|c| c.generation == cell.generation)
        else {
            return 0;
        };
        let Some(removed) = slot.cell.take() else {
            return 0;
        };
        slot.generation = slot.generation.wrapping_add(1);
        self.free_cells.push(cell.index);
        self.live_cells -= 1;
        let mut count = 0;
        for id in removed.members {
            if self.slot(id).is_some() {
                self.despawn(id);
                count += 1;
            }
        }
        count
    }

    /// The frame of a static cell.
    pub fn static_cell_frame(&self, cell: StaticCellId) -> Option<CellFrame> {
        self.static_cell(cell).map(|c| c.frame)
    }

    /// How many live instances were spawned into a static cell.
    pub fn static_cell_len(&self, cell: StaticCellId) -> Option<u32> {
        self.static_cell(cell).map(|c| c.members.len() as u32)
    }

    pub fn static_cell_count(&self) -> u32 {
        self.live_cells
    }

    /// Adds an instance that will not move, as part of `cell`. It is kept in the compact
    /// layout when it fits ([`StaticInstance::encode`]: one positive scale, a position inside
    /// the cell's frame, an unskinned geometry) and in the full layout when it does not; either
    /// way it draws the same and every `GpuScene` call works on it. A later change a record
    /// cannot hold moves it to the full layout. [`Self::remove_static_cell`] removes it with
    /// its cell.
    pub fn spawn_static(
        &mut self,
        cell: StaticCellId,
        desc: InstanceDesc,
    ) -> Result<InstanceId, RenderError> {
        if self.static_cell(cell).is_none() {
            return Err(RenderError::UnknownHandle(format!("static cell {cell:?}")));
        }
        let id = self.spawn_in(desc, Some(cell.index))?;
        if let Some(c) = self.cells[cell.index as usize].cell.as_mut() {
            c.members.push(id);
        }
        Ok(id)
    }

    /// True when the instance is kept in the compact static layout.
    pub fn is_compact(&self, id: InstanceId) -> Option<bool> {
        Some(self.full_at(self.slot(id)?).is_none())
    }

    /// The compact record of an instance, when it has one.
    pub fn static_instance(&self, id: InstanceId) -> Option<StaticInstance> {
        match self.slots[self.slot(id)? as usize].kind {
            SlotKind::Compact(record) => Some(record),
            SlotKind::Full(_) => None,
        }
    }

    /// Instances kept in the compact static layout.
    pub fn compact_len(&self) -> u32 {
        self.compact_count
    }

    /// `r.scene.compact_static`: when off, [`Self::spawn_static`] stores every instance in the
    /// full layout. Instances already spawned keep the layout they have.
    pub fn set_compact_static(&mut self, on: bool) {
        self.compact_static = on;
    }

    fn static_cell(&self, cell: StaticCellId) -> Option<&StaticCell> {
        self.cells
            .get(cell.index as usize)
            .filter(|c| c.generation == cell.generation)?
            .cell
            .as_ref()
    }

    /// Fails when a spawn of `geometry` with `material` could not be made.
    fn check_spawn(&self, geometry: GeometryId, material: MaterialId) -> Result<(), RenderError> {
        if self.meshes.geometry(geometry).is_none() {
            return Err(RenderError::UnknownHandle(format!(
                "geometry {}",
                geometry.0
            )));
        }
        if self.materials.get(material.0 as usize).is_none() {
            return Err(RenderError::UnknownHandle(format!(
                "material {}",
                material.0
            )));
        }
        if self.slots.len() as u32 >= self.max_instances {
            return Err(RenderError::SceneFull {
                capacity: self.max_instances,
            });
        }
        Ok(())
    }

    /// An id for the slot about to be pushed: `(id index, slot)`.
    fn new_slot(&mut self) -> (u32, u32) {
        let index = match self.free_ids.pop() {
            Some(index) => index,
            None => {
                self.ids.push((NO_SLOT, 0));
                self.ids.len() as u32 - 1
            }
        };
        let slot = self.slots.len() as u32;
        self.ids[index as usize].0 = slot;
        (index, slot)
    }

    fn spawn_in(
        &mut self,
        desc: InstanceDesc,
        cell: Option<u32>,
    ) -> Result<InstanceId, RenderError> {
        self.check_spawn(desc.geometry, desc.material)?;
        let flags = desc.flags & !FLAG_MIRRORED;
        let record = cell.filter(|_| self.compact_static).and_then(|cell| {
            let frame = self.cells[cell as usize].cell.as_ref()?.frame;
            let skinned = self.meshes.geometry(desc.geometry)?.skinned;
            let desc = InstanceDesc { flags, ..desc };
            (!skinned)
                .then(|| StaticInstance::encode(&desc, &frame, cell).ok())
                .flatten()
        });
        self.room_for(1, u32::from(record.is_none()), 0, 0)?;
        let (index, slot) = self.new_slot();
        let kind = match record {
            Some(record) => {
                self.compact_count += 1;
                SlotKind::Compact(record)
            }
            None => {
                let pose = Pose {
                    position: desc.position,
                    rotation: desc.rotation,
                    scale: desc.scale,
                };
                self.full.push(Instance::new(
                    slot,
                    cell.unwrap_or(NO_CELL),
                    pose,
                    self.frames,
                ));
                SlotKind::Full(Part {
                    at: self.full.len() as u32 - 1,
                    geometry: desc.geometry,
                    material: desc.material,
                    flags,
                })
            }
        };
        self.slots.push(Slot { id: index, kind });
        self.dirty.push(false);
        self.mark(slot);
        self.draw_revision += 1;
        Ok(InstanceId {
            index,
            generation: self.ids[index as usize].1,
        })
    }

    /// Removes an instance. The last slot moves into its place.
    pub fn despawn(&mut self, id: InstanceId) {
        let Some(slot) = self.slot(id) else { return };
        let cell = match self.slots[slot as usize].kind {
            SlotKind::Compact(record) => {
                self.compact_count -= 1;
                record.cell()
            }
            SlotKind::Full(part) if !self.full[part.at as usize].more.is_empty() => {
                // A part of a model that keeps others: the entry stays for them.
                let entry = &mut self.full[part.at as usize];
                if entry.slot == slot {
                    entry.slot = entry.more.swap_remove(0);
                } else if let Some(k) = entry.more.iter().position(|&s| s == slot) {
                    entry.more.swap_remove(k);
                }
                let (anchor, cell) = (entry.slot, entry.cell);
                let moving = entry.previous != entry.current;
                // Its bounds no longer cover the part.
                self.mark(anchor);
                // A move this frame may have been made through the part going: `end_frame`
                // still catches the model's previous transform up.
                if moving {
                    self.moved_now.push(self.slots[anchor as usize].id);
                }
                cell
            }
            SlotKind::Full(part) => {
                let index = part.at;
                let instance = self.full.swap_remove(index as usize);
                if let Some((offset, joints)) = instance.skin {
                    self.palette_alloc.free(offset, joints);
                }
                // The last entry takes the index: its parts' records and its data move.
                if index < self.full.len() as u32 {
                    for k in 0..=self.full[index as usize].more.len() {
                        let entry = &self.full[index as usize];
                        let moved = if k == 0 {
                            entry.slot
                        } else {
                            entry.more[k - 1]
                        };
                        if let SlotKind::Full(p) = &mut self.slots[moved as usize].kind {
                            p.at = index;
                        }
                        self.mark(moved);
                    }
                }
                instance.cell
            }
        };
        // A cell being removed has already given its members up.
        if let Some(c) = self
            .cells
            .get_mut(cell as usize)
            .and_then(|c| c.cell.as_mut())
            && let Some(at) = c.members.iter().position(|m| *m == id)
        {
            c.members.swap_remove(at);
        }
        let last = self.slots.len() as u32 - 1;
        self.slots.swap_remove(slot as usize);
        self.dirty.pop();
        if slot != last {
            let moved = self.slots[slot as usize];
            self.ids[moved.id as usize].0 = slot;
            if let SlotKind::Full(part) = moved.kind {
                self.full[part.at as usize].reslot(last, slot);
            }
            self.mark(slot);
        }
        self.dirty_slots.retain(|&s| s < last);
        let entry = &mut self.ids[id.index as usize];
        entry.0 = NO_SLOT;
        entry.1 = entry.1.wrapping_add(1);
        self.free_ids.push(id.index);
        self.draw_revision += 1;
    }

    /// The instance's current slot (its index in the GPU arrays).
    pub fn slot(&self, id: InstanceId) -> Option<u32> {
        let (slot, generation) = *self.ids.get(id.index as usize)?;
        (generation == id.generation && slot != NO_SLOT).then_some(slot)
    }

    /// Moves an instance, and every part of its model with it ([`Self::spawn_parts`]). Its
    /// previous transform stays at last frame's end.
    pub fn set_transform(
        &mut self,
        id: InstanceId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        self.room_to_promote(slot)?;
        let at = self.full_index(slot);
        let pose = Pose {
            position,
            rotation,
            scale,
        };
        let entry = &mut self.full[at];
        let flipped = mirrored_flag(&entry.current) != mirrored_flag(&pose);
        if entry.current != pose {
            entry.changed = self.frames;
        }
        entry.current = pose;
        self.moved_now.push(id.index);
        if flipped {
            // Every part's record carries `FLAG_MIRRORED`.
            self.mark_entry(at);
            self.material_revision += 1;
        } else {
            self.mark(slot);
        }
        Ok(())
    }

    /// Moves an instance with no motion: previous and current transforms both change, for
    /// every part of its model ([`Self::spawn_parts`]). A
    /// skinned instance's previous joint palette becomes its current one too, so a teleport
    /// made after this frame's [`set_skin`](Self::set_skin) is no motion for the joints either
    /// (a respawn that resets the animation, REND-28).
    pub fn teleport(
        &mut self,
        id: InstanceId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        self.set_transform(id, position, rotation, scale)?;
        let instance = self.full_mut(self.slot_or_err(id)?);
        instance.previous = instance.current;
        if let Some((offset, n)) = instance.skin {
            let range = offset as usize..(offset + n) as usize;
            self.prev_palette[range.clone()].copy_from_slice(&self.palette[range]);
            self.palette_dirty = true;
        }
        Ok(())
    }

    pub fn set_material(
        &mut self,
        id: InstanceId,
        material: MaterialId,
    ) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        if self.materials.get(material.0 as usize).is_none() {
            return Err(RenderError::UnknownHandle(format!(
                "material {}",
                material.0
            )));
        }
        match &mut self.slots[slot as usize].kind {
            SlotKind::Compact(record) => record.set_material(material),
            SlotKind::Full(part) => part.material = material,
        }
        self.mark(slot);
        self.material_revision += 1;
        Ok(())
    }

    /// Draws an instance with another geometry, such as the next frame of a figure's walk.
    pub fn set_geometry(
        &mut self,
        id: InstanceId,
        geometry: GeometryId,
    ) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        let Some(entry) = self.meshes.geometry(geometry) else {
            return Err(RenderError::UnknownHandle(format!(
                "geometry {}",
                geometry.0
            )));
        };
        let skinned = entry.skinned;
        if skinned {
            self.room_to_promote(slot)?;
        }
        match &mut self.slots[slot as usize].kind {
            SlotKind::Compact(record) if !skinned => record.set_geometry(geometry),
            _ => self.part_mut(slot).geometry = geometry,
        }
        // The record, and the entry's bounds, which a model's other parts share.
        self.mark(slot);
        self.draw_revision += 1;
        Ok(())
    }

    /// Writes new vertices into an uploaded mesh, as often as every frame (REND-65): a bent arm,
    /// a whip, a ribbon. Every instance that draws it changes shape. `mesh` must have as many
    /// vertices and indices as before and the same layout; pass normals, or they are computed.
    ///
    /// Bounds, culling and shadows follow. Motion vectors do not: they hold only the
    /// instance's own movement, so a part that moves fast inside the mesh takes a little more
    /// smear from temporal antialiasing than a skinned one.
    pub fn update_mesh(
        &mut self,
        device: &Device,
        handle: MeshHandle,
        mesh: &crate::mesh::MeshData,
    ) -> Result<(), RenderError> {
        let drawn: Vec<u32> = (0..self.slots.len() as u32)
            .filter(|&slot| {
                let geometry = match self.slots[slot as usize].kind {
                    SlotKind::Compact(record) => record.geometry(),
                    SlotKind::Full(part) => part.geometry,
                };
                self.meshes
                    .geometry(geometry)
                    .is_some_and(|g| g.lods.iter().any(|(m, _)| *m == handle))
            })
            .collect();
        for &slot in &drawn {
            self.room_to_promote(slot)?;
        }
        self.meshes.rewrite(device, handle, mesh)?;
        for slot in drawn {
            let at = self.full_index(slot);
            self.full[at].changed = self.frames;
            self.mark(slot);
        }
        Ok(())
    }

    /// The `FLAG_*` bits of an instance.
    pub fn flags(&self, id: InstanceId) -> Option<u32> {
        Some(match self.slots[self.slot(id)? as usize].kind {
            SlotKind::Compact(record) => record.flags(),
            SlotKind::Full(part) => part.flags,
        })
    }

    pub fn set_flags(&mut self, id: InstanceId, flags: u32) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        let flags = flags & !FLAG_MIRRORED;
        if flags & !crate::static_instance::STATIC_FLAG_MASK != 0 {
            self.room_to_promote(slot)?;
        }
        match &mut self.slots[slot as usize].kind {
            SlotKind::Compact(record) if flags & !crate::static_instance::STATIC_FLAG_MASK == 0 => {
                record.set_flags(flags)
            }
            _ => self.part_mut(slot).flags = flags,
        }
        self.mark(slot);
        Ok(())
    }

    /// Sets a skinned instance's joint matrices (model space, already multiplied by the inverse
    /// bind matrices). The first call allocates its palette range. A model's parts share one
    /// palette ([`Self::spawn_parts`]).
    pub fn set_skin(&mut self, id: InstanceId, joints: &[Mat4]) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        let count = joints.len() as u32;
        // A new range that does not fit the palette grows it: room for twice the palette, or
        // failing that for exactly one more range, checked before anything changes.
        let skin = self.full_at(slot).and_then(|i| i.skin);
        let palette_room = match skin {
            Some((_, n)) if n == count => None,
            _ => {
                let mut alloc = self.palette_alloc.clone();
                if let Some((offset, n)) = skin {
                    alloc.free(offset, n);
                }
                if alloc.alloc(count).is_some() {
                    None
                } else {
                    let at_most = self.palette_alloc.capacity().saturating_add(count);
                    let doubled = at_most.checked_next_power_of_two().unwrap_or(at_most);
                    let promote = u32::from(self.full_at(slot).is_none());
                    Some(match self.room_for(0, promote, 0, doubled) {
                        Ok(()) => doubled,
                        Err(_) => self.room_for(0, promote, 0, at_most).map(|()| at_most)?,
                    })
                }
            }
        };
        if palette_room.is_none() {
            self.room_to_promote(slot)?;
        }
        let at = self.full_index(slot);
        let offset = match self.full[at].skin {
            Some((offset, n)) if n == count => offset,
            existing => {
                if let Some((offset, n)) = existing {
                    self.palette_alloc.free(offset, n);
                }
                let offset = loop {
                    if let Some(offset) = self.palette_alloc.alloc(count) {
                        break offset;
                    }
                    // At least `count` more at the end, so the next try fits; checked above.
                    let grown = palette_room.unwrap_or(self.palette_alloc.capacity() + count);
                    self.palette_alloc.grow(grown);
                    self.palette.resize(grown as usize, IDENTITY_ROWS);
                    self.prev_palette.resize(grown as usize, IDENTITY_ROWS);
                };
                self.full[at].skin = Some((offset, count));
                for (i, m) in joints.iter().enumerate() {
                    self.prev_palette[offset as usize + i] = m.to_affine_rows();
                }
                // Every part's record names the palette.
                self.mark_entry(at);
                offset
            }
        };
        let mut bent = false;
        for (i, m) in joints.iter().enumerate() {
            let rows = m.to_affine_rows();
            bent |= self.palette[offset as usize + i] != rows;
            self.palette[offset as usize + i] = rows;
        }
        if bent {
            self.full[at].changed = self.frames;
        }
        self.skinned_now.push(id.index);
        self.palette_dirty = true;
        Ok(())
    }

    /// Ends a frame: what moved this frame gets its previous transform caught up, so the next frame sees no motion unless it moves again.
    pub fn end_frame(&mut self) {
        self.frames += 1;
        let moved = std::mem::take(&mut self.moved_now);
        for index in moved {
            let slot = self.ids[index as usize].0;
            if slot == NO_SLOT {
                continue;
            }
            // Only a full instance moves: `set_transform` leaves none compact.
            let SlotKind::Full(part) = self.slots[slot as usize].kind else {
                continue;
            };
            let instance = &mut self.full[part.at as usize];
            if instance.previous != instance.current {
                instance.previous = instance.current;
                self.mark(slot);
            }
        }
        let skinned = std::mem::take(&mut self.skinned_now);
        for index in skinned {
            let slot = self.ids[index as usize].0;
            if let Some((offset, n)) = self.full_at(slot).and_then(|i| i.skin) {
                let range = offset as usize..(offset + n) as usize;
                self.prev_palette[range.clone()].copy_from_slice(&self.palette[range]);
                self.palette_dirty = true;
            }
        }
    }

    /// The origin GPU positions are measured from.
    pub fn origin(&self) -> WorldPos {
        self.origin
    }

    /// Moves the origin. Every position the scene gives or uploads from now on is measured
    /// from `origin`: instances in the full layout are written again from their `f64`
    /// positions at the next upload, and compact static instances follow their cells' entries,
    /// which are written again: no work per static instance on the CPU or the GPU. Previous transforms
    /// move with the current ones, so the move itself is no motion. The renderer calls this
    /// for the origin its owner set ([`crate::Renderer::set_origin`]) or, with no owner, when
    /// the main camera strays far from the origin.
    pub fn rebase(&mut self, origin: WorldPos) {
        if origin == self.origin {
            return;
        }
        self.origin_revision += 1;
        self.last_rebase = Some(SceneRebase {
            from: self.origin,
            to: origin,
            revision: self.origin_revision,
        });
        self.origin = origin;
        self.cells_dirty = true;
        self.full_moved = true;
    }

    /// Counts moves of the origin. A feature that keeps positions measured from the origin
    /// from one frame to the next (a world-space cache, simulated particles, a probe grid)
    /// compares this with the value it last saw, and on a change moves them by
    /// [`SceneRebase::delta`] or builds them again.
    pub fn origin_revision(&self) -> u64 {
        self.origin_revision
    }

    /// The last move of the origin, if it ever moved.
    pub fn last_rebase(&self) -> Option<SceneRebase> {
        self.last_rebase
    }

    pub fn len(&self) -> u32 {
        self.slots.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    pub fn stats(&self) -> SceneStats {
        self.stats
    }

    /// Changes whenever [`Self::draw_items`]' slots or geometries do: on every spawn, despawn
    /// and [`Self::set_geometry`]. A feature can keep what it derives from them until it moves.
    pub fn draw_revision(&self) -> u64 {
        self.draw_revision
    }

    /// Changes whenever an instance that stays in its slot may draw with another material or in
    /// another bin: on [`Self::set_material`], on a transform that turns an instance inside out
    /// or back, and on a change of a material's flags.
    pub fn material_revision(&self) -> u64 {
        self.material_revision
    }

    /// `(slot, geometry, flags)` for every instance, with [`FLAG_MIRRORED`] as uploaded.
    pub fn draw_items(&self) -> impl Iterator<Item = (u32, GeometryId, u32)> + '_ {
        self.slots.iter().enumerate().map(|(slot, s)| {
            let (geometry, flags) = match s.kind {
                // A compact instance has one positive scale: never mirrored.
                SlotKind::Compact(record) => (record.geometry(), record.flags()),
                SlotKind::Full(part) => {
                    let i = &self.full[part.at as usize];
                    (part.geometry, part.flags | mirrored_flag(&i.current))
                }
            };
            (slot as u32, geometry, flags)
        })
    }

    /// True when the instance's transform mirrors it ([`FLAG_MIRRORED`]).
    pub fn is_mirrored(&self, id: InstanceId) -> Option<bool> {
        let slot = self.slot(id)?;
        Some(
            self.full_at(slot)
                .is_some_and(|i| mirrored_flag(&i.current) != 0),
        )
    }

    /// Material of the instance in `slot`, as [`Self::draw_items`] numbers them.
    pub fn slot_material(&self, slot: u32) -> Option<MaterialId> {
        self.slots
            .get(slot as usize)
            .map(|s| self.kind_material(&s.kind))
    }

    /// The instance in `slot`, as [`Self::draw_items`] numbers them.
    pub fn slot_instance(&self, slot: u32) -> Option<InstanceId> {
        let index = self.slots.get(slot as usize)?.id;
        let (_, generation) = *self.ids.get(index as usize)?;
        Some(InstanceId { index, generation })
    }

    /// The mesh LOD 0 of what `slot` draws. A mesh uploaded in another's place in the pool has
    /// a handle of its own.
    pub fn slot_mesh(&self, slot: u32) -> Option<MeshHandle> {
        let geometry = match self.slots.get(slot as usize)?.kind {
            SlotKind::Compact(record) => record.geometry(),
            SlotKind::Full(part) => part.geometry,
        };
        Some(self.meshes.geometry(geometry)?.lods.first()?.0)
    }

    /// Frames this scene has ended: the clock [`Self::slot_changed`] counts in.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The [`Self::frames`] count when the instance in `slot` last moved, bent its joints or was
    /// spawned: what it draws has kept its place and shape since. Setting the transform or joints
    /// it already has is no change. 0 for a compact static instance, which never moves.
    pub fn slot_changed(&self, slot: u32) -> Option<u64> {
        self.slots.get(slot as usize)?;
        Some(self.full_at(slot).map_or(0, |i| i.changed))
    }

    /// Replaces this frame's translucent draws. They are kept sorted by material; of two for
    /// one material, the first given is kept.
    pub fn set_translucent_draws(&mut self, mut draws: Vec<TranslucentDraw>) {
        draws.sort_by_key(|d| d.material);
        draws.dedup_by_key(|d| d.material);
        self.translucent = draws;
    }

    /// The translucent draws [`Self::set_translucent_draws`] gave, sorted by material.
    pub fn translucent_draws(&self) -> &[TranslucentDraw] {
        &self.translucent
    }

    /// The registered translucent draw for `material`.
    pub fn translucent_draw(&self, material: MaterialId) -> Option<&TranslucentDraw> {
        self.translucent
            .binary_search_by_key(&material, |d| d.material)
            .ok()
            .map(|i| &self.translucent[i])
    }

    /// Sets what forward passes are lit by this frame. Features set it in `prepare`; a later
    /// feature replaces an earlier one's value.
    pub fn set_forward_light(&mut self, light: ForwardLight) {
        self.forward_light = light;
    }

    pub fn forward_light(&self) -> &ForwardLight {
        &self.forward_light
    }

    /// The forward light to change in place, reusing its list (REND-56).
    pub fn forward_light_mut(&mut self) -> &mut ForwardLight {
        &mut self.forward_light
    }

    /// The registered shading models besides the standard one (CHAR-02), which lighting
    /// dispatches on.
    pub fn shading_models(&self) -> &ShadingModelTable {
        &self.shading_models
    }

    /// Replaces the registered shading models. `euc_materials`' registry calls this with the
    /// models it validated; nothing else should. Pipelines that read the table rebuild when its
    /// generation changes.
    pub fn set_shading_models(&mut self, models: Vec<ShadingModelDesc>) {
        self.shading_models.set(models);
    }

    /// [`ForwardLight::BYTES`], `UNIFORM | COPY_DST`; holds [`Self::forward_light`] from this
    /// frame's prepare on.
    pub fn forward_light_buffer(&self) -> Buffer {
        self.forward_light_buffer
    }

    /// What forward passes bind at group 2 bindings 2..=9 when a feature published nothing for
    /// their view: the frame's forward light and a zero, empty or unshadowed stand-in for each
    /// other input (LGT-14). Created with the scene, labelled `renderer.forward.*`.
    pub fn forward_bindings(&self) -> ForwardBindings {
        self.forward_fallbacks
    }

    /// Writes [`Self::forward_light`] to its buffer. The renderer calls it once per frame, after
    /// every feature's `prepare` and before any view is built.
    pub fn upload_forward_light(&self, device: &Device) -> Result<(), RenderError> {
        device.write_buffer(self.forward_light_buffer, 0, &self.forward_light.to_bytes())?;
        Ok(())
    }

    /// Replaces this frame's alpha-tested shadow casters. A material feature sets them in
    /// `prepare`; shadow maps draw those materials' casters with them, at most one per material.
    pub fn set_masked_shadow_draws(&mut self, draws: Vec<MaskedShadowDraw>) {
        self.masked_shadow = draws;
    }

    /// The alpha-tested shadow casters [`Self::set_masked_shadow_draws`] gave.
    pub fn masked_shadow_draws(&self) -> &[MaskedShadowDraw] {
        &self.masked_shadow
    }

    /// Replaces the materials lighting wants card captures of (LGT-43). Lighting sets them in
    /// `prepare` or `build`; the material feature compiles their capture variant and publishes
    /// [`CardCaptureDraw`]s for them from its next `prepare`.
    pub fn request_card_captures(&mut self, materials: std::collections::BTreeSet<MaterialId>) {
        self.card_capture_requests = materials;
    }

    /// The materials [`Self::request_card_captures`] named.
    pub fn card_capture_requests(&self) -> &std::collections::BTreeSet<MaterialId> {
        &self.card_capture_requests
    }

    /// Replaces this frame's card-capture draws. A material feature sets them in `prepare`,
    /// at most one per material, sorted by material.
    pub fn set_card_capture_draws(&mut self, mut draws: Vec<CardCaptureDraw>) {
        draws.sort_by_key(|d| d.material);
        self.card_capture = draws;
    }

    /// The card-capture draws [`Self::set_card_capture_draws`] gave.
    pub fn card_capture_draws(&self) -> &[CardCaptureDraw] {
        &self.card_capture
    }

    /// World bounding sphere of the instance in `slot` (as [`Self::draw_items`] numbers them),
    /// relative to the origin. Lighting culls shadow casters per shadow map with it.
    pub fn slot_bounds(&self, slot: u32) -> Option<(Vec3, f32)> {
        self.unpacked(slot).map(|i| self.sphere(&i))
    }

    /// An instance's place this frame: its position, rotation and scale.
    pub fn pose(&self, id: InstanceId) -> Option<(WorldPos, Quat, Vec3)> {
        let slot = self.slot(id)?;
        let pose = self.unpacked(slot)?.current;
        Some((pose.position, pose.rotation, pose.scale))
    }

    /// World-from-model matrix of an instance this frame, relative to the origin.
    pub fn transform(&self, id: InstanceId) -> Option<Mat4> {
        let slot = self.slot(id)?;
        Some(self.matrix(&self.unpacked(slot)?.current))
    }

    /// World-from-model matrix of an instance at the end of the last frame, relative to the
    /// origin: the previous transform motion vectors are taken from. It equals
    /// [`transform`](Self::transform) for an instance that has not moved this frame, or was
    /// spawned or teleported.
    pub fn previous_transform(&self, id: InstanceId) -> Option<Mat4> {
        let slot = self.slot(id)?;
        match self.full_at(slot) {
            Some(instance) => Some(self.matrix(&instance.previous)),
            // A compact static instance never moves.
            None => Some(self.matrix(&self.unpacked(slot)?.current)),
        }
    }

    /// World bounding sphere of an instance, relative to the origin.
    pub fn bounds(&self, id: InstanceId) -> Option<(Vec3, f32)> {
        let slot = self.slot(id)?;
        Some(self.sphere(&self.unpacked(slot)?))
    }

    /// Writes everything that changed since the last upload.
    pub fn upload(&mut self, device: &Device) -> Result<SceneStats, RenderError> {
        self.meshes.sync(device)?;
        let mut stats = SceneStats {
            instances: self.len(),
            ..SceneStats::default()
        };
        // Room for every table, grown in powers of two while that fits the data limit; a table
        // that outgrew its room lays the instance data out again. Every spawn and palette
        // checked that this fits ([`Self::room_for`]).
        let counts = self.plan(self.in_use())?;
        if counts != self.tables.counts {
            self.lay_out(device, DataTables::new(counts), &mut stats)?;
            self.capacity = counts.records;
        }
        if self.materials_dirty {
            if self.materials.len() as u32 > self.material_capacity {
                self.material_capacity = (self.materials.len() as u32).next_power_of_two();
                device.destroy_buffer(self.material_buffer);
                self.material_buffer = storage(
                    device,
                    "renderer.scene.materials",
                    self.material_capacity as u64 * MATERIAL_STRIDE,
                )?;
                self.epoch += 1;
            }
            let bytes: Vec<u8> = self
                .materials
                .iter()
                .zip(&self.material_flags)
                .zip(&self.material_fog)
                .zip(&self.material_weather)
                .flat_map(|(((m, flags), fog), weather)| {
                    let flags = flags & !MATERIAL_WEATHER_BITS | weather.bits();
                    let mut entry = m.to_bytes();
                    entry[28..32].copy_from_slice(&(1.0 - fog).to_le_bytes());
                    entry[40..44].copy_from_slice(&flags.to_le_bytes());
                    entry
                })
                .collect();
            device.write_buffer(self.material_buffer, 0, &bytes)?;
            stats.uploaded_bytes += bytes.len() as u64;
            self.uploaded_flags.clone_from(&self.material_flags);
            self.materials_dirty = false;
        }
        if self.palette_dirty {
            let rows = |p: &[[f32; 12]]| -> Vec<u8> {
                p.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
            };
            let (palette, prev_palette) = (self.tables.palette, self.tables.prev_palette);
            device.write_buffer(self.data, entry_bytes(palette), &rows(&self.palette))?;
            device.write_buffer(
                self.data,
                entry_bytes(prev_palette),
                &rows(&self.prev_palette),
            )?;
            stats.uploaded_bytes += self.palette.len() as u64 * 96;
            self.palette_dirty = false;
        }
        if self.cells_dirty {
            self.write_cells(device, &mut stats)?;
        }
        let mut slots = std::mem::take(&mut self.dirty_slots);
        slots.sort_unstable();
        slots.dedup();
        // Every changed slot's record, then the data of the full instances among them, each in
        // coalesced ranges: of slots, and of indices in `full`.
        let mut full: Vec<u32> = slots
            .iter()
            .filter_map(|&slot| match self.slots[slot as usize].kind {
                SlotKind::Full(part) => Some(part.at),
                SlotKind::Compact(_) => None,
            })
            .collect();
        full.sort_unstable();
        // A model's parts share one entry.
        full.dedup();
        for (start, end) in coalesce(&slots) {
            self.write_records(device, start, end, &mut stats)?;
        }
        if std::mem::take(&mut self.full_moved) {
            // The origin moved: every full instance's data in one range, which covers the
            // changed ones too.
            if !self.full.is_empty() {
                self.write_full(device, 0, self.full.len() as u32, &mut stats)?;
            }
        } else {
            for (start, end) in coalesce(&full) {
                self.write_full(device, start, end, &mut stats)?;
            }
        }
        for slot in slots {
            if let Some(flag) = self.dirty.get_mut(slot as usize) {
                *flag = false;
            }
        }
        stats.capacity = self.capacity;
        stats.compact_instances = self.compact_count;
        stats.static_cells = self.live_cells;
        self.stats = stats;
        Ok(stats)
    }

    /// Writes the cell table: where each static cell's frame is from the origin, and its steps.
    fn write_cells(&mut self, device: &Device, stats: &mut SceneStats) -> Result<(), RenderError> {
        let origin = self.origin;
        let cells = &self.cells;
        let bytes = cells.len() as u64 * STATIC_CELL_STRIDE;
        if bytes > 0 {
            device.write_buffer_with(self.data, entry_bytes(self.tables.cells), bytes, |out| {
                let rows = out.as_chunks_mut::<{ STATIC_CELL_STRIDE as usize }>().0;
                for (slot, entry) in cells.iter().zip(rows) {
                    let values = slot
                        .cell
                        .as_ref()
                        .map_or([0.0; 8], |c| cell_entry(&c.frame, origin));
                    for (b, v) in entry.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                        b.copy_from_slice(&v.to_le_bytes());
                    }
                }
            })?;
            stats.uploaded_bytes += bytes;
        }
        self.cells_dirty = false;
        Ok(())
    }

    /// Writes the records of slots `start..end`: a compact instance's own, or a full instance's
    /// ([`full_record`]).
    fn write_records(
        &self,
        device: &Device,
        start: u32,
        end: u32,
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        let slots = &self.slots[start as usize..end as usize];
        let stride = STATIC_INSTANCE_BYTES;
        let bytes = (end - start) as u64 * stride;
        let at = entry_bytes(1) + start as u64 * stride;
        device.write_buffer_with(self.data, at, bytes, |out| {
            let rows = out.as_chunks_mut::<{ STATIC_INSTANCE_BYTES as usize }>().0;
            for (slot, row) in slots.iter().zip(rows) {
                let record = match slot.kind {
                    SlotKind::Compact(record) => record,
                    SlotKind::Full(part) => full_record(&part, &self.full[part.at as usize]),
                };
                record.write(row);
            }
        })?;
        stats.uploaded_slots += end - start;
        stats.upload_ranges += 1;
        stats.uploaded_bytes += bytes;
        Ok(())
    }

    /// Writes the data of the full instances `start..end` (indices in `full`): transform,
    /// previous transform, bounds and overrides.
    fn write_full(
        &self,
        device: &Device,
        start: u32,
        end: u32,
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        let instances = &self.full[start as usize..end as usize];
        let stride = FULL_INSTANCE_BYTES;
        let bytes = (end - start) as u64 * stride;
        let at = entry_bytes(self.tables.full) + start as u64 * stride;
        device.write_buffer_with(self.data, at, bytes, |out| {
            let rows = out.as_chunks_mut::<{ FULL_INSTANCE_BYTES as usize }>().0;
            for (instance, row) in instances.iter().zip(rows) {
                let mut values = [0.0f32; (FULL_INSTANCE_BYTES / 4) as usize];
                values[0..12].copy_from_slice(&self.matrix(&instance.current).to_affine_rows());
                values[12..24].copy_from_slice(&self.matrix(&instance.previous).to_affine_rows());
                let (c, r) = self.sphere(&self.unpack_entry(instance));
                values[24..28].copy_from_slice(&[c.x, c.y, c.z, r]);
                values[28..32].copy_from_slice(&instance.overrides.tint);
                values[32..35].copy_from_slice(&instance.overrides.emissive);
                for (b, v) in row.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                    b.copy_from_slice(&v.to_le_bytes());
                }
            }
        })?;
        stats.upload_ranges += 1;
        stats.uploaded_bytes += bytes;
        stats.uploaded_transforms += end - start;
        Ok(())
    }

    /// The full instance in `slot`, if the slot holds one.
    fn full_at(&self, slot: u32) -> Option<&Instance> {
        match self.slots.get(slot as usize)?.kind {
            SlotKind::Full(part) => self.full.get(part.at as usize),
            SlotKind::Compact(_) => None,
        }
    }

    /// Index in `full` of the instance in `slot`, moving a compact one to the full layout
    /// first: what a change a record cannot hold does.
    fn full_index(&mut self, slot: u32) -> usize {
        let entry = self.slots[slot as usize];
        match entry.kind {
            SlotKind::Full(part) => part.at as usize,
            SlotKind::Compact(record) => {
                let cell = record.cell();
                let desc = self.cells[cell as usize]
                    .cell
                    .as_ref()
                    .map(|c| record.desc(&c.frame))
                    .unwrap_or_else(|| InstanceDesc::new(record.geometry(), self.origin));
                let pose = Pose {
                    position: desc.position,
                    rotation: desc.rotation,
                    scale: desc.scale,
                };
                self.full.push(Instance::new(slot, cell, pose, self.frames));
                let at = self.full.len() - 1;
                self.slots[slot as usize].kind = SlotKind::Full(Part {
                    at: at as u32,
                    geometry: desc.geometry,
                    material: desc.material,
                    flags: desc.flags,
                });
                self.compact_count -= 1;
                self.mark(slot);
                at
            }
        }
    }

    fn full_mut(&mut self, slot: u32) -> &mut Instance {
        let at = self.full_index(slot);
        &mut self.full[at]
    }

    /// The part in `slot`, moving a compact instance to the full layout first.
    fn part_mut(&mut self, slot: u32) -> &mut Part {
        self.full_index(slot);
        match &mut self.slots[slot as usize].kind {
            SlotKind::Full(part) => part,
            SlotKind::Compact(_) => unreachable!("full_index leaves the slot full"),
        }
    }

    /// Marks every slot drawn from entry `at`: what a change to their records needs.
    fn mark_entry(&mut self, at: usize) {
        for k in 0..=self.full[at].more.len() {
            let entry = &self.full[at];
            let slot = if k == 0 {
                entry.slot
            } else {
                entry.more[k - 1]
            };
            self.mark(slot);
        }
    }

    fn kind_material(&self, kind: &SlotKind) -> MaterialId {
        match kind {
            SlotKind::Compact(record) => record.material(),
            SlotKind::Full(part) => part.material,
        }
    }

    fn geometry_sphere(&self, geometry: GeometryId) -> (Vec3, f32) {
        self.meshes
            .geometry(geometry)
            .map_or((Vec3::ZERO, 0.0), |g| g.sphere)
    }

    /// An entry with nothing packed: its pose, and a sphere around every slot drawn from it.
    fn unpack_entry(&self, entry: &Instance) -> Unpacked {
        let part_sphere = |slot: u32| match self.slots[slot as usize].kind {
            SlotKind::Full(part) => self.geometry_sphere(part.geometry),
            SlotKind::Compact(record) => self.geometry_sphere(record.geometry()),
        };
        let sphere = entry.more.iter().fold(part_sphere(entry.slot), |s, &m| {
            sphere_union(s, part_sphere(m))
        });
        Unpacked {
            current: entry.current,
            sphere,
        }
    }

    /// The instance in `slot` with nothing packed. A compact instance's position comes from
    /// its record and its cell's frame in `f64`.
    fn unpacked(&self, slot: u32) -> Option<Unpacked> {
        Some(match self.slots.get(slot as usize)?.kind {
            SlotKind::Full(part) => self.unpack_entry(&self.full[part.at as usize]),
            SlotKind::Compact(record) => {
                let frame = self.cells[record.cell() as usize].cell.as_ref()?.frame;
                let pose = Pose {
                    position: record.position(&frame),
                    rotation: record.rotation(),
                    scale: crate::static_instance::uniform(record.scale()),
                };
                Unpacked {
                    current: pose,
                    sphere: self.geometry_sphere(record.geometry()),
                }
            }
        })
    }

    /// The scene bind group (group 1), rebuilt when a buffer was replaced.
    pub fn bind_group(&mut self, device: &Device) -> Result<BindGroup, RenderError> {
        let epoch = (self.epoch, self.meshes.epoch);
        if let (Some(group), Some(bound)) = (self.bind_group, self.bound)
            && bound == epoch
        {
            return Ok(group);
        }
        if let Some(old) = self.bind_group.take() {
            device.destroy_bind_group(old);
        }
        // A device that cannot bind the scene gets an empty group on the empty layout: 2D
        // features never set it, and a 3D pipeline on such a device fails when it is made.
        let buffers = if Self::bindable(device) {
            vec![
                self.data,
                self.material_buffer,
                self.meshes.geometry_table(),
            ]
        } else {
            Vec::new()
        };
        let group = device.create_bind_group(&BindGroupDesc::sequential(
            "renderer.scene",
            self.layout,
            buffers.into_iter().map(BindingResource::buffer).collect(),
        ))?;
        self.bind_group = Some(group);
        self.bound = Some(epoch);
        Ok(group)
    }

    /// Layout of [`Self::bind_group`].
    pub fn layout(&self) -> BindGroupLayout {
        self.layout
    }

    /// Group 1's binding 0, the packed instance data. Shaders read it only through
    /// `SCENE_WGSL`'s accessors; [`Self::read_instances`] reads what those give.
    pub fn instance_data(&self) -> Buffer {
        self.data
    }

    /// The room each table of [`Self::instance_data`] has.
    pub fn table_bytes(&self) -> SceneTableBytes {
        self.tables.table_bytes()
    }

    /// Lays the instance data out as `tables` says, in a new buffer (REND-49): every table of the
    /// old buffer is copied on the GPU to its new offset, and only the header is written from the
    /// CPU. What changed since the last upload is still dirty and is written after the copy, at
    /// this upload: a grown table's new entries, a grown palette.
    ///
    /// Tables only grow ([`plan_tables`]), so each old table fits its new room. The copy is
    /// submitted before anything is written to the new buffer, and a submit runs the uploads
    /// pending before it first, so the writes that follow land after the copy. The old buffer
    /// goes once the copy is submitted (`destroy_buffer` waits for submitted work), and only once
    /// the new one exists, so a failed layout leaves the scene drawing as it was.
    fn lay_out(
        &mut self,
        device: &Device,
        tables: DataTables,
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        let data = storage(device, "renderer.scene.data", tables.bytes())?;
        let old = self.tables;
        let spans = old.spans().into_iter().zip(tables.spans());
        let copies: Vec<(u64, u64, u64)> = spans
            .filter(|((_, len), _)| *len > 0)
            .map(|((from, len), (to, _))| (entry_bytes(from), entry_bytes(to), entry_bytes(len)))
            .collect();
        let source = self.data;
        device.submit_with("renderer.scene.lay_out", |encoder| {
            for &(from, to, len) in &copies {
                encoder.copy_buffer(source, from, data, to, len);
            }
        });
        stats.copied_bytes += copies.iter().map(|&(_, _, len)| len).sum::<u64>();
        device.destroy_buffer(std::mem::replace(&mut self.data, data));
        self.tables = tables;
        let header = tables.header();
        device.write_buffer(self.data, 0, &header)?;
        stats.uploaded_bytes += header.len() as u64;
        self.epoch += 1;
        Ok(())
    }

    /// What each table holds now: the room the next upload needs.
    fn in_use(&self) -> TableCounts {
        TableCounts {
            records: self.len().max(1),
            full: (self.full.len() as u32).max(1),
            cells: self.cells.len() as u32,
            joints: self.palette_alloc.capacity(),
        }
    }

    /// The room the instance data takes to hold `need` ([`plan_tables`]).
    fn plan(&self, need: TableCounts) -> Result<TableCounts, RenderError> {
        plan_tables(
            self.tables.counts,
            need,
            self.max_instances,
            self.data_limit,
        )
    }

    /// Fails with [`RenderError::SceneTooLarge`] when the instance data could not hold what the
    /// scene has now plus `slots` slots, `full` full instances, `cells` static cells and joints
    /// for a palette of `joints` in all: checked before anything changes, so a refused spawn
    /// leaves the scene drawing as it was.
    fn room_for(&self, slots: u32, full: u32, cells: u32, joints: u32) -> Result<(), RenderError> {
        let now = self.in_use();
        self.plan(TableCounts {
            records: (self.len() + slots).max(1),
            full: (self.full.len() as u32 + full).max(1),
            cells: now.cells + cells,
            joints: now.joints.max(joints),
        })
        .map(drop)
    }

    /// [`Self::room_for`] the full instance a compact one in `slot` becomes when it moves to the
    /// full layout ([`Self::full_index`]); nothing for a full one.
    fn room_to_promote(&self, slot: u32) -> Result<(), RenderError> {
        match self.slots[slot as usize].kind {
            SlotKind::Compact(_) => self.room_for(0, 1, 0, 0),
            SlotKind::Full(_) => Ok(()),
        }
    }

    fn slot_or_err(&self, id: InstanceId) -> Result<u32, RenderError> {
        self.slot(id)
            .ok_or_else(|| RenderError::UnknownHandle(format!("instance {id:?}")))
    }

    fn mark(&mut self, slot: u32) {
        if let Some(flag) = self.dirty.get_mut(slot as usize)
            && !*flag
        {
            *flag = true;
            self.dirty_slots.push(slot);
        }
    }

    fn matrix(&self, pose: &Pose) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            pose.scale,
            pose.rotation,
            pose.position.relative_to(self.origin),
        )
    }

    fn sphere(&self, instance: &Unpacked) -> (Vec3, f32) {
        let (center, radius) = instance.sphere;
        let m = self.matrix(&instance.current);
        let s = instance.current.scale;
        let scale = s.x.abs().max(s.y.abs()).max(s.z.abs());
        (m.transform_point(center), radius * scale)
    }
}

/// The group 1 layout the scene binds (REND-48): [`SCENE_STORAGE_BUFFERS`] read-only storage
/// buffers, visible to every stage. A device that cannot bind it ([`GpuScene::bindable`]) gets
/// an empty layout instead.
pub fn scene_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.scene",
        (0..SCENE_STORAGE_BUFFERS)
            .map(|b| BindGroupLayoutEntry::new(b, ShaderStages::ALL, BindingType::STORAGE_READ))
            .collect(),
    )
}

/// Bytes the packed instance data keeps for each of its tables ([`GpuScene::table_bytes`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneTableBytes {
    pub header: u64,
    pub records: u64,
    pub full: u64,
    pub cells: u64,
    /// Both palettes.
    pub palettes: u64,
}

impl SceneTableBytes {
    pub fn total(&self) -> u64 {
        self.header + self.records + self.full + self.cells + self.palettes
    }
}

impl std::fmt::Display for SceneTableBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "header {}, records {}, full instances {}, static cells {}, palettes {}",
            self.header, self.records, self.full, self.cells, self.palettes
        )
    }
}

/// How many of each table's items the packed instance data has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TableCounts {
    /// Slots.
    records: u32,
    /// Full instances.
    full: u32,
    /// Static cells.
    cells: u32,
    /// Joints, in each palette.
    joints: u32,
}

impl TableCounts {
    /// The bytes each table takes, counted in `u64` so a count too large to lay out still
    /// measures.
    fn table_bytes(&self) -> SceneTableBytes {
        SceneTableBytes {
            header: DATA_ENTRY,
            records: u64::from(self.records) * STATIC_INSTANCE_BYTES,
            full: u64::from(self.full) * FULL_INSTANCE_BYTES,
            cells: u64::from(self.cells) * STATIC_CELL_STRIDE,
            palettes: u64::from(self.joints) * 2 * u64::from(JOINT_ENTRIES) * DATA_ENTRY,
        }
    }
}

/// The room the packed instance data needs to hold `need`, from the room `have` it has (REND-48):
/// every table that outgrew its room grows to the next power of two (slots and full instances
/// at most `max_instances`' power of two), or, when that would not fit `limit` bytes, to exactly
/// what it needs, so growth stops at what fits rather than doubling past it. Joints grow to
/// exactly `need.joints`: the palette allocator already rounds. Fails with
/// [`RenderError::SceneTooLarge`] when even exactly `need` does not fit.
fn plan_tables(
    have: TableCounts,
    need: TableCounts,
    max_instances: u32,
    limit: u64,
) -> Result<TableCounts, RenderError> {
    let cap = max_instances
        .max(1)
        .checked_next_power_of_two()
        .unwrap_or(u32::MAX);
    let grow = |have: u32, need: u32, cap: u32| {
        if need > have {
            need.checked_next_power_of_two()
                .unwrap_or(need)
                .min(cap)
                .max(need)
        } else {
            have
        }
    };
    let exact = TableCounts {
        records: have.records.max(need.records),
        full: have.full.max(need.full),
        cells: have.cells.max(need.cells),
        joints: have.joints.max(need.joints),
    };
    let doubled = TableCounts {
        records: grow(have.records, need.records, cap),
        full: grow(have.full, need.full, cap),
        cells: grow(have.cells, need.cells, u32::MAX),
        joints: exact.joints,
    };
    [doubled, exact]
        .into_iter()
        .find(|plan| plan.table_bytes().total() <= limit)
        .ok_or(RenderError::SceneTooLarge {
            tables: exact.table_bytes(),
            limit,
        })
}

/// Where each table of the packed instance data starts, in entries of [`DATA_ENTRY`] bytes. The
/// records start at entry 1, after the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DataTables {
    counts: TableCounts,
    full: u32,
    cells: u32,
    palette: u32,
    prev_palette: u32,
    entries: u32,
}

impl DataTables {
    /// Room for `counts`, which must fit [`GpuScene`]'s data limit ([`plan_tables`]), itself
    /// at most `u32::MAX` entries.
    fn new(counts: TableCounts) -> Self {
        let full_at = 1 + counts.records * (STATIC_INSTANCE_BYTES / DATA_ENTRY) as u32;
        let cells_at = full_at + counts.full * (FULL_INSTANCE_BYTES / DATA_ENTRY) as u32;
        let palette = cells_at + counts.cells * (STATIC_CELL_STRIDE / DATA_ENTRY) as u32;
        let prev_palette = palette + counts.joints * JOINT_ENTRIES;
        Self {
            counts,
            full: full_at,
            cells: cells_at,
            palette,
            prev_palette,
            entries: prev_palette + counts.joints * JOINT_ENTRIES,
        }
    }

    fn bytes(&self) -> u64 {
        entry_bytes(self.entries)
    }

    /// Each table's first entry and its room in entries, in the buffer's order: records, full
    /// instances, cells, palette, previous palette.
    fn spans(&self) -> [(u32, u32); 5] {
        [
            (1, self.full - 1),
            (self.full, self.cells - self.full),
            (self.cells, self.palette - self.cells),
            (self.palette, self.prev_palette - self.palette),
            (self.prev_palette, self.entries - self.prev_palette),
        ]
    }

    /// The header the shaders read: where the full instances, the cells and the two palettes
    /// start.
    fn header(&self) -> [u8; DATA_ENTRY as usize] {
        let mut out = [0; DATA_ENTRY as usize];
        let words = [self.full, self.cells, self.palette, self.prev_palette];
        for (b, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            b.copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    fn table_bytes(&self) -> SceneTableBytes {
        self.counts.table_bytes()
    }
}

fn entry_bytes(entries: u32) -> u64 {
    u64::from(entries) * DATA_ENTRY
}

/// The record of a slot that holds `part`, drawn from entry `i` of the full layout: the entry's
/// index in `full` and palette offset, the part's flags (with the entry's [`FLAG_MIRRORED`]),
/// and its geometry and material where a compact record keeps them; [`NO_CELL`] in the cell bits
/// says it is not compact. A model's parts name the same entry (REND-38).
fn full_record(part: &Part, i: &Instance) -> StaticInstance {
    StaticInstance([
        part.at,
        i.skin.map_or(NO_SKIN, |(offset, _)| offset),
        part.flags | mirrored_flag(&i.current),
        0,
        part.geometry.0,
        part.material.0,
        NO_CELL,
        0,
    ])
}

/// The smallest sphere around spheres `a` and `b`. Either one when it holds the other, so a
/// single part's sphere is its geometry's, bit for bit.
fn sphere_union(a: (Vec3, f32), b: (Vec3, f32)) -> (Vec3, f32) {
    let d = (b.0 - a.0).length();
    if d + b.1 <= a.1 {
        return a;
    }
    if d + a.1 <= b.1 {
        return b;
    }
    let r = (d + a.1 + b.1) * 0.5;
    (a.0 + (b.0 - a.0) * ((r - a.1) / d), r)
}

/// Sorted, deduplicated values as half-open ranges, joining values closer than
/// [`COALESCE_GAP`].
fn coalesce(values: &[u32]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &v in values {
        match out.last_mut() {
            Some((_, end)) if v < *end + COALESCE_GAP => *end = v + 1,
            _ => out.push((v, v + 1)),
        }
    }
    out
}

const IDENTITY_ROWS: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// [`FLAG_MIRRORED`] when the pose's determinant is negative. Rotations keep the sign, so it is
/// the sign of the scale's product.
fn mirrored_flag(pose: &Pose) -> u32 {
    let s = pose.scale;
    if s.x * s.y * s.z < 0.0 {
        FLAG_MIRRORED
    } else {
        0
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::MeshData;
    use euc_math::DVec3;

    #[test]
    fn decal_flags_are_distinct_bits() {
        assert_eq!(FLAG_NO_DECALS & (FLAG_CAST_SHADOW | FLAG_HIDDEN), 0);
        let taken = MATERIAL_FLAG_FEATURE_DRAWN | MATERIAL_FLAG_RESOLVED | MATERIAL_FLAG_TWO_SIDED;
        assert_eq!(
            (MATERIAL_FLAG_NO_DECALS | MATERIAL_FLAG_NO_DECAL_NORMALS) & taken,
            0
        );
        assert_eq!(MATERIAL_FLAG_NO_DECALS & MATERIAL_FLAG_NO_DECAL_NORMALS, 0);
    }

    #[test]
    fn scene_wgsl_flags_match_the_rust_constants() {
        let constant = |name: &str| -> u32 {
            let prefix = format!("const {name}: u32 = ");
            let line = crate::shaders::SCENE_WGSL
                .lines()
                .chain(crate::shaders::USER_FLAGS_WGSL.lines())
                .find_map(|l| l.trim().strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("{name} is not in the WGSL"));
            line.trim_end_matches("u;").parse().unwrap()
        };
        assert_eq!(
            constant("MATERIAL_FEATURE_DRAWN"),
            MATERIAL_FLAG_FEATURE_DRAWN
        );
        assert_eq!(constant("MATERIAL_RESOLVED"), MATERIAL_FLAG_RESOLVED);
        assert_eq!(constant("MATERIAL_TWO_SIDED"), MATERIAL_FLAG_TWO_SIDED);
        assert_eq!(constant("MATERIAL_NO_DECALS"), MATERIAL_FLAG_NO_DECALS);
        assert_eq!(
            constant("MATERIAL_NO_DECAL_NORMALS"),
            MATERIAL_FLAG_NO_DECAL_NORMALS
        );
        assert_eq!(constant("INSTANCE_NO_DECALS"), FLAG_NO_DECALS);
        assert_eq!(constant("INSTANCE_MIRRORED"), FLAG_MIRRORED);
        assert_eq!(constant("MATERIAL_TRANSLUCENT"), MATERIAL_FLAG_TRANSLUCENT);
        assert_eq!(constant("INSTANCE_USER_0"), FLAG_USER_0);
        assert_eq!(constant("INSTANCE_USER_1"), FLAG_USER_1);
        assert_eq!(constant("INSTANCE_USER_2"), FLAG_USER_2);
    }

    #[test]
    fn the_games_flags_are_the_engines_nowhere_and_leave_its_own_alone() {
        let engine = FLAG_CAST_SHADOW
            | FLAG_HIDDEN
            | FLAG_NO_DECALS
            | FLAG_MIRRORED
            | crate::FLAG_NEAR_FADE
            | crate::FLAG_SIGHT_FADE
            | MATERIAL_FLAG_FEATURE_DRAWN
            | MATERIAL_FLAG_RESOLVED
            | MATERIAL_FLAG_TWO_SIDED
            | MATERIAL_FLAG_NO_DECALS
            | MATERIAL_FLAG_NO_DECAL_NORMALS
            | MATERIAL_FLAG_TRANSLUCENT;
        assert_eq!(FLAG_USER_ALL & engine, 0);
        // They fit a static instance's packed record, so setting one never costs a full one.
        assert_eq!(FLAG_USER_ALL & !crate::static_instance::STATIC_FLAG_MASK, 0);

        let Some((_device, mut scene, geometry)) = scene() else {
            return;
        };
        let a = scene.spawn(InstanceDesc::new(geometry, at(0.0))).unwrap();
        scene.set_user_flags(a, FLAG_USER_1 | FLAG_HIDDEN).unwrap();
        assert_eq!(scene.flags(a), Some(FLAG_CAST_SHADOW | FLAG_USER_1));
        scene.set_user_flags(a, 0).unwrap();
        assert_eq!(scene.flags(a), Some(FLAG_CAST_SHADOW));
        let m = scene.add_material(MaterialParams::default());
        scene
            .set_material_flags(m, MATERIAL_FLAG_TWO_SIDED)
            .unwrap();
        scene
            .set_material_user_flags(m, FLAG_USER_2 | MATERIAL_FLAG_TRANSLUCENT)
            .unwrap();
        assert_eq!(
            scene.material_flags(m),
            MATERIAL_FLAG_TWO_SIDED | FLAG_USER_2
        );
        assert!(scene.set_material_user_flags(MaterialId(99), 0).is_err());
    }

    #[test]
    fn the_translucent_flag_is_its_own_bit() {
        let others = [
            MATERIAL_FLAG_FEATURE_DRAWN,
            MATERIAL_FLAG_RESOLVED,
            MATERIAL_FLAG_TWO_SIDED,
            MATERIAL_FLAG_NO_DECALS,
            MATERIAL_FLAG_NO_DECAL_NORMALS,
        ];
        assert!(MATERIAL_FLAG_TRANSLUCENT.is_power_of_two());
        assert!(others.iter().all(|f| f & MATERIAL_FLAG_TRANSLUCENT == 0));
    }

    #[test]
    fn uploaded_material_flags_change_only_at_upload() {
        let Some((device, mut scene, _)) = scene() else {
            return;
        };
        let m = scene.add_material(MaterialParams::default());
        scene.upload(&device).unwrap();
        assert_eq!(scene.uploaded_material_flags(m), 0);
        scene
            .set_material_flags(m, MATERIAL_FLAG_TRANSLUCENT)
            .unwrap();
        assert_eq!(scene.material_flags(m), MATERIAL_FLAG_TRANSLUCENT);
        assert_eq!(scene.uploaded_material_flags(m), 0);
        scene.upload(&device).unwrap();
        assert_eq!(scene.uploaded_material_flags(m), MATERIAL_FLAG_TRANSLUCENT);
        assert_eq!(scene.uploaded_material_flags(MaterialId(99)), 0);
    }

    #[test]
    fn translucent_draws_are_found_by_material_and_keep_the_first() {
        let Some((device, mut scene, _)) = scene() else {
            return;
        };
        let shaders = euc_rhi::ShaderLibrary::new();
        let view = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.view",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::ALL,
                    BindingType::UniformBuffer,
                )],
            ))
            .unwrap();
        let pipelines =
            crate::ScenePipelines::new(&device, &shaders, view, scene.layout()).unwrap();
        let group = scene.bind_group(&device).unwrap();
        let draw = |material: u32, pipelines: BinPipelines| TranslucentDraw {
            material: MaterialId(material),
            bind_group: group,
            pipelines,
            back_faces: None,
        };
        scene.set_translucent_draws(vec![
            draw(7, pipelines.gbuffer),
            draw(2, pipelines.depth),
            draw(7, pipelines.overdraw),
            draw(4, pipelines.shadow),
        ]);
        let materials: Vec<u32> = scene
            .translucent_draws()
            .iter()
            .map(|d| d.material.0)
            .collect();
        assert_eq!(materials, [2, 4, 7]);
        assert_eq!(
            scene.translucent_draw(MaterialId(7)).map(|d| d.pipelines),
            Some(pipelines.gbuffer)
        );
        assert_eq!(
            scene.translucent_draw(MaterialId(2)).map(|d| d.pipelines),
            Some(pipelines.depth)
        );
        assert!(scene.translucent_draw(MaterialId(3)).is_none());
    }

    #[test]
    fn slot_instance_names_the_instance_in_each_slot() {
        let Some((_device, mut scene, geometry)) = scene() else {
            return;
        };
        let a = scene.spawn(InstanceDesc::new(geometry, at(0.0))).unwrap();
        let b = scene.spawn(InstanceDesc::new(geometry, at(1.0))).unwrap();
        assert!(a < b);
        scene.despawn(a);
        // b moved into slot 0.
        assert_eq!(scene.slot_instance(0), Some(b));
        assert_eq!(scene.slot_instance(1), None);
    }

    #[test]
    fn mirrored_flag_follows_the_determinant() {
        let Some((_device, mut scene, geometry)) = scene() else {
            return;
        };
        assert_eq!(
            FLAG_MIRRORED & (FLAG_CAST_SHADOW | FLAG_HIDDEN | FLAG_NO_DECALS),
            0
        );
        let mut desc = InstanceDesc::new(geometry, at(0.0));
        desc.scale = Vec3::new(-1.0, 1.0, 1.0);
        let a = scene.spawn(desc).unwrap();
        assert_eq!(scene.is_mirrored(a), Some(true));
        // Users cannot set or clear the bit; it comes from the transform.
        assert_eq!(scene.flags(a), Some(FLAG_CAST_SHADOW));
        scene.set_flags(a, FLAG_MIRRORED).unwrap();
        assert_eq!(
            (scene.flags(a), scene.is_mirrored(a)),
            (Some(0), Some(true))
        );
        let items: Vec<u32> = scene.draw_items().map(|(_, _, flags)| flags).collect();
        assert_eq!(items, [FLAG_MIRRORED]);
        // Two negative axes cancel; a rotation never mirrors.
        for (scale, mirrored) in [
            (Vec3::new(-1.0, -1.0, 1.0), false),
            (Vec3::new(-1.0, -2.0, -0.5), true),
            (Vec3::new(1.0, 1.0, 1.0), false),
        ] {
            let rotation = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 2.0);
            scene.set_transform(a, at(1.0), rotation, scale).unwrap();
            assert_eq!(scene.is_mirrored(a), Some(mirrored), "{scale:?}");
        }
        let mut desc = InstanceDesc::new(geometry, at(0.0));
        desc.flags = FLAG_MIRRORED;
        let b = scene.spawn(desc).unwrap();
        assert_eq!(
            (scene.flags(b), scene.is_mirrored(b)),
            (Some(0), Some(false))
        );
    }

    fn scene() -> Option<(Device, GpuScene, GeometryId)> {
        let device = Device::headless_for_test()?;
        let mut scene = GpuScene::new(&device, 4096).ok()?;
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .ok()?;
        let geometry = scene.meshes_mut().single(mesh).ok()?;
        Some((device, scene, geometry))
    }

    fn at(x: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, 0.0))
    }

    /// What the accessors give `slot` (REND-32).
    fn read(device: &Device, scene: &mut GpuScene, slot: usize) -> crate::GpuInstance {
        scene.read_instances(device).unwrap()[slot]
    }

    #[test]
    fn forward_bindings_are_the_fallbacks() {
        let Some((device, scene, _)) = scene() else {
            return;
        };
        let b = scene.forward_bindings();
        assert_eq!(b.light, scene.forward_light_buffer());
        for (buffer, size) in [
            (b.view_light, 464),
            (b.lights, 64),
            (b.froxel_grid, 8),
            (b.froxel_lights, 4),
            (b.probes, 144),
        ] {
            assert_eq!(device.buffer_desc(buffer).map(|d| d.size), Some(size));
            let bytes = device.read_buffer(buffer, 0, size).unwrap();
            assert!(
                bytes.iter().all(|&x| x == 0),
                "{size}-byte fallback is not zero"
            );
        }
        let texture = device.view_texture(b.cascades).unwrap();
        let desc = device.texture_desc(texture).unwrap();
        assert_eq!(
            (desc.extent, desc.array_layers, desc.format),
            ([1, 1, 1], 1, euc_rhi::Format::Depth32Float)
        );
        // The sun occlusion map (ENV-26): one texel of 1, nothing occluded.
        let desc = device.texture_desc(b.sun_occlusion).unwrap();
        assert_eq!(
            (desc.extent, desc.format),
            ([1, 1, 1], euc_rhi::Format::R32Float)
        );
        // The fog part (ENV-19): a zero grid, no fog, and a volume that lets all through.
        let bytes = device.read_buffer(b.fog, 0, 32).unwrap();
        assert!(
            bytes.iter().all(|&x| x == 0),
            "the fog fallback is not zero"
        );
        let desc = device.texture_desc(b.fog_volume).unwrap();
        assert_eq!(
            (desc.extent, desc.dimension, desc.format),
            (
                [1, 1, 1],
                euc_rhi::TextureDimension::D3,
                euc_rhi::Format::Rgba16Float
            )
        );
        assert_eq!(
            device
                .read_texture(b.fog_volume, 0, 0)
                .unwrap()
                .to_f32()
                .unwrap(),
            [[0.0, 0.0, 0.0, 1.0]]
        );
        assert_eq!(device.validation_error_count(), 0);
    }

    #[test]
    fn uploads_only_changed_instances_in_coalesced_ranges() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        let ids: Vec<InstanceId> = (0..100)
            .map(|i| {
                scene
                    .spawn(InstanceDesc::new(geometry, at(i as f64)))
                    .unwrap()
            })
            .collect();
        let stats = scene.upload(&device).unwrap();
        // One range of records, one of full instances.
        assert_eq!((stats.uploaded_slots, stats.upload_ranges), (100, 2));
        // Nothing changed: nothing written.
        scene.end_frame();
        assert_eq!(scene.upload(&device).unwrap().uploaded_slots, 0);
        // Two neighbours and one far away: two ranges.
        for &i in &[10usize, 12, 80] {
            scene
                .set_transform(ids[i], at(500.0), Quat::IDENTITY, Vec3::ONE)
                .unwrap();
        }
        // Records and full instances each in two ranges.
        let stats = scene.upload(&device).unwrap();
        assert_eq!((stats.uploaded_slots, stats.upload_ranges), (4, 4));
        let gpu = read(&device, &mut scene, 80);
        assert_eq!(gpu.transform[3], 500.0);
        // Previous transform still holds the old place until the next frame.
        assert_eq!(gpu.previous[3], 80.0);
        scene.end_frame();
        let stats = scene.upload(&device).unwrap();
        // Slots 10..=12 coalesce (11 rides along) and 80 is its own range.
        assert_eq!((stats.uploaded_slots, stats.upload_ranges), (4, 4));
        assert_eq!(read(&device, &mut scene, 80).previous[3], 500.0);
    }

    #[test]
    fn a_teleport_is_no_motion_for_the_instance_or_its_joints() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        let a = scene.spawn(InstanceDesc::new(geometry, at(1.0))).unwrap();
        // A spawn is no motion.
        assert_eq!(scene.previous_transform(a), scene.transform(a));
        let bent = |x: f32| [Mat4::from_translation(Vec3::new(x, 0.0, 0.0)); 2];
        scene.set_skin(a, &bent(0.0)).unwrap();
        scene.upload(&device).unwrap();
        scene.end_frame();
        // A move keeps last frame's place, and a new pose last frame's joints.
        scene
            .set_transform(a, at(2.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        scene.set_skin(a, &bent(0.5)).unwrap();
        let moved = scene.previous_transform(a).unwrap();
        assert_eq!(moved.cols[3].x, 1.0);
        assert_eq!(scene.transform(a).unwrap().cols[3].x, 2.0);
        let (offset, n) = scene.full_at(scene.slot(a).unwrap()).unwrap().skin.unwrap();
        let range = offset as usize..(offset + n) as usize;
        assert_ne!(
            scene.prev_palette[range.clone()],
            scene.palette[range.clone()]
        );
        scene.upload(&device).unwrap();
        scene.end_frame();
        // A teleport after this frame's pose: no motion for either.
        scene.set_skin(a, &bent(1.0)).unwrap();
        scene
            .teleport(a, at(900.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        assert_eq!(scene.previous_transform(a), scene.transform(a));
        assert_eq!(
            scene.prev_palette[range.clone()],
            scene.palette[range.clone()]
        );
        scene.upload(&device).unwrap();
        let gpu = read(&device, &mut scene, 0);
        assert_eq!((gpu.transform[3], gpu.previous[3]), (900.0, 900.0));
        scene.end_frame();
        // The next move has the teleport's place as its previous one.
        scene
            .set_transform(a, at(901.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        assert_eq!(scene.previous_transform(a).unwrap().cols[3].x, 900.0);
        assert_eq!(scene.transform(a).unwrap().cols[3].x, 901.0);
    }

    #[test]
    fn the_material_revision_moves_with_materials_and_bins_only() {
        let Some((_, mut scene, geometry)) = scene() else {
            return;
        };
        let m = scene.add_material(MaterialParams::default());
        let a = scene.spawn(InstanceDesc::new(geometry, at(0.0))).unwrap();
        let start = scene.material_revision();
        let pose = |scene: &mut GpuScene, x, scale| {
            scene
                .set_transform(a, at(x), Quat::IDENTITY, scale)
                .unwrap();
            scene.material_revision() - start
        };
        assert_eq!(pose(&mut scene, 5.0, Vec3::ONE), 0);
        assert_eq!(pose(&mut scene, 5.0, Vec3::new(-1.0, 1.0, 1.0)), 1);
        assert_eq!(pose(&mut scene, 6.0, Vec3::new(-1.0, 1.0, 1.0)), 1);
        scene.set_material(a, m).unwrap();
        assert_eq!(scene.material_revision(), start + 2);
        scene
            .set_material_flags(m, crate::MATERIAL_FLAG_TWO_SIDED)
            .unwrap();
        scene
            .set_material_flags(m, crate::MATERIAL_FLAG_TWO_SIDED)
            .unwrap();
        assert_eq!(scene.material_revision(), start + 3);
    }

    #[test]
    fn the_draw_revision_moves_with_slots_and_geometries_only() {
        let Some((_, mut scene, geometry)) = scene() else {
            return;
        };
        let start = scene.draw_revision();
        let a = scene.spawn(InstanceDesc::new(geometry, at(0.0))).unwrap();
        let b = scene.spawn(InstanceDesc::new(geometry, at(1.0))).unwrap();
        assert_eq!(scene.draw_revision(), start + 2);
        // Moves and flags leave the slots and geometries as they were.
        scene
            .set_transform(a, at(5.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        scene.set_flags(a, FLAG_HIDDEN).unwrap();
        assert_eq!(scene.draw_revision(), start + 2);
        scene.set_geometry(b, geometry).unwrap();
        assert_eq!(scene.draw_revision(), start + 3);
        scene.despawn(a);
        assert_eq!(scene.draw_revision(), start + 4);
    }

    #[test]
    fn despawn_keeps_slots_dense_and_handles_safe() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        let a = scene.spawn(InstanceDesc::new(geometry, at(1.0))).unwrap();
        let b = scene.spawn(InstanceDesc::new(geometry, at(2.0))).unwrap();
        let c = scene.spawn(InstanceDesc::new(geometry, at(3.0))).unwrap();
        scene.upload(&device).unwrap();
        scene.despawn(a);
        assert_eq!(scene.len(), 2);
        assert_eq!(scene.slot(a), None);
        assert_eq!(scene.slot(c), Some(0));
        assert_eq!(scene.slot(b), Some(1));
        assert!(scene
            .set_transform(a, at(0.0), Quat::IDENTITY, Vec3::ONE)
            .is_err());
        let stats = scene.upload(&device).unwrap();
        assert_eq!(stats.uploaded_slots, 1);
        assert_eq!(read(&device, &mut scene, 0).transform[3], 3.0);
        // A reused id index gets a new generation.
        let d = scene.spawn(InstanceDesc::new(geometry, at(4.0))).unwrap();
        assert_ne!(d, a);
        assert_eq!(scene.slot(d), Some(2));
        scene.set_flags(d, FLAG_HIDDEN).unwrap();
        assert_eq!((scene.flags(d), scene.flags(a)), (Some(FLAG_HIDDEN), None));
    }

    #[test]
    fn an_instance_swaps_its_geometry_in_place() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        let other = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(1.0))
            .unwrap();
        let other = scene.meshes_mut().single(other).unwrap();
        let a = scene.spawn(InstanceDesc::new(geometry, at(1.0))).unwrap();
        scene.upload(&device).unwrap();
        scene.set_geometry(a, other).unwrap();
        assert_eq!(scene.upload(&device).unwrap().uploaded_slots, 1);
        assert_eq!(scene.draw_items().next().map(|(_, g, _)| g), Some(other));
        assert!(scene.set_geometry(a, GeometryId(999)).is_err());
        scene.despawn(a);
        assert!(scene.set_geometry(a, geometry).is_err());
    }

    #[test]
    fn grows_rebases_and_refuses_past_the_limit() {
        let Some((device, _, _)) = scene() else {
            return;
        };
        let mut scene = GpuScene::new(&device, 1500).unwrap();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(1.0))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        for i in 0..1500 {
            scene
                .spawn(InstanceDesc::new(geometry, at(1.0e6 + i as f64)))
                .unwrap();
        }
        assert!(matches!(
            scene.spawn(InstanceDesc::new(geometry, at(0.0))),
            Err(RenderError::SceneFull { capacity: 1500 })
        ));
        scene.rebase(at(1.0e6));
        let stats = scene.upload(&device).unwrap();
        assert_eq!(stats.capacity, 2048);
        assert_eq!(stats.uploaded_slots, 1500);
        let gpu = scene.read_instances(&device).unwrap();
        assert_eq!(gpu[1499].transform[3], 1499.0);
        let sphere = gpu[10].sphere;
        assert_eq!(sphere[0], 10.0);
        assert!((sphere[3] - 3f32.sqrt()).abs() < 1e-5);
    }

    /// A scene with a model of three parts: a cube at the origin and two cubes 3 m to either
    /// side, each its own geometry and material, after one upload and frame.
    fn model() -> Option<(Device, GpuScene, Vec<InstanceId>)> {
        let (device, mut scene, centre) = scene()?;
        let mut side = |dx: f32| {
            let mut mesh = MeshData::cube(0.5);
            for p in &mut mesh.positions {
                p[0] += dx;
            }
            let handle = scene.meshes_mut().upload(&device, &mesh).unwrap();
            scene.meshes_mut().single(handle).unwrap()
        };
        let (left, right) = (side(-3.0), side(3.0));
        let materials: Vec<MaterialId> = (0..3)
            .map(|_| scene.add_material(MaterialParams::default()))
            .collect();
        let parts = [
            (centre, materials[0]),
            (left, materials[1]),
            (right, materials[2]),
        ];
        let ids = scene
            .spawn_parts(InstanceDesc::new(centre, at(10.0)), &parts)
            .unwrap();
        scene.upload(&device).unwrap();
        scene.end_frame();
        Some((device, scene, ids))
    }

    #[test]
    fn a_models_parts_move_with_one_call_and_upload_one_transform() {
        let Some((device, mut scene, parts)) = model() else {
            return;
        };
        // Something else in the scene, spawned after the model.
        let geometry = scene.draw_items().next().unwrap().1;
        let other = scene.spawn(InstanceDesc::new(geometry, at(-50.0))).unwrap();
        assert_eq!(scene.full.len(), 2, "one entry for the model's three parts");
        assert_eq!(scene.model_parts(parts[2]), parts);
        assert_eq!(scene.model_parts(other), vec![other]);
        let stats = scene.upload(&device).unwrap();
        assert_eq!(stats.uploaded_transforms, 1);
        scene.end_frame();
        // One call, through any part, moves all three.
        scene
            .set_transform(parts[1], at(20.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        for &p in &parts {
            assert_eq!(scene.pose(p).unwrap().0, at(20.0));
            assert_eq!(scene.previous_transform(p).unwrap().cols[3].x, 10.0);
        }
        assert_eq!(scene.pose(other).unwrap().0, at(-50.0));
        let stats = scene.upload(&device).unwrap();
        assert_eq!(
            (stats.uploaded_transforms, stats.uploaded_slots),
            (1, 1),
            "a move writes the model's one entry and one record"
        );
        // The GPU reads the one transform for every part, each with its own geometry and
        // material, and one sphere around the three, so they cull as one.
        let gpu = scene.read_instances(&device).unwrap();
        let slot = |id| scene.slot(id).unwrap() as usize;
        let first = gpu[slot(parts[0])];
        assert_eq!((first.transform[3], first.previous[3]), (20.0, 10.0));
        assert!(
            first.sphere[3] >= 3.5,
            "the model's sphere covers its side parts: {:?}",
            first.sphere
        );
        for &p in &parts {
            let g = gpu[slot(p)];
            assert_eq!(g.transform, first.transform);
            assert_eq!(g.previous, first.previous);
            assert_eq!(g.sphere, first.sphere);
            assert_eq!(g.info[1], scene.material_of(p).unwrap().0);
            assert_eq!(scene.bounds(p), scene.bounds(parts[0]));
        }
        let geometries: Vec<u32> = parts.iter().map(|&p| gpu[slot(p)].info[0]).collect();
        assert_eq!(geometries.len(), 3);
        assert!(geometries[0] != geometries[1] && geometries[1] != geometries[2]);
        // An ordinary instance keeps its own geometry's sphere, bit for bit.
        let (centre, radius) = scene.geometry_sphere(GeometryId(gpu[slot(other)].info[0]));
        assert_eq!(gpu[slot(other)].sphere[3], radius);
        assert_eq!(gpu[slot(other)].sphere[0], -50.0 + centre.x);
        scene.end_frame();
        let stats = scene.upload(&device).unwrap();
        assert_eq!(
            stats.uploaded_transforms, 1,
            "the end of the move catches up"
        );
        assert_eq!(
            scene.previous_transform(parts[2]),
            scene.transform(parts[2])
        );
    }

    #[test]
    fn a_teleport_or_a_snap_moves_every_part_with_no_motion() {
        let Some((device, mut scene, parts)) = model() else {
            return;
        };
        let joints = [Mat4::from_translation(Vec3::new(0.25, 0.0, 0.0)); 2];
        scene.set_skin(parts[0], &joints).unwrap();
        scene
            .set_transform(parts[0], at(11.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        // A snap after this frame's move: every part, through any part.
        scene
            .teleport(parts[2], at(500.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        scene.upload(&device).unwrap();
        let gpu = scene.read_instances(&device).unwrap();
        let palette = gpu[scene.slot(parts[0]).unwrap() as usize].info[3];
        assert_ne!(palette, NO_SKIN);
        for &p in &parts {
            assert_eq!(scene.previous_transform(p), scene.transform(p));
            let g = gpu[scene.slot(p).unwrap() as usize];
            assert_eq!((g.transform[3], g.previous[3]), (500.0, 500.0));
            assert_eq!(g.info[3], palette, "the parts share one joint palette");
        }
        scene.end_frame();
        // The next move has the snap's place as every part's previous one.
        scene
            .set_transform(parts[1], at(501.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        scene.upload(&device).unwrap();
        let gpu = scene.read_instances(&device).unwrap();
        for &p in &parts {
            let g = gpu[scene.slot(p).unwrap() as usize];
            assert_eq!((g.transform[3], g.previous[3]), (501.0, 500.0));
        }
    }

    #[test]
    fn a_mirroring_move_flags_every_part() {
        let Some((device, mut scene, parts)) = model() else {
            return;
        };
        scene
            .set_transform(
                parts[0],
                at(10.0),
                Quat::IDENTITY,
                Vec3::new(-1.0, 1.0, 1.0),
            )
            .unwrap();
        let stats = scene.upload(&device).unwrap();
        assert_eq!((stats.uploaded_transforms, stats.uploaded_slots), (1, 3));
        let gpu = scene.read_instances(&device).unwrap();
        for &p in &parts {
            assert_eq!(scene.is_mirrored(p), Some(true));
            let slot = scene.slot(p).unwrap();
            assert_ne!(gpu[slot as usize].info[2] & FLAG_MIRRORED, 0);
            let (_, _, flags) = scene.draw_items().nth(slot as usize).unwrap();
            assert_ne!(flags & FLAG_MIRRORED, 0);
        }
    }

    #[test]
    fn parts_despawn_one_by_one_and_the_model_goes_with_the_last() {
        let Some((device, mut scene, parts)) = model() else {
            return;
        };
        let geometry = scene.draw_items().next().unwrap().1;
        let before = scene.spawn(InstanceDesc::new(geometry, at(-20.0))).unwrap();
        let wide = scene.bounds(parts[0]).unwrap().1;
        // Moved through the part about to go: the model still catches up at the frame's end.
        scene
            .set_transform(parts[2], at(12.0), Quat::IDENTITY, Vec3::ONE)
            .unwrap();
        scene.despawn(parts[2]);
        assert_eq!(scene.model_parts(parts[0]), vec![parts[0], parts[1]]);
        assert!(
            scene.bounds(parts[1]).unwrap().1 < wide,
            "the bounds shrink"
        );
        scene.upload(&device).unwrap();
        scene.end_frame();
        assert_eq!(
            scene.previous_transform(parts[1]),
            scene.transform(parts[1])
        );
        // The first part goes: the second keeps the model, and the GPU agrees with the CPU.
        scene.despawn(parts[0]);
        assert_eq!(scene.model_parts(parts[1]), vec![parts[1]]);
        let after = scene.spawn(InstanceDesc::new(geometry, at(30.0))).unwrap();
        scene.upload(&device).unwrap();
        let gpu = scene.read_instances(&device).unwrap();
        for id in [before, parts[1], after] {
            let g = gpu[scene.slot(id).unwrap() as usize];
            assert_eq!(g.transform[3], scene.transform(id).unwrap().cols[3].x);
            let (c, r) = scene.bounds(id).unwrap();
            assert_eq!(g.sphere, [c.x, c.y, c.z, r]);
        }
        scene.despawn(parts[1]);
        assert_eq!(
            scene.full.len(),
            2,
            "the model's entry went with its last part"
        );
        assert_eq!(scene.len(), 2);
        assert!(scene.model_parts(parts[1]).is_empty());
        scene.upload(&device).unwrap();
        let gpu = scene.read_instances(&device).unwrap();
        for id in [before, after] {
            let g = gpu[scene.slot(id).unwrap() as usize];
            assert_eq!(g.transform[3], scene.transform(id).unwrap().cols[3].x);
        }
    }

    #[test]
    fn a_part_of_a_static_instance_joins_its_cell() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        let cell = scene
            .add_static_cell(CellFrame::new(at(0.0), 64.0).unwrap())
            .unwrap();
        let base = scene
            .spawn_static(cell, InstanceDesc::new(geometry, at(4.0)))
            .unwrap();
        assert_eq!(scene.is_compact(base), Some(true));
        let part = scene
            .spawn_part(base, geometry, MaterialId::DEFAULT, FLAG_CAST_SHADOW)
            .unwrap();
        assert_eq!(scene.is_compact(base), Some(false));
        assert_eq!(scene.pose(part), scene.pose(base));
        assert_eq!(scene.static_cell_len(cell), Some(2));
        scene.upload(&device).unwrap();
        assert_eq!(scene.remove_static_cell(cell), 2);
        assert!(scene.is_empty() && scene.full.is_empty());
        // A part of nothing is refused.
        assert!(scene
            .spawn_part(base, geometry, MaterialId::DEFAULT, 0)
            .is_err());
    }

    #[test]
    fn spheres_union_to_the_smallest_around_both() {
        let a = (Vec3::new(0.0, 0.0, 0.0), 1.0);
        let b = (Vec3::new(4.0, 0.0, 0.0), 1.0);
        let (c, r) = sphere_union(a, b);
        assert_eq!((c.x, r), (2.0, 3.0));
        assert_eq!(sphere_union(a, (Vec3::new(0.5, 0.0, 0.0), 0.25)), a);
        assert_eq!(sphere_union((Vec3::ZERO, 0.1), a), a);
    }

    #[test]
    fn plan_tables_doubles_then_stops_at_what_fits_then_refuses() {
        let have = TableCounts {
            records: 4,
            full: 2,
            cells: 1,
            joints: 3,
        };
        let need = TableCounts { records: 5, ..have };
        let bytes = |c: TableCounts| c.table_bytes().total();
        let plan = |h, n, m, l| plan_tables(h, n, m, l).ok();
        // Room to double: the records double.
        let doubled = TableCounts { records: 8, ..have };
        assert_eq!(plan(have, need, 100, u64::MAX), Some(doubled));
        assert_eq!(plan(have, need, 100, bytes(doubled)), Some(doubled));
        // Not room to double: exactly what is needed, and no more.
        assert_eq!(plan(have, need, 100, bytes(doubled) - 1), Some(need));
        assert_eq!(plan(have, need, 100, bytes(need)), Some(need));
        // Not even that: refused, naming every table's bytes and the limit.
        let refused = plan_tables(have, need, 100, bytes(need) - 1).unwrap_err();
        let RenderError::SceneTooLarge { tables, limit } = &refused else {
            panic!("{refused:?}");
        };
        assert_eq!((*tables, *limit), (need.table_bytes(), bytes(need) - 1));
        assert_eq!(
            *tables,
            SceneTableBytes {
                header: 16,
                records: 5 * STATIC_INSTANCE_BYTES,
                full: 2 * FULL_INSTANCE_BYTES,
                cells: STATIC_CELL_STRIDE,
                palettes: 3 * 96,
            }
        );
        let text = refused.to_string();
        assert!(text.contains(&format!("{} bytes", bytes(need))), "{text}");
        assert!(
            text.contains(&format!("{}-byte limit", bytes(need) - 1)),
            "{text}"
        );
        assert!(text.contains("full instances 288"), "{text}");
        // Nothing to grow: the room stays, however small the limit, as long as it fits.
        assert_eq!(plan(have, have, 100, bytes(have)), Some(have));
        // Slots and full instances double at most to `max_instances`' power of two.
        assert_eq!(plan(have, need, 5, u64::MAX).map(|c| c.records), Some(8));
        let many = TableCounts { records: 6, ..have };
        assert_eq!(
            plan(TableCounts { records: 5, ..have }, many, 6, u64::MAX).map(|c| c.records),
            Some(8)
        );
        // Joints grow exactly as the palette allocator asks.
        let joints = TableCounts { joints: 9, ..have };
        assert_eq!(plan(have, joints, 100, u64::MAX), Some(joints));
        // Counts too large to lay out still measure, and refuse.
        let huge = TableCounts {
            records: u32::MAX,
            ..have
        };
        assert!(matches!(
            plan_tables(have, huge, u32::MAX, entry_bytes(u32::MAX)),
            Err(RenderError::SceneTooLarge { .. })
        ));
    }

    #[test]
    fn a_spawn_past_the_data_limit_is_refused_and_the_scene_draws_on() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        for i in 0..INITIAL_FULL {
            scene
                .spawn(InstanceDesc::new(geometry, at(i as f64)))
                .unwrap();
        }
        scene.upload(&device).unwrap();
        // Room for exactly three more full instances: growth stops there rather than doubling.
        scene.data_limit = scene.table_bytes().total() + 3 * FULL_INSTANCE_BYTES;
        for i in 0..3 {
            scene
                .spawn(InstanceDesc::new(geometry, at(1000.0 + i as f64)))
                .unwrap();
        }
        scene.upload(&device).unwrap();
        let room = scene.table_bytes();
        assert_eq!(room.full, u64::from(INITIAL_FULL + 3) * FULL_INSTANCE_BYTES);
        assert_eq!(room.total(), scene.data_limit);
        let data = scene.instance_data();
        // One more full instance does not fit: refused, and nothing changes.
        let refused = scene
            .spawn(InstanceDesc::new(geometry, at(2000.0)))
            .unwrap_err();
        let RenderError::SceneTooLarge { tables, limit } = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(limit, scene.data_limit);
        assert_eq!(tables.total(), limit + FULL_INSTANCE_BYTES);
        assert_eq!(scene.len(), INITIAL_FULL + 3);
        // A compact static instance needs no full instance, so it fits; moving it to the full
        // layout would need one, so that is refused too and it stays compact.
        let cell = scene
            .add_static_cell(CellFrame::new(at(0.0), 64.0).unwrap())
            .unwrap();
        let fixed = scene
            .spawn_static(cell, InstanceDesc::new(geometry, at(5.0)))
            .unwrap();
        assert_eq!(scene.is_compact(fixed), Some(true));
        assert!(matches!(
            scene.set_transform(fixed, at(6.0), Quat::IDENTITY, Vec3::ONE),
            Err(RenderError::SceneTooLarge { .. })
        ));
        assert!(matches!(
            scene.set_skin(fixed, &[Mat4::IDENTITY]),
            Err(RenderError::SceneTooLarge { .. })
        ));
        assert_eq!(scene.is_compact(fixed), Some(true));
        // The scene keeps its buffer and draws everything it holds.
        scene.upload(&device).unwrap();
        assert_eq!(scene.instance_data(), data);
        let gpu = scene.read_instances(&device).unwrap();
        assert_eq!(gpu.len() as u32, scene.len());
        assert_eq!(gpu[INITIAL_FULL as usize + 2].transform[3], 1002.0);
        // Compact positions are quantised within the cell.
        let x = gpu[scene.slot(fixed).unwrap() as usize].transform[3];
        assert!((x - 5.0).abs() < 1e-3, "{x}");
    }

    /// Checks what the GPU reads for every instance in `ids` against the CPU's copy, and the
    /// cells and both palettes byte for byte.
    fn follows_the_cpu(device: &Device, scene: &mut GpuScene, ids: &[InstanceId]) {
        let gpu = scene.read_instances(device).unwrap();
        for &id in ids {
            let slot = scene.slot(id).unwrap() as usize;
            let cpu = scene.transform(id).unwrap().to_affine_rows();
            for (g, c) in gpu[slot].transform.iter().zip(cpu) {
                assert!((g - c).abs() < 1e-3, "{id:?}: {:?} vs {cpu:?}", gpu[slot]);
            }
        }
        let floats = |values: &mut dyn Iterator<Item = f32>| -> Vec<u8> {
            values.flat_map(f32::to_le_bytes).collect()
        };
        let read = |at: u32, bytes: &[u8]| {
            device
                .read_buffer(scene.data, entry_bytes(at), bytes.len() as u64)
                .unwrap()
        };
        let cells = floats(&mut scene.cells.iter().flat_map(|c| {
            c.cell
                .as_ref()
                .map_or([0.0; 8], |c| cell_entry(&c.frame, scene.origin))
        }));
        assert_eq!(read(scene.tables.cells, &cells), cells);
        for (at, palette) in [
            (scene.tables.palette, &scene.palette),
            (scene.tables.prev_palette, &scene.prev_palette),
        ] {
            let bytes = floats(&mut palette.iter().flatten().copied());
            assert_eq!(read(at, &bytes), bytes);
        }
    }

    #[test]
    fn every_table_grows_in_turn_and_the_gpu_follows_the_cpu() {
        let Some((device, mut scene, geometry)) = scene() else {
            return;
        };
        let cell = scene
            .add_static_cell(CellFrame::new(at(0.0), 64.0).unwrap())
            .unwrap();
        let mut ids = Vec::new();
        let compact = |scene: &mut GpuScene, i: usize| {
            scene
                .spawn_static(cell, InstanceDesc::new(geometry, at((i % 60) as f64)))
                .unwrap()
        };
        for i in 0..8 {
            ids.push(compact(&mut scene, i));
            ids.push(
                scene
                    .spawn(InstanceDesc::new(geometry, at(100.0 + i as f64)))
                    .unwrap(),
            );
        }
        let joints = |n: usize, x: f32| -> Vec<Mat4> {
            (0..n)
                .map(|j| Mat4::from_translation(Vec3::new(x, j as f32, 0.0)))
                .collect()
        };
        scene.set_skin(ids[1], &joints(4, 1.0)).unwrap();
        scene.upload(&device).unwrap();
        follows_the_cpu(&device, &mut scene, &ids);
        let room = scene.table_bytes();

        // Records: past the first 1,024 slots, with compact instances.
        while scene.len() <= INITIAL_INSTANCES {
            let i = scene.len() as usize;
            ids.push(compact(&mut scene, i));
        }
        scene.upload(&device).unwrap();
        let grown = scene.table_bytes();
        assert_eq!(grown.records, 2048 * STATIC_INSTANCE_BYTES);
        assert_eq!((grown.full, grown.palettes), (room.full, room.palettes));
        follows_the_cpu(&device, &mut scene, &ids);

        // Full instances: past the first 256.
        while scene.full.len() as u32 <= INITIAL_FULL {
            let x = 200.0 + scene.full.len() as f64;
            ids.push(scene.spawn(InstanceDesc::new(geometry, at(x))).unwrap());
        }
        scene.upload(&device).unwrap();
        assert_eq!(scene.table_bytes().full, 512 * FULL_INSTANCE_BYTES);
        follows_the_cpu(&device, &mut scene, &ids);

        // Static cells: past the first 16, each with an instance in it.
        while scene.cells.len() as u32 <= INITIAL_CELLS {
            let x = 64.0 * scene.cells.len() as f64;
            let cell = scene
                .add_static_cell(CellFrame::new(at(x), 64.0).unwrap())
                .unwrap();
            let id = scene
                .spawn_static(cell, InstanceDesc::new(geometry, at(x + 1.0)))
                .unwrap();
            assert_eq!(scene.is_compact(id), Some(true));
            ids.push(id);
        }
        scene.upload(&device).unwrap();
        assert_eq!(scene.table_bytes().cells, 32 * STATIC_CELL_STRIDE);
        follows_the_cpu(&device, &mut scene, &ids);

        // Palettes: a skeleton that does not fit what is free. The data is laid out again: the
        // old tables are copied on the GPU, and the CPU writes only the header, the palettes and
        // the record and transforms of the instance whose skin changed (REND-49).
        let before = scene.table_bytes();
        scene.set_skin(ids[3], &joints(1100, 2.0)).unwrap();
        let stats = scene.upload(&device).unwrap();
        assert_eq!(scene.table_bytes().palettes, 4096 * 2 * 48);
        assert_eq!(
            (
                scene.len(),
                scene.full.len(),
                scene.cells.len(),
                scene.palette.len()
            ),
            (1290, 257, 17, 4096)
        );
        assert_eq!(
            (stats.uploaded_slots, stats.uploaded_transforms),
            (1, 1),
            "only the reskinned instance"
        );
        assert_eq!(
            stats.uploaded_bytes,
            DATA_ENTRY + 4096 * 96 + STATIC_INSTANCE_BYTES + FULL_INSTANCE_BYTES
        );
        assert_eq!(
            stats.copied_bytes,
            before.records + before.full + before.cells + before.palettes
        );
        follows_the_cpu(&device, &mut scene, &ids);
    }
}
