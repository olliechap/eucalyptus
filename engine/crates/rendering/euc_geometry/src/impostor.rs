//! Impostor rendering (GEOM-16): cooked impostors (`MIMP`, GEOM-05) drawn into the G-buffer.
//!
//! A registered [`Impostor`] is three atlases of an object seen from a grid of directions
//! ([`euc_geometry_format::impostor`]). Each placement of one is drawn as one quad facing the
//! camera. Per pixel the quad casts the view ray into the object's own space and, for each of
//! the three frames around the direction to the camera ([`frames_around`], whose WGSL port is
//! [`IMPOSTOR_FRAMES_WGSL`]), meets the ray with the frame's plane, steps once to the surface
//! the frame's depth gives (depth parallax), and reads the frame there. The three are blended
//! by their weights and coverage: base colour, the normal turned back into world space,
//! roughness and metallic, and the surface's depth, so the object is lit and depth-tested like
//! a mesh. Coverage below a half drops the pixel.
//!
//! Placements come in groups keyed by the caller ([`Impostors::set_group`]): a world
//! partition HLOD proxy's impostors are one group, keyed by its cell, faded as a whole with
//! [`Impostors::set_opacity`] (a screen-door fade). On the CPU path every main view culls the
//! placements against its frustum and draws the rest, one draw per impostor.
//! `geo.imposters` turns the feature on and off.
//!
//! Shadows (GEOM-22): every shadow view culls the placements against its own frustum and draws
//! their depth into `SHADOW_DEPTH` with a depth-only stage of the same shader, so the same
//! frames, parallax, coverage test and screen-door fade decide what casts. The light's side is
//! the orthographic view's axis, the level is the one whose texels are about a shadow texel,
//! and the depth moves away from the light by a bias in shadow texels
//! ([`IMPOSTOR_SHADOW_CONSTANT_TEXELS`] plus the slope term of a mesh caster's raster bias),
//! because a fragment that writes its depth gets no raster bias. `geo.imposter_shadows` turns
//! the shadows off alone.
//!
//! Ranges and scopes (TERR-18): a group can have a draw distance range ([`ImpostorRange`],
//! [`Impostors::set_range`]), tested per placement by the same CPU cull, so a GPU scene
//! instance drawn to a distance and its impostor drawn from it hand over at one distance; and
//! callers that share a table key their groups in scopes of their own ([`Impostors::scoped`]).
//!
//! GPU culling (GEOM-23): a group of at least [`GPU_CULL_MIN_PLACEMENTS`] placements lives in
//! a GPU pool, written only when the group changes; each frame the CPU writes one segment per
//! group and impostor (the group's origin from the scene origin, its opacity, range and flags),
//! nothing per placement. Every view culls the pool in a compute pass ([`IMPOSTOR_CULL_PASS`]):
//! the CPU path's rules, the frustum, the range and, in main views, last frame's HZB from the
//! [`crate::CullingFeature`]. A kept placement appends itself to its impostor's region of the
//! view's visible list and adds six vertices to its non-indexed indirect draw. Both paths share
//! one vertex body, which reads a placement once and hands it to the fragment stages, so they
//! draw the same image.
//!
//! Instances (GEOM-24 to GEOM-26): a GPU scene instance past its impostor distance is handed
//! to this feature by the instance cull, with a cross-fade band.
//!
//! Lighting's shadow maps (LGT-19): the cascades and the spot and point maps are culled on the
//! CPU by lighting, which applies the same switch through [`CasterSwitch`] (the slots that switch,
//! as the culling feature last laid them out) and draws the impostors with
//! [`ImpostorCasterKit`] (this feature's depth-only pipeline over GPU scene slots).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::culling::{HZB, OCCLUSION_WGSL};
use crate::instancing::InstanceCulling;
use crate::map_casters::{
    pad_to, sphere_in_planes, CasterMaps, MapCasterDraws, MapCasterPass, MapCasters,
};

use euc_geometry_format::impostor::{frames_around, FrameWeight, Impostor, PlaneFormat};
use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::{create_pipeline, gbuffer_uses, GBUFFER_MODEL_WGSL};
use euc_renderer::shaders::{SCENE_WGSL, VIEW_WGSL};
use euc_renderer::PassContext;
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, GeometryId, GpuScene, GraphBufferDesc, InsertionPoint,
    Mat4Ext, PassKind, PrepareContext, Projection, RenderError, RenderFeature, RenderGraph,
    ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, GBUFFER_ALBEDO, GBUFFER_COLORS,
    GBUFFER_DEPTH, SHADOW_DEPTH, SHADOW_SLOPE_BIAS,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ColorTarget, ComputePassDesc,
    ComputePipelineDesc, CullMode, DepthState, Device, Format, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, RasterState, RhiError, Sampler, SamplerDesc, SamplerKind,
    ShaderStages, StoreOp, Texture, TextureDesc, TextureUsage,
};

/// The setting that turns impostor drawing on (live).
pub const IMPOSTERS: &str = "geo.imposters";
/// The setting that turns impostor shadows on (live). Off, shadow views draw no impostor.
pub const IMPOSTER_SHADOWS: &str = "geo.imposter_shadows";
/// The impostor pass's name in the frame graph.
pub const IMPOSTOR_PASS: &str = "geometry.impostors";
/// The impostor pass of a shadow view.
pub const IMPOSTOR_SHADOW_PASS: &str = "geometry.impostors.shadow";
/// The constant part of an impostor's shadow bias, in shadow texels. A mesh caster needs none
/// (`SHADOW_CONSTANT_BIAS` is 0) because its depth is exact; an impostor's depth is the blend
/// of three frames' one-step parallax, good to about a texel.
pub const IMPOSTOR_SHADOW_CONSTANT_TEXELS: f32 = 1.5;
/// Bytes of one drawn placement: centre and radius, rotation, scale and opacity, and the group's
/// tint (CHAR-26).
const INSTANCE_STRIDE: u64 = 64;
/// Bytes of an impostor's parameters: frames, layout, frame texels, levels; the bounds.
const PARAMS_BYTES: u64 = 32;
/// Groups with at least this many placements are culled on the GPU by default
/// ([`ImpostorFeature::with_gpu_cull_min`]): below it a group's CPU cull costs less than its
/// share of a pass over the pool.
pub const GPU_CULL_MIN_PLACEMENTS: u32 = 256;
/// The GPU cull's pass, one per view with pooled placements (GEOM-23).
pub const IMPOSTOR_CULL_PASS: &str = "geometry.impostors.cull";
/// Per view: one non-indexed indirect draw per impostor with pooled placements.
const IMPOSTOR_ARGS: &str = "geometry.impostors.args";
/// Per view: the GPU scene instances the instance cull handed to the impostor path (GEOM-24):
/// one non-indexed indirect draw per impostor, then each impostor's run of slots. The culling
/// feature creates and writes it; this feature draws it.
pub(crate) const IMPOSTOR_HANDOVER: &str = "geometry.impostors.handover";
/// Per view: the pool entries each draw draws, a region per impostor.
const IMPOSTOR_VISIBLE: &str = "geometry.impostors.visible";
/// Bytes of one pool entry: centre from the group's origin and radius, rotation, scale and
/// segment slot.
const POOL_STRIDE: u64 = 48;
/// Bytes of one segment slot ([`IMPOSTOR_SEGMENT_WGSL`]).
const SEGMENT_BYTES: u64 = 48;
/// Bytes of one non-indexed indirect draw.
const ARGS_BYTES: u64 = 16;
/// `u32` counts in a view's GPU cull stats ([`ImpostorCullStats`]).
const CULL_STATS_WORDS: u64 = 8;
/// Workgroups in a row of the GPU cull's dispatch.
const ROW_WORKGROUPS: u32 = 65_535;
/// Segment flags: the group is drawn in shadow views.
const SEG_SHADOWS: u32 = 1;
/// The group is drawn in orthographic main views.
const SEG_ORTHO: u32 = 2;
/// The group's range is tested in main perspective views.
const SEG_RANGED: u32 = 4;

/// An impostor registered with [`Impostors`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImpostorId(pub u32);

/// One placement of an impostor: where the object stands, as its mesh would be placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorPlacement {
    pub impostor: ImpostorId,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl ImpostorPlacement {
    pub fn new(impostor: ImpostorId, position: WorldPos) -> Self {
        Self {
            impostor,
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::new(1.0, 1.0, 1.0),
        }
    }

    /// A placement from a position in metres from `origin`, a rotation as x, y, z, w and a
    /// scale: the fields of world partition's `HlodImpostor`, whose positions are from its
    /// cell's HLOD origin.
    pub fn from_parts(
        impostor: ImpostorId,
        origin: WorldPos,
        position: [f32; 3],
        rotation: [f32; 4],
        scale: [f32; 3],
    ) -> Self {
        let [x, y, z, w] = rotation;
        let length = (x * x + y * y + z * z + w * w).sqrt();
        let rotation = if length > 0.0 && length.is_finite() {
            Quat {
                x: x / length,
                y: y / length,
                z: z / length,
                w: w / length,
            }
        } else {
            Quat::IDENTITY
        };
        Self {
            impostor,
            position: origin.offset(Vec3::new(position[0], position[1], position[2])),
            rotation,
            scale: Vec3::new(scale[0], scale[1], scale[2]),
        }
    }

    /// The sphere the placement covers in world space, about `origin`: the impostor's bounds
    /// moved, turned and scaled by its largest axis.
    fn sphere(&self, impostor: &Impostor, origin: WorldPos) -> (Vec3, f32) {
        let b = impostor.bounds;
        let local = mul(Vec3::new(b.center[0], b.center[1], b.center[2]), self.scale);
        let offset = self.position.relative_to(origin);
        let scale = self
            .scale
            .x
            .abs()
            .max(self.scale.y.abs())
            .max(self.scale.z.abs());
        (offset + self.rotation.rotate(local), b.radius * scale)
    }
}

fn mul(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

/// A group's draw distance range ([`Impostors::set_range`]): the GPU scene instance cull's
/// distance test ([`crate::InstanceCullData`]) seen from the other side, so an instance drawn
/// to `max_distance` and its impostor drawn from `min_distance` on, with the two equal, hand
/// over at one distance with no gap and no overlap. Distances are from the placement's bounds'
/// centre, as the instance cull's are from the instance's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorRange {
    /// Drawn in a main perspective view from this distance on, in metres.
    pub min_distance: f32,
    /// Not drawn from this distance on, in metres; 0 is no limit.
    pub max_distance: f32,
    /// Whether shadow views and the shadow maps culled on the CPU ([`Impostors::group_casters`])
    /// draw the group, ranged or not. They test no distance, as the instance cull's do not; a
    /// group standing in for meshes that cast at every distance leaves it off.
    pub shadows: bool,
}

impl ImpostorRange {
    /// Every distance, shadows too: what a group has until its range is set.
    pub const ALL: Self = Self {
        min_distance: 0.0,
        max_distance: 0.0,
        shadows: true,
    };

    /// Whether a main perspective view `distance` metres from a placement's bounds' centre
    /// draws it: the complement of [`crate::InstanceCullData::in_range`] for an instance drawn
    /// to `min_distance`.
    pub fn in_range(&self, distance: f32) -> bool {
        distance >= self.min_distance && (self.max_distance <= 0.0 || distance < self.max_distance)
    }

    /// Whether the range limits distance at all.
    fn limited(&self) -> bool {
        self.min_distance > 0.0 || self.max_distance > 0.0
    }

    fn check(&self) -> Result<(), String> {
        let ok = self.min_distance.is_finite()
            && self.max_distance.is_finite()
            && self.min_distance >= 0.0
            && self.max_distance >= 0.0;
        if !ok {
            return Err(format!("an impostor range is not valid: {self:?}"));
        }
        Ok(())
    }
}

struct Group {
    placements: Vec<ImpostorPlacement>,
    opacity: f32,
    /// Multiplies the impostor's albedo (CHAR-26); white leaves it as baked.
    tint: [f32; 3],
    range: ImpostorRange,
    /// Bumped whenever the placements change, so the GPU pool knows to write them again.
    version: u64,
    /// The point the group's centres are measured from: its first placement's position.
    origin: WorldPos,
}

impl Group {
    /// Flags of the segment table ([`SEG_SHADOWS`], [`SEG_ORTHO`], [`SEG_RANGED`]): the rules
    /// the CPU cull applies to the group, for the GPU cull.
    fn segment_flags(&self) -> u32 {
        let shadows = if self.range.shadows { SEG_SHADOWS } else { 0 };
        if self.range.limited() {
            SEG_RANGED | shadows
        } else {
            shadows | SEG_ORTHO
        }
    }
}

/// Where the instance cull puts the GPU scene instances it hands to the impostor path
/// (GEOM-24), as the culling feature last laid it out: per impostor, the word its run of slots
/// starts at in the view's hand-over buffer (after one indirect draw of four words per
/// impostor) and the most instances it can hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Handover {
    pub kinds: Vec<(ImpostorId, u32, u32)>,
    /// Words of the buffer: the draws and every run.
    pub words: u32,
}

/// What a shadow map culled on the CPU (lighting's, LGT-19) draws a GPU scene caster as: the
/// rule the instance cull applies in shadow views (GEOM-24 to GEOM-26).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasterForm {
    /// Its mesh.
    Mesh,
    /// Its geometry's impostor alone: it is past its impostor distance and its band.
    Impostor(ImpostorId),
    /// Both, inside its cross-fade band: the impostor's share in sixteenths (1..=15), which the
    /// mesh's draw entry carries too ([`euc_renderer::shaders::draw_entry`]), so each keeps the texels
    /// the other drops.
    Fading(ImpostorId, u32),
}

/// The impostor's share, in sixteenths, of an instance `past` metres beyond its impostor
/// distance with a cross-fade band of `band_m` (GEOM-25): 1..=15 inside the band, 0 past it,
/// without one, or for a slot a fading draw entry cannot hold. The CPU twin of the culls'
/// `band_share`.
pub fn band_share(past: f32, band_m: f32, slot: u32) -> u32 {
    if band_m.is_nan()
        || band_m <= 0.0
        || past >= band_m
        || slot > euc_renderer::shaders::DRAW_FADE_MAX_SLOT
    {
        return 0;
    }
    (1 + (past / band_m * 15.0) as u32).min(15)
}

/// Which GPU scene slots switch to an impostor and from how far, as the culling feature's
/// instance culling and geometry map last stood ([`Impostors::caster_switch`]), for shadow maps
/// culled on the CPU (LGT-19). Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct CasterSwitch {
    /// Per slot: its impostor distance and one more than its impostor's index in `impostors`,
    /// or `(0, 0)`.
    slots: Arc<Vec<(f32, u32)>>,
    impostors: Arc<Vec<ImpostorId>>,
    band_m: f32,
}

impl CasterSwitch {
    /// A switch of `capacity` slots in which each of `list`'s `(slot, impostor distance,
    /// impostor)` switches, with a band of `band_m`. [`Impostors::caster_switch`] builds the
    /// culling feature's; this is for tools and tests.
    pub fn new(capacity: u32, list: &[(u32, f32, ImpostorId)], band_m: f32) -> Self {
        let mut slots = vec![(0.0, 0); capacity as usize];
        let mut impostors: Vec<ImpostorId> = Vec::new();
        let mut index: BTreeMap<ImpostorId, u32> = BTreeMap::new();
        for (slot, distance, impostor) in list {
            let Some(entry) = slots.get_mut(*slot as usize) else {
                continue;
            };
            let k = *index.entry(*impostor).or_insert_with(|| {
                impostors.push(*impostor);
                impostors.len() as u32
            });
            *entry = (*distance, k);
        }
        Self {
            slots: Arc::new(slots),
            impostors: Arc::new(impostors),
            band_m,
        }
    }

    /// No slot switches: every caster is its mesh.
    pub fn is_empty(&self) -> bool {
        self.impostors.is_empty()
    }

    /// The impostors some slot switches to.
    pub fn impostors(&self) -> &[ImpostorId] {
        &self.impostors
    }

    /// The cross-fade band past the impostor distance, in metres, as the culling feature last
    /// applied `geo.imposter_fade_m`.
    pub fn band_m(&self) -> f32 {
        self.band_m
    }

    /// What `slot`, whose bounds' centre is `distance` metres from the camera the switch is
    /// measured from, casts with a band of `band_m` (0 for the hard switch): at or past its
    /// impostor distance its impostor, inside the band with the mesh as well, else its mesh. As
    /// in the instance cull's shadow views there is no draw distance test.
    pub fn form(&self, slot: u32, distance: f32, band_m: f32) -> CasterForm {
        let Some(&(at, kind)) = self.slots.get(slot as usize) else {
            return CasterForm::Mesh;
        };
        // A distance that is not a number keeps the mesh.
        if kind == 0 || distance.is_nan() || distance < at {
            return CasterForm::Mesh;
        }
        let impostor = self.impostors[kind as usize - 1];
        match band_share(distance - at, band_m, slot) {
            0 => CasterForm::Impostor(impostor),
            fade => CasterForm::Fading(impostor, fade),
        }
    }
}

/// The revisions a [`CasterSwitch`] was built for: the scene's draw revision and capacity, the
/// instance culling table's, the scene's geometries' and the geometry map's.
type SwitchKey = (u64, u32, u64, u64, u64);

/// Label of an [`ImpostorCasterKit`]'s group 2.
const IMPOSTOR_CASTERS: &str = "geometry.impostors.casters";

/// What a shadow map culled on the CPU draws impostor casters with (LGT-19): the impostor
/// feature's depth-only pipeline over GPU scene slots (the stages its shadow views draw with,
/// GEOM-22 and GEOM-24) and each uploaded impostor's parameters and atlases. Group 0 is a view's
/// uniforms (the renderer's view layout), group 1 the GPU scene, group 2
/// [`Self::bind`]. A draw is non-instanced: six vertices a caster, from six times its
/// first entry. Published each frame by the impostor feature while it draws impostor shadows.
#[derive(Clone)]
pub struct ImpostorCasterKit {
    pipeline: PipelineHandle,
    /// The same depth-only stages over the CPU path's placement records
    /// ([`IMPOSTOR_FETCH_CPU_WGSL`]), for placement groups (WPART-31).
    placement_pipeline: PipelineHandle,
    layout: BindGroupLayout,
    sampler: Sampler,
    impostors: Arc<BTreeMap<ImpostorId, ([Texture; 3], Buffer)>>,
    frame: u64,
}

impl ImpostorCasterKit {
    /// Depth only into `Depth32Float`, reverse-Z, with its bias in the view's texels.
    pub fn pipeline(&self) -> PipelineHandle {
        self.pipeline
    }

    /// [`Self::pipeline`] over placement records rather than GPU scene slots: what
    /// [`Impostors::group_casters`] draws with. Group 2 is [`Self::bind`] with a buffer of
    /// the CPU path's 48-byte placement records.
    pub fn placement_pipeline(&self) -> PipelineHandle {
        self.placement_pipeline
    }

    /// Binds group `index` of a draw of `impostor`'s casters through the pass's kept groups
    /// (REND-53): its parameters, atlases and sampler, then `entries`, a storage buffer of draw
    /// entries (`euc_renderer::shaders::draw_entry(slot, 0, fade)`). False, binding nothing,
    /// when the impostor is not uploaded.
    pub fn bind(
        &self,
        ctx: &mut PassContext<'_>,
        index: u32,
        impostor: ImpostorId,
        entries: Buffer,
    ) -> bool {
        let Some((textures, params)) = self.impostors.get(&impostor) else {
            return false;
        };
        ctx.bind_sequential(
            index,
            IMPOSTOR_CASTERS,
            self.layout,
            [
                BindingResource::buffer(*params),
                BindingResource::Texture(textures[0]),
                BindingResource::Texture(textures[1]),
                BindingResource::Texture(textures[2]),
                BindingResource::Sampler(self.sampler),
                BindingResource::buffer(entries),
            ],
        );
        true
    }
}

#[derive(Default)]
struct Table {
    next: u32,
    /// The last group version handed out.
    versions: u64,
    /// GPU scene geometries drawn as an impostor past an instance's impostor distance.
    geometry_impostors: BTreeMap<GeometryId, ImpostorId>,
    /// Bumped whenever `geometry_impostors` changes.
    geometry_revision: u64,
    /// The instance cull's hand-over layout, written by the culling feature.
    handover: Handover,
    /// `geo.imposters` off, as the impostor feature last applied it: the cull hands nothing
    /// over, since nothing would draw it.
    off: bool,
    impostors: BTreeMap<ImpostorId, Arc<Impostor>>,
    /// Keyed by scope ([`Impostors::scoped`]) and the caller's key.
    groups: BTreeMap<(u32, u64), Group>,
    /// Impostors added or removed since the feature last uploaded.
    dirty: bool,
    /// The culling feature's instance culling, its band (`geo.imposter_fade_m`) and the frame
    /// it told them for, for [`Impostors::caster_switch`].
    caster_source: Option<(InstanceCulling, f32, u64)>,
    /// The switch last built, and what it was built for.
    caster_switch: Option<(SwitchKey, CasterSwitch)>,
    /// The impostor feature's kit, published each frame it draws impostor shadows.
    caster_kit: Option<ImpostorCasterKit>,
}

/// The impostors and their placements. Cloning shares the table; give it to
/// [`ImpostorFeature::new`]. Group keys belong to a scope ([`Impostors::scoped`]): two callers
/// of one table that each key groups their own way take a scope each.
#[derive(Clone, Default)]
pub struct Impostors {
    table: Arc<Mutex<Table>>,
    scope: u32,
}

impl Impostors {
    /// An empty table; this handle's groups are in scope 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// A handle on the same table whose group keys are in `scope`: its `set_group`,
    /// `set_opacity`, `set_range` and `remove_group` never touch another scope's groups, and
    /// the same key in two scopes is two groups. Impostors are shared by every scope.
    pub fn scoped(&self, scope: u32) -> Impostors {
        Impostors {
            table: self.table.clone(),
            scope,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers a cooked impostor to place. It must be valid ([`Impostor::validate`]); the
    /// feature uploads its atlases before the next frame.
    pub fn register(&self, impostor: Impostor) -> Result<ImpostorId, String> {
        impostor.validate().map_err(|e| e.to_string())?;
        let mut table = self.lock();
        let id = ImpostorId(table.next);
        table.next += 1;
        table.impostors.insert(id, Arc::new(impostor));
        table.dirty = true;
        Ok(id)
    }

    /// Draws every GPU scene instance of `geometry` whose cull data has an impostor distance
    /// ([`crate::InstanceCullData::imposter_distance`]) as `impostor` from that distance on;
    /// `None` stops it (GEOM-24). The culling feature must have this table
    /// ([`crate::CullingFeature::with_impostors`]). The impostor should be baked from the
    /// geometry's finest LOD, so both measure distance from the same bounds' centre.
    pub fn set_geometry_impostor(
        &self,
        geometry: GeometryId,
        impostor: Option<ImpostorId>,
    ) -> Result<(), String> {
        let mut table = self.lock();
        let changed = match impostor {
            Some(id) => {
                if !table.impostors.contains_key(&id) {
                    return Err(format!("impostor {} is not registered", id.0));
                }
                table.geometry_impostors.insert(geometry, id) != Some(id)
            }
            None => table.geometry_impostors.remove(&geometry).is_some(),
        };
        if changed {
            table.geometry_revision += 1;
        }
        Ok(())
    }

    /// The impostor `geometry`'s instances are drawn as past their impostor distance.
    pub fn geometry_impostor(&self, geometry: GeometryId) -> Option<ImpostorId> {
        self.lock().geometry_impostors.get(&geometry).copied()
    }

    /// The geometry map and its revision, for the culling feature.
    pub(crate) fn geometry_map(&self) -> (u64, BTreeMap<GeometryId, ImpostorId>) {
        let table = self.lock();
        (table.geometry_revision, table.geometry_impostors.clone())
    }

    pub(crate) fn geometry_revision(&self) -> u64 {
        self.lock().geometry_revision
    }

    pub(crate) fn set_handover(&self, handover: Handover) {
        self.lock().handover = handover;
    }

    pub(crate) fn handover(&self) -> Handover {
        self.lock().handover.clone()
    }

    /// Whether impostors are drawn at all (`geo.imposters`).
    pub(crate) fn drawing(&self) -> bool {
        !self.lock().off
    }

    /// The culling feature's instance culling, band and frame, for [`Self::caster_switch`].
    pub(crate) fn set_caster_source(&self, culling: Option<(InstanceCulling, f32, u64)>) {
        self.lock().caster_source = culling;
    }

    /// Which of `scene`'s slots switch to an impostor in a shadow map culled on the CPU, and
    /// from how far (LGT-19): the instances the culling feature (with this table and an
    /// [`InstanceCulling`] table) hands over in `frame`, with its band. Built again only when
    /// the scene's slots or geometries, the culling table or the geometry map changed. Empty
    /// while `geo.imposters` is off, when no such culling feature prepared `frame`, or when no
    /// instance switches.
    pub fn caster_switch(&self, scene: &GpuScene, frame: u64) -> CasterSwitch {
        let (culling, band_m, map_revision, cached) = {
            let table = self.lock();
            let Some((culling, band_m, told)) = table.caster_source.clone() else {
                return CasterSwitch::default();
            };
            if told != frame || table.off || table.geometry_impostors.is_empty() {
                return CasterSwitch::default();
            }
            (
                culling,
                band_m,
                table.geometry_revision,
                table.caster_switch.clone(),
            )
        };
        let key = (
            scene.draw_revision(),
            scene.capacity(),
            culling.revision(),
            scene.meshes().geometry_revision(),
            map_revision,
        );
        if let Some((built, switch)) = cached
            && built == key
        {
            return CasterSwitch { band_m, ..switch };
        }
        let map = self.geometry_map().1;
        let list = culling.switching_slots(scene, &map);
        let switch = CasterSwitch::new(scene.capacity(), &list, band_m);
        self.lock().caster_switch = Some((key, switch.clone()));
        switch
    }

    /// What [`Self::caster_switch`] last built its table for, for tests.
    #[doc(hidden)]
    pub fn caster_switch_key(&self) -> Option<(u64, u32, u64, u64, u64)> {
        self.lock().caster_switch.as_ref().map(|(k, _)| *k)
    }

    /// The impostor feature's kit for drawing impostor casters (LGT-19), if it published one
    /// for `frame`: it does each frame while it draws impostor shadows (`geo.imposters` and
    /// `geo.imposter_shadows` on).
    pub fn caster_kit(&self, frame: u64) -> Option<ImpostorCasterKit> {
        self.lock()
            .caster_kit
            .clone()
            .filter(|kit| kit.frame == frame)
    }

    /// Every placement group's casters in shadow maps culled on the CPU (WPART-31), for
    /// lighting's maps ([`crate::MapCasters`]): each group drawn at all (opacity above 0) whose
    /// range casts ([`ImpostorRange::shadows`]), at its opacity, as the renderer's shadow views
    /// draw it, with the impostor feature's kit. Nothing is cast in a frame with no kit
    /// (`geo.imposters` or `geo.imposter_shadows` off, or no impostor feature).
    pub fn group_casters(&self) -> Arc<dyn MapCasters> {
        Arc::new(GroupCasters {
            impostors: self.clone(),
        })
    }

    /// Forgets `impostor`, every placement of it and every geometry drawn as it.
    pub fn remove(&self, impostor: ImpostorId) {
        let mut table = self.lock();
        let before = table.geometry_impostors.len();
        table.geometry_impostors.retain(|_, i| *i != impostor);
        if table.geometry_impostors.len() != before {
            table.geometry_revision += 1;
        }
        if table.impostors.remove(&impostor).is_some() {
            let mut versions = table.versions;
            for group in table.groups.values_mut() {
                let before = group.placements.len();
                group.placements.retain(|p| p.impostor != impostor);
                if group.placements.len() != before {
                    versions += 1;
                    group.version = versions;
                }
            }
            table.versions = versions;
            table.dirty = true;
        }
    }

    /// Sets group `key`'s placements, drawn at full opacity; replaces any earlier ones. Every
    /// placement must name a registered impostor and have a finite position and scale.
    pub fn set_group(&self, key: u64, placements: Vec<ImpostorPlacement>) -> Result<(), String> {
        let mut table = self.lock();
        for (i, p) in placements.iter().enumerate() {
            if !table.impostors.contains_key(&p.impostor) {
                return Err(format!("placement {i} names no registered impostor"));
            }
            let (s, r, q) = (p.scale, p.rotation, p.position.0);
            let ok = finite(&[s.x, s.y, s.z, r.x, r.y, r.z, r.w])
                && [q.x, q.y, q.z].iter().all(|v| v.is_finite());
            if !ok || s.x.min(s.y).min(s.z) <= 0.0 {
                return Err(format!("placement {i} is not valid: {p:?}"));
            }
        }
        let key = (self.scope, key);
        let (opacity, range, tint) = table
            .groups
            .get(&key)
            .map_or((1.0, ImpostorRange::ALL, [1.0; 3]), |g| {
                (g.opacity, g.range, g.tint)
            });
        table.versions += 1;
        let version = table.versions;
        let origin = placements.first().map_or(WorldPos::ORIGIN, |p| p.position);
        table.groups.insert(
            key,
            Group {
                placements,
                opacity,
                tint,
                range,
                version,
                origin,
            },
        );
        Ok(())
    }

    /// Limits group `key` to `range`: in a main perspective view a placement is drawn only
    /// where its bounds' centre is in range, an orthographic main view draws none of it (the
    /// instance cull tests no distance there), and shadow views draw it only with
    /// `range.shadows`. [`ImpostorRange::ALL`] lifts the limit. An error for a range that is
    /// not finite or is negative, or for a group that is not set.
    pub fn set_range(&self, key: u64, range: ImpostorRange) -> Result<(), String> {
        range.check()?;
        let mut table = self.lock();
        let group = table
            .groups
            .get_mut(&(self.scope, key))
            .ok_or_else(|| format!("no impostor group {key} in scope {}", self.scope))?;
        group.range = range;
        Ok(())
    }

    /// Fades group `key`: 1 draws it whole, 0 not at all, and between them a screen-door share
    /// of its pixels. No effect on a group that is not set.
    pub fn set_opacity(&self, key: u64, opacity: f32) {
        if let Some(group) = self.lock().groups.get_mut(&(self.scope, key)) {
            group.opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
    }

    /// Tints group `key` (CHAR-26): its impostors' albedo is multiplied by `tint`, in linear
    /// RGB, in the G-buffer; normals, depth and shadows are unchanged. White, the default, draws
    /// the bake as it is. Kept across [`Self::set_group`]. An error for a component that is not
    /// finite or is negative, or for a group that is not set.
    pub fn set_tint(&self, key: u64, tint: [f32; 3]) -> Result<(), String> {
        if !tint.iter().all(|c| c.is_finite() && *c >= 0.0) {
            return Err(format!("tint {tint:?} is not finite and not negative"));
        }
        let mut table = self.lock();
        let group = table
            .groups
            .get_mut(&(self.scope, key))
            .ok_or_else(|| format!("no impostor group {key} in scope {}", self.scope))?;
        group.tint = tint;
        Ok(())
    }

    /// Group `key`'s tint, if it is set.
    pub fn tint(&self, key: u64) -> Option<[f32; 3]> {
        self.lock().groups.get(&(self.scope, key)).map(|g| g.tint)
    }

    pub fn remove_group(&self, key: u64) {
        self.lock().groups.remove(&(self.scope, key));
    }

    /// Groups in this handle's scope.
    pub fn group_count(&self) -> usize {
        let scope = self.scope;
        self.lock()
            .groups
            .keys()
            .filter(|(s, _)| *s == scope)
            .count()
    }

    /// Placements over the groups of every scope that are drawn at all (opacity above 0).
    pub fn drawn_placement_count(&self) -> usize {
        self.lock()
            .groups
            .values()
            .filter(|g| g.opacity > 0.0)
            .map(|g| g.placements.len())
            .sum()
    }

    /// Placements over every group of every scope.
    pub fn placement_count(&self) -> usize {
        self.lock()
            .groups
            .values()
            .map(|g| g.placements.len())
            .sum()
    }
}

/// Bytes of one of the CPU path's placement records.
const PLACEMENT_BYTES: usize = INSTANCE_STRIDE as usize;

/// One map's group caster draws: `(impostor, first placement record, placements)`.
type GroupRuns = Vec<(ImpostorId, u32, u32)>;

/// [`Impostors::group_casters`].
struct GroupCasters {
    impostors: Impostors,
}

/// Culls every casting group's placements against each of `planes`, about `origin`, and
/// appends their placement records to `data`, one run per map and impostor. Placements of an
/// impostor not in `uploaded` are left out.
fn group_caster_runs(
    table: &Table,
    origin: WorldPos,
    planes: &[[[f32; 4]; 6]],
    uploaded: impl Fn(ImpostorId) -> bool,
    data: &mut Vec<u8>,
) -> Vec<GroupRuns> {
    let mut per_map: Vec<BTreeMap<ImpostorId, Vec<[f32; 16]>>> =
        vec![BTreeMap::new(); planes.len()];
    for group in table.groups.values() {
        if group.opacity <= 0.0 || !group.range.shadows {
            continue;
        }
        let offset = group.origin.relative_to(origin);
        for p in &group.placements {
            let Some(impostor) = table.impostors.get(&p.impostor) else {
                continue;
            };
            if !uploaded(p.impostor) {
                continue;
            }
            let (local, radius) = p.sphere(impostor, group.origin);
            let centre = local + offset;
            let r = p.rotation;
            let record = [
                centre.x,
                centre.y,
                centre.z,
                radius,
                r.x,
                r.y,
                r.z,
                r.w,
                p.scale.x,
                p.scale.y,
                p.scale.z,
                group.opacity,
                group.tint[0],
                group.tint[1],
                group.tint[2],
                0.0,
            ];
            for (map, q) in planes.iter().enumerate() {
                if sphere_in_planes(q, centre, radius) {
                    per_map[map].entry(p.impostor).or_default().push(record);
                }
            }
        }
    }
    let mut first = pad_to(data, PLACEMENT_BYTES);
    per_map
        .into_iter()
        .map(|by_impostor| {
            let mut runs = GroupRuns::new();
            for (id, records) in by_impostor {
                for v in records.iter().flatten() {
                    data.extend(v.to_le_bytes());
                }
                let count = records.len() as u32;
                runs.push((id, first, count));
                first += count;
            }
            runs
        })
        .collect()
}

impl MapCasters for GroupCasters {
    fn cast(&self, maps: &CasterMaps<'_>, data: &mut Vec<u8>) -> Option<Arc<dyn MapCasterDraws>> {
        let kit = self.impostors.caster_kit(maps.frame)?;
        let table = self.impostors.lock();
        if table.groups.is_empty() {
            return None;
        }
        let runs = group_caster_runs(
            &table,
            maps.origin,
            maps.planes,
            |id| kit.impostors.contains_key(&id),
            data,
        );
        drop(table);
        let casters: u32 = runs.iter().flatten().map(|r| r.2).sum();
        (casters > 0)
            .then(|| Arc::new(GroupDraws { kit, runs, casters }) as Arc<dyn MapCasterDraws>)
    }
}

struct GroupDraws {
    kit: ImpostorCasterKit,
    runs: Vec<GroupRuns>,
    casters: u32,
}

impl MapCasterDraws for GroupDraws {
    fn casters(&self) -> u32 {
        self.casters
    }

    fn casts_in(&self, map: usize) -> bool {
        self.runs.get(map).is_some_and(|r| !r.is_empty())
    }

    fn record(&self, pass: &mut MapCasterPass<'_, '_>) {
        let Some(runs) = self.runs.get(pass.map).filter(|r| !r.is_empty()) else {
            return;
        };
        pass.ctx.encoder.set_pipeline(self.kit.placement_pipeline);
        pass.bind_view(0);
        pass.ctx.encoder.set_bind_group(1, pass.scene);
        for (impostor, first, count) in runs {
            if self.kit.bind(pass.ctx, 2, *impostor, pass.data) {
                pass.ctx.encoder.draw(6 * count, 1, 6 * first, 0);
            }
        }
    }
}

/// The three frames a placement at `position` with `rotation`, `scale` shows to a camera at
/// `camera`: [`frames_around`] the direction from the impostor's bounds centre to the camera
/// in the object's own space. The CPU twin of the vertex shader's choice.
pub fn placement_frames(
    impostor: &Impostor,
    placement: &ImpostorPlacement,
    camera: WorldPos,
) -> [FrameWeight; 3] {
    let to_camera = camera.relative_to(placement.position);
    let turned = placement.rotation.inverse().rotate(to_camera);
    let s = placement.scale;
    let local = Vec3::new(turned.x / s.x, turned.y / s.y, turned.z / s.z);
    let b = impostor.bounds;
    // From the bounds' centre: the placement's position is the object's origin.
    let d = local - Vec3::new(b.center[0], b.center[1], b.center[2]);
    frames_around(impostor.layout, impostor.frames, [d.x, d.y, d.z])
}

/// The WGSL port of `euc_geometry_format::impostor::direction_to_grid` and
/// [`frames_around`]: `impostor_frames(kind, frames, direction)` gives three
/// `vec3(x, y, weight)`. Self-contained.
pub const IMPOSTOR_FRAMES_WGSL: &str = r#"
fn imp_sign(v: f32) -> f32 {
    return select(1.0, -1.0, v < 0.0);
}

// Where `direction` falls on the grid, each coordinate 0 to 1. Layout 0 is the sphere, 1 the
// hemisphere.
fn imp_direction_to_grid(kind: u32, direction: vec3<f32>) -> vec2<f32> {
    var d = direction;
    if (kind == 1u && d.y < 0.0) {
        d.y = 0.0;
    }
    let sum = abs(d.x) + abs(d.y) + abs(d.z);
    if (sum <= 0.0) {
        d = vec3<f32>(0.0, 1.0, 0.0);
    } else {
        d = d / sum;
    }
    var s: vec2<f32>;
    if (kind == 0u) {
        if (d.y < 0.0) {
            s = vec2<f32>((1.0 - abs(d.z)) * imp_sign(d.x), (1.0 - abs(d.x)) * imp_sign(d.z));
        } else {
            s = vec2<f32>(d.x, d.z);
        }
    } else {
        s = vec2<f32>(d.x + d.z, d.x - d.z);
    }
    return clamp(s * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
}

// The three frames nearest `direction` and their weights: the corners of its grid triangle.
fn impostor_frames(kind: u32, frames: u32, direction: vec3<f32>) -> array<vec3<f32>, 3> {
    let n = max(frames, 2u);
    let last = f32(n - 1u);
    let g = imp_direction_to_grid(kind, direction) * last;
    let cx = min(u32(max(floor(g.x), 0.0)), n - 2u);
    let cy = min(u32(max(floor(g.y), 0.0)), n - 2u);
    let fx = clamp(g.x - f32(cx), 0.0, 1.0);
    let fy = clamp(g.y - f32(cy), 0.0, 1.0);
    let c = vec2<f32>(f32(cx), f32(cy));
    var out: array<vec3<f32>, 3>;
    if (fx > fy) {
        out[0] = vec3<f32>(c, 1.0 - fx);
        out[1] = vec3<f32>(c + vec2<f32>(1.0, 0.0), fx - fy);
        out[2] = vec3<f32>(c + vec2<f32>(1.0, 1.0), fy);
    } else {
        out[0] = vec3<f32>(c, 1.0 - fy);
        out[1] = vec3<f32>(c + vec2<f32>(0.0, 1.0), fy - fx);
        out[2] = vec3<f32>(c + vec2<f32>(1.0, 1.0), fx);
    }
    return out;
}

// The direction of frame `f` (the grid point f / (frames - 1)), as `grid_direction`.
fn impostor_frame_direction(kind: u32, frames: u32, f: vec2<f32>) -> vec3<f32> {
    let s = clamp(f / f32(max(frames, 2u) - 1u), vec2<f32>(0.0), vec2<f32>(1.0)) * 2.0 - 1.0;
    var v: vec3<f32>;
    if (kind == 0u) {
        v = vec3<f32>(s.x, 1.0 - abs(s.x) - abs(s.y), s.y);
        if (v.y < 0.0) {
            let t = -v.y;
            v.x = v.x - imp_sign(v.x) * t;
            v.z = v.z - imp_sign(v.z) * t;
        }
    } else {
        let p = vec2<f32>((s.x + s.y) * 0.5, (s.x - s.y) * 0.5);
        v = vec3<f32>(p.x, 1.0 - abs(p.x) - abs(p.y), p.y);
    }
    return normalize(v);
}

// `[right, up, forward]` of a frame seen along `direction`, as `frame_basis`.
fn impostor_frame_basis(direction: vec3<f32>) -> mat3x3<f32> {
    let forward = normalize(direction);
    var reference = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(forward.y) > 0.999) {
        reference = vec3<f32>(0.0, 0.0, -1.0);
    }
    let right = normalize(cross(reference, forward));
    let up = cross(forward, right);
    return mat3x3<f32>(right, up, forward);
}
"#;

/// The draw's common part: group 2 holds the impostor's parameters, atlases and sampler; the
/// placements follow in one of two fetches ([`IMPOSTOR_FETCH_CPU_WGSL`],
/// [`IMPOSTOR_FETCH_POOL_WGSL`]), which give the vertex stage a [`Placement`] and nothing else.
const IMPOSTOR_HEAD_WGSL: &str = r#"
struct ImpostorParams {
    // frames, layout, frame texels, levels
    info: vec4<u32>,
    // bounds centre and radius, object space
    bounds: vec4<f32>,
};
@group(2) @binding(0) var<uniform> imp: ImpostorParams;
@group(2) @binding(1) var albedo_atlas: texture_2d<f32>;
@group(2) @binding(2) var normal_atlas: texture_2d<f32>;
@group(2) @binding(3) var surface_atlas: texture_2d<f32>;
@group(2) @binding(4) var atlas_sampler: sampler;

// One placement as drawn: the bounds' centre from the scene origin, the world radius, the
// rotation, the scale, the group's opacity and its tint (CHAR-26).
struct Placement {
    centre: vec3<f32>,
    radius: f32,
    rotation: vec4<f32>,
    scale: vec3<f32>,
    opacity: f32,
    tint: vec3<f32>,
};
"#;

/// The segment table both the pool's fetch and the GPU cull read: per segment slot, the group's
/// origin from the scene origin, its opacity, its range, its flags and its impostor's index
/// among this frame's drawn impostors. Slot 0 is never drawn (opacity 0).
const IMPOSTOR_SEGMENT_WGSL: &str = r#"
struct Segment {
    offset: vec3<f32>,
    opacity: f32,
    min_distance: f32,
    max_distance: f32,
    flags: u32,
    kind: u32,
    tint: vec3<f32>,
};
const SEG_SHADOWS: u32 = 1u;
const SEG_ORTHO: u32 = 2u;
const SEG_RANGED: u32 = 4u;
"#;

/// The CPU path's placements: four `vec4`s each, written each frame by the CPU cull.
const IMPOSTOR_FETCH_CPU_WGSL: &str = r#"
// Four per placement: [centre (origin-relative), world radius], rotation (x y z w),
// [scale, opacity], [tint, 0].
@group(2) @binding(5) var<storage, read> placements: array<vec4<f32>>;

fn fetch_placement(i: u32) -> Placement {
    let c = placements[i * 4u];
    let s = placements[i * 4u + 2u];
    return Placement(c.xyz, c.w, placements[i * 4u + 1u], s.xyz, s.w, placements[i * 4u + 3u].xyz);
}
"#;

/// The GPU path's placements: the view's visible list names pool entries, each of which names
/// its segment.
const IMPOSTOR_FETCH_POOL_WGSL: &str = r#"
@group(2) @binding(5) var<storage, read> visible: array<u32>;
// Three per entry: [centre from the group's origin, world radius], rotation, [scale, segment].
@group(2) @binding(6) var<storage, read> pool: array<vec4<f32>>;
@group(2) @binding(7) var<storage, read> segments: array<Segment>;

fn fetch_placement(i: u32) -> Placement {
    let e = visible[i];
    let c = pool[e * 3u];
    let s = pool[e * 3u + 2u];
    let seg = segments[bitcast<u32>(s.w)];
    return Placement(c.xyz + seg.offset, c.w, pool[e * 3u + 1u], s.xyz, seg.opacity, seg.tint);
}
"#;

/// The instances the instance cull handed over (GEOM-24): the view's hand-over buffer names
/// GPU scene slots, whose transforms give the placement (rotation and scale taken apart from
/// the affine rows; a mirroring transform flips the scale's x).
const IMPOSTOR_FETCH_SCENE_WGSL: &str = r#"
@group(2) @binding(5) var<storage, read> handover: array<u32>;

// The rotation of an orthonormal, right-handed basis `m`.
fn quat_from_basis(m: mat3x3<f32>) -> vec4<f32> {
    let t = m[0].x + m[1].y + m[2].z;
    if (t > 0.0) {
        let s = sqrt(t + 1.0) * 2.0;
        return vec4<f32>((m[1].z - m[2].y) / s, (m[2].x - m[0].z) / s, (m[0].y - m[1].x) / s, 0.25 * s);
    }
    if (m[0].x > m[1].y && m[0].x > m[2].z) {
        let s = sqrt(1.0 + m[0].x - m[1].y - m[2].z) * 2.0;
        return vec4<f32>(0.25 * s, (m[1].x + m[0].y) / s, (m[2].x + m[0].z) / s, (m[1].z - m[2].y) / s);
    }
    if (m[1].y > m[2].z) {
        let s = sqrt(1.0 + m[1].y - m[0].x - m[2].z) * 2.0;
        return vec4<f32>((m[1].x + m[0].y) / s, 0.25 * s, (m[2].y + m[1].z) / s, (m[2].x - m[0].z) / s);
    }
    let s = sqrt(1.0 + m[2].z - m[0].x - m[1].y) * 2.0;
    return vec4<f32>((m[2].x + m[0].z) / s, (m[2].y + m[1].z) / s, 0.25 * s, (m[0].y - m[1].x) / s);
}

fn fetch_placement(i: u32) -> Placement {
    // A slot, or a fading instance's draw entry with the impostor's share (GEOM-25).
    let word = handover[i];
    let slot = draw_slot(word);
    let fade = draw_fade(word);
    let m = instance_transform(slot);
    let r0 = m.r0;
    let r1 = m.r1;
    let r2 = m.r2;
    let c0 = vec3<f32>(r0.x, r1.x, r2.x);
    let c1 = vec3<f32>(r0.y, r1.y, r2.y);
    let c2 = vec3<f32>(r0.z, r1.z, r2.z);
    var s = vec3<f32>(length(c0), length(c1), length(c2));
    if (dot(cross(c0, c1), c2) < 0.0) {
        s.x = -s.x;
    }
    let q = quat_from_basis(mat3x3<f32>(c0 / s.x, c1 / s.y, c2 / s.z));
    let centre = affine_point(r0, r1, r2, imp.bounds.xyz);
    let radius = imp.bounds.w * max(abs(s.x), max(s.y, s.z));
    return Placement(centre, radius, q, s, select(1.0, f32(fade) / 16.0, fade != 0u), vec3<f32>(1.0));
}
"#;

/// The draw's vertex and fragment stages, shared by every fetch.
const IMPOSTOR_WGSL: &str = r#"
fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn quat_inverse_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return quat_rotate(vec4<f32>(-q.xyz, q.w), v);
}

struct ImpOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // The placement, as `Placement` holds it: [centre, radius], rotation, [scale, opacity].
    @location(1) @interpolate(flat) p_centre: vec4<f32>,
    @location(2) @interpolate(flat) p_rotation: vec4<f32>,
    @location(3) @interpolate(flat) p_scale: vec4<f32>,
    @location(4) @interpolate(flat) frame0: vec3<f32>,
    @location(5) @interpolate(flat) frame1: vec3<f32>,
    @location(6) @interpolate(flat) frame2: vec3<f32>,
    @location(7) @interpolate(flat) lod: f32,
    // The group's tint (CHAR-26), multiplying the albedo in the G-buffer only.
    @location(8) @interpolate(flat) p_tint: vec3<f32>,
};

fn placement_of(in: ImpOut) -> Placement {
    return Placement(in.p_centre.xyz, in.p_centre.w, in.p_rotation, in.p_scale.xyz, in.p_scale.w, in.p_tint);
}

// The object-space point of a world point of placement `p`.
fn to_object(p: Placement, world: vec3<f32>) -> vec3<f32> {
    return quat_inverse_rotate(p.rotation, world - p.centre) / p.scale + imp.bounds.xyz;
}

fn to_world(p: Placement, local: vec3<f32>) -> vec3<f32> {
    return p.centre + quat_rotate(p.rotation, (local - imp.bounds.xyz) * p.scale);
}

// Six vertices a placement, `vertex_index / 6` its index in the draw's placements: a draw
// needs no first instance, so the GPU path's indirect draws work on every adapter.
@vertex
fn vs_impostor(@builtin(vertex_index) vertex: u32) -> ImpOut {
    var out: ImpOut;
    let pl = fetch_placement(vertex / 6u);
    let centre = pl.centre;
    let radius = pl.radius;
    // A quad through the centre facing the camera, wide enough to hold the sphere's outline.
    var to_cam = u_view.camera_pos.xyz - centre;
    if (u_view.camera_pos.w <= 0.0) {
        to_cam = vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
    }
    let dist = max(length(to_cam), 1e-4);
    let forward = to_cam / dist;
    var reference = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(forward.y) > 0.999) {
        reference = vec3<f32>(0.0, 0.0, -1.0);
    }
    let right = normalize(cross(reference, forward));
    let up = cross(forward, right);
    var half = radius * 1.05;
    if (u_view.camera_pos.w > 0.0) {
        half = radius * dist / sqrt(max(dist * dist - radius * radius, 1e-6)) * 1.05;
    }
    let corner = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    )[vertex % 6u];
    let world = centre + (right * corner.x + up * corner.y) * half;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.p_centre = vec4<f32>(pl.centre, pl.radius);
    out.p_rotation = pl.rotation;
    out.p_scale = vec4<f32>(pl.scale, pl.opacity);
    out.p_tint = pl.tint;
    // The frames around the direction to the camera, in the object's space.
    var eye = u_view.camera_pos.xyz;
    if (u_view.camera_pos.w <= 0.0) {
        eye = centre + forward * radius * 4.0;
    }
    let local_eye = to_object(pl, eye);
    let frames = impostor_frames(imp.info.y, imp.info.x, local_eye - imp.bounds.xyz);
    out.frame0 = frames[0];
    out.frame1 = frames[1];
    out.frame2 = frames[2];
    // The level whose texels are about a pixel: the sphere's diameter in pixels against a
    // frame's texels.
    // An orthographic view (a shadow view) has a pixel size of its own, at any distance.
    var px = 2.0 * radius * u_view.jitter.z;
    if (u_view.camera_pos.w > 0.0) {
        px = px / max(dist - radius, 1e-3);
    }
    out.lod = clamp(log2(f32(imp.info.z) / max(px, 1e-3)), 0.0, f32(imp.info.w) - 1.0);
    return out;
}

struct FrameHit {
    // rgb albedo, coverage
    albedo: vec4<f32>,
    normal: vec3<f32>,
    surface: vec3<f32>,
    // The surface point, object space.
    point: vec3<f32>,
};

// Frame `f` of the atlas at `uv` within the frame, at the vertex's level.
fn atlas_uv(f: vec2<f32>, uv: vec2<f32>, lod: f32) -> vec2<f32> {
    let px = max(f32(imp.info.z >> u32(lod)), 4.0);
    let inset = clamp(uv, vec2<f32>(0.5 / px), vec2<f32>(1.0 - 0.5 / px));
    return (f + inset) / f32(imp.info.x);
}

// Where the ray `o + t r` (object space) meets frame `f`'s view of the surface: on the frame's
// plane, then once more on the plane at the depth the frame holds there.
fn read_frame(f: vec2<f32>, o: vec3<f32>, r: vec3<f32>, lod: f32) -> FrameHit {
    let basis = impostor_frame_basis(impostor_frame_direction(imp.info.y, imp.info.x, f));
    let centre = imp.bounds.xyz;
    let radius = imp.bounds.w;
    let along = dot(r, basis[2]);
    let denom = select(along, -1e-4, abs(along) < 1e-4);
    var t = dot(centre - o, basis[2]) / denom;
    var p = o + r * t;
    var uv = vec2<f32>(dot(p - centre, basis[0]), -dot(p - centre, basis[1])) / radius * 0.5 + 0.5;
    let first = textureSampleLevel(surface_atlas, atlas_sampler, atlas_uv(f, uv, lod), lod);
    let z = (first.r - 0.5) * 2.0 * radius;
    t = (dot(centre - o, basis[2]) + z) / denom;
    p = o + r * t;
    uv = vec2<f32>(dot(p - centre, basis[0]), -dot(p - centre, basis[1])) / radius * 0.5 + 0.5;
    let at = atlas_uv(f, uv, lod);
    var hit: FrameHit;
    hit.albedo = textureSampleLevel(albedo_atlas, atlas_sampler, at, lod);
    let outside = any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0));
    if (outside) {
        hit.albedo.a = 0.0;
    }
    let nm = textureSampleLevel(normal_atlas, atlas_sampler, at, lod).xy * 2.0 - 1.0;
    let nz = sqrt(max(1.0 - dot(nm, nm), 0.0));
    hit.normal = basis * vec3<f32>(nm, nz);
    hit.surface = textureSampleLevel(surface_atlas, atlas_sampler, at, lod).rgb;
    hit.point = centre + basis[0] * dot(p - centre, basis[0]) + basis[1] * dot(p - centre, basis[1])
        + basis[2] * (hit.surface.r - 0.5) * 2.0 * radius;
    return hit;
}

// A screen-door threshold in 0..1 for the pixel: the scene's, so a cross-fading mesh keeps
// exactly the pixels this drops (GEOM-25).
fn door(pixel: vec2<f32>) -> f32 {
    return screen_door(pixel);
}

struct ImpGBuffer {
    @location(0) albedo: vec4<f32>,
    @location(1) normal_material: vec4<f32>,
    @location(2) emissive: vec4<f32>,
    @location(3) motion: vec2<f32>,
    @location(4) ids: u32,
    @builtin(frag_depth) depth: f32,
};

// The blended surface a pixel of a placement shows: what the G-buffer and the shadow pass
// both draw. `covered` is false where the frames hold less than half coverage.
struct ImpSurface {
    covered: bool,
    albedo: vec3<f32>,
    // World space.
    normal: vec3<f32>,
    surface: vec3<f32>,
    // World space, from the scene origin.
    world: vec3<f32>,
};

fn impostor_surface(in: ImpOut) -> ImpSurface {
    let p = placement_of(in);
    var out: ImpSurface;
    // The view ray through the pixel, in the object's space.
    var origin = u_view.camera_pos.xyz;
    var dir = normalize(in.world - u_view.camera_pos.xyz);
    if (u_view.camera_pos.w <= 0.0) {
        dir = -vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
        origin = in.world - dir * p.radius * 4.0;
    }
    let o = to_object(p, origin);
    let r = normalize(to_object(p, origin + dir) - o);
    let frames = array<vec3<f32>, 3>(in.frame0, in.frame1, in.frame2);
    var albedo = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    var surface = vec3<f32>(0.0);
    var point = vec3<f32>(0.0);
    var coverage = 0.0;
    var weight = 0.0;
    for (var k = 0u; k < 3u; k = k + 1u) {
        let w = frames[k].z;
        if (w <= 0.0) {
            continue;
        }
        let hit = read_frame(frames[k].xy, o, r, in.lod);
        let a = w * hit.albedo.a;
        coverage = coverage + a;
        weight = weight + w;
        albedo = albedo + hit.albedo.rgb * a;
        normal = normal + hit.normal * a;
        surface = surface + hit.surface * a;
        point = point + hit.point * a;
    }
    coverage = coverage / max(weight, 1e-6);
    out.covered = coverage >= 0.5;
    let total = max(coverage * weight, 1e-6);
    out.albedo = albedo / total;
    out.surface = surface / total;
    // The normal back into world space: the inverse scale, then the rotation.
    out.normal = normalize(quat_rotate(p.rotation, normalize(normal / total) / p.scale));
    out.world = to_world(p, point / total);
    return out;
}

// Whether the pixel is dropped by its group's screen-door fade.
fn faded_out(in: ImpOut) -> bool {
    let opacity = in.p_scale.w;
    return opacity < 1.0 && opacity <= door(in.clip.xy);
}

@fragment
fn fs_impostor(in: ImpOut) -> ImpGBuffer {
    if (faded_out(in)) {
        discard;
    }
    let s = impostor_surface(in);
    if (!s.covered) {
        discard;
    }
    let clip = u_view.view_proj * vec4<f32>(s.world, 1.0);
    let prev = u_view.prev_view_proj * vec4<f32>(s.world, 1.0);
    var out: ImpGBuffer;
    out.albedo = vec4<f32>(s.albedo * in.p_tint, 1.0);
    out.normal_material = vec4<f32>(oct_encode(s.normal), s.surface.g, s.surface.b);
    // The standard model (word 0), no emission.
    // No instance to ask what the weather may lay here: water and snow, but no puddles, since a
    // treetop faces up (`PARAM_NO_PUDDLES`, ENV-35).
    out.emissive = vec4<f32>(0.0, 0.0, 0.0, gb_model_word(0u, 64u));
    out.motion = (clip.xy / clip.w - prev.xy / prev.w) * vec2<f32>(0.5, -0.5);
    // No GPU scene instance: 0, as other feature-drawn surfaces write.
    out.ids = 0u;
    out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    return out;
}

// A shadow view: the same surface's depth, moved away from the light by a bias in the view's
// texels. A fragment that writes its depth gets no raster bias, so the bias is here: a
// constant part and a part that grows as the surface turns from the light, as a mesh's
// slope-scaled raster bias does.
@fragment
fn fs_impostor_shadow(in: ImpOut) -> @builtin(frag_depth) f32 {
    if (faded_out(in)) {
        discard;
    }
    let s = impostor_surface(in);
    if (!s.covered) {
        discard;
    }
    let camera = u_view.camera_pos;
    var travel = -vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
    var texel = 1.0 / max(u_view.jitter.z, 1e-6);
    if (camera.w > 0.0) {
        travel = normalize(s.world - camera.xyz);
        // A perspective view's pixels per metre are at one metre (a spot map or a cube face
        // of lighting's, LGT-19): a texel at the surface is that far times its distance.
        texel = texel * length(s.world - camera.xyz);
    }
    let facing = clamp(abs(dot(s.normal, travel)), 0.05, 1.0);
    let slope = min(sqrt(max(1.0 - facing * facing, 0.0)) / facing, 10.0);
    let bias = texel * (IMP_SHADOW_CONSTANT_TEXELS + IMP_SHADOW_SLOPE_TEXELS * slope);
    let clip = u_view.view_proj * vec4<f32>(s.world + travel * bias, 1.0);
    return clamp(clip.z / clip.w, 0.0, 1.0);
}
"#;

/// The GPU cull of pooled placements: one thread a pool entry, per view. A kept placement adds
/// six vertices to its impostor's draw and writes its entry into the draw's region of the
/// visible list. Follows the view prelude, the segment table and the HZB test.
const IMPOSTOR_CULL_WGSL: &str = r#"
struct ImpCullParams {
    // Pool entries to test.
    count: u32,
    flags: u32,
    hzb_mips: u32,
    // Threads in a dispatch row.
    row: u32,
    // Unread since POST-18: the occlusion test maps NDC with `u_view`'s render sizes.
    hzb_width: f32,
    hzb_height: f32,
    kinds: u32,
    pad: u32,
};
@group(1) @binding(0) var<uniform> params: ImpCullParams;
@group(1) @binding(1) var<storage, read> pool: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read> segments: array<Segment>;
// Per drawn impostor, a non-indexed indirect draw: vertex count, instance count, first vertex,
// first instance. The first vertex is six times the start of the impostor's region.
@group(1) @binding(3) var<storage, read_write> args: array<atomic<u32>>;
@group(1) @binding(4) var<storage, read_write> visible: array<u32>;
// Tested, frustum culled, distance culled, occlusion culled, drawn.
@group(1) @binding(5) var<storage, read_write> stats: array<atomic<u32>>;
@group(1) @binding(6) var hzb: texture_2d<f32>;

const CULL_HZB: u32 = 1u;
const CULL_SHADOW: u32 = 2u;

@compute @workgroup_size(64)
fn impostor_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x + gid.y * params.row;
    if (i >= params.count) {
        return;
    }
    let c = pool[i * 3u];
    let seg = segments[bitcast<u32>(pool[i * 3u + 2u].w)];
    // A free entry names slot 0, which is never drawn; so does a group faded out.
    if (seg.opacity <= 0.0) {
        return;
    }
    // The CPU cull's rules: a ranged group casts only when its range says, and an orthographic
    // main view draws no ranged group.
    let shadow = (params.flags & CULL_SHADOW) != 0u;
    let perspective = u_view.camera_pos.w > 0.0;
    if (shadow) {
        if ((seg.flags & SEG_SHADOWS) == 0u) {
            return;
        }
    } else if (!perspective && (seg.flags & SEG_ORTHO) == 0u) {
        return;
    }
    atomicAdd(&stats[0], 1u);
    let centre = c.xyz + seg.offset;
    let r = c.w;
    for (var k = 0u; k < 6u; k = k + 1u) {
        let p = u_view.planes[k];
        if (dot(p.xyz, centre) + p.w < -r) {
            atomicAdd(&stats[1], 1u);
            return;
        }
    }
    if (!shadow && perspective && (seg.flags & SEG_RANGED) != 0u) {
        let d = length(centre - u_view.camera_pos.xyz);
        if (d < seg.min_distance || (seg.max_distance > 0.0 && d >= seg.max_distance)) {
            atomicAdd(&stats[2], 1u);
            return;
        }
    }
    if ((params.flags & CULL_HZB) != 0u && occluded(centre, r)) {
        atomicAdd(&stats[3], 1u);
        return;
    }
    atomicAdd(&stats[4], 1u);
    let n = atomicAdd(&args[seg.kind * 4u], 6u) / 6u;
    let region = atomicLoad(&args[seg.kind * 4u + 2u]) / 6u;
    visible[region + n] = i;
}
"#;

/// One impostor on the GPU.
struct GpuImpostor {
    textures: [Texture; 3],
    params: Buffer,
}

struct Gpu {
    pipeline: PipelineHandle,
    /// Depth only, for shadow views.
    shadow_pipeline: PipelineHandle,
    layout: BindGroupLayout,
    /// The same stages over the pool ([`IMPOSTOR_FETCH_POOL_WGSL`]).
    pool_pipeline: PipelineHandle,
    pool_shadow_pipeline: PipelineHandle,
    pool_layout: BindGroupLayout,
    /// The same stages over handed-over GPU scene instances ([`IMPOSTOR_FETCH_SCENE_WGSL`]),
    /// with the CPU path's layout.
    scene_pipeline: PipelineHandle,
    scene_shadow_pipeline: PipelineHandle,
    cull: PipelineHandle,
    cull_layout: BindGroupLayout,
    /// Bound in place of the HZB where there is none.
    dummy_hzb: Texture,
    sampler: Sampler,
    impostors: BTreeMap<ImpostorId, GpuImpostor>,
    /// This frame's placements over every view, grown when a frame needs more.
    instances: Option<(Buffer, u64)>,
}

/// A run of one impostor in a pooled group: its segment slot, the impostor, its placements.
type Run = (u32, ImpostorId, u32);

/// One group resident in the GPU pool.
struct Resident {
    /// The group's version when written.
    version: u64,
    start: u32,
    len: u32,
    /// Its runs of one impostor each: segment slot, impostor, placements.
    segments: Vec<Run>,
}

/// The placements of the groups culled on the GPU, 48 bytes an entry
/// ([`IMPOSTOR_FETCH_POOL_WGSL`]), written only when a group changes.
#[derive(Default)]
struct Pool {
    buffer: Option<Buffer>,
    /// Entries the buffer holds.
    capacity: u32,
    /// Entries in use or free from the start: what the cull dispatches over.
    end: u32,
    /// Free ranges below `end`, by start.
    free: BTreeMap<u32, u32>,
    groups: BTreeMap<(u32, u64), Resident>,
    /// Groups left on the CPU path because the pool would pass the binding, at their version.
    overflow: BTreeMap<(u32, u64), u64>,
    /// The last segment slot handed out; slot 0 is never drawn.
    next_slot: u32,
    free_slots: Vec<u32>,
    segments: Option<(Buffer, u64)>,
    /// Groups written, for the counter.
    writes: u64,
}

impl Pool {
    fn take_slot(&mut self) -> u32 {
        self.free_slots.pop().unwrap_or_else(|| {
            self.next_slot += 1;
            self.next_slot
        })
    }

    /// A range of `len` entries: the first free one that fits, or past the end.
    fn allocate(&mut self, len: u32) -> Option<u32> {
        let found = self
            .free
            .iter()
            .find(|(_, n)| **n >= len)
            .map(|(s, n)| (*s, *n));
        if let Some((start, n)) = found {
            self.free.remove(&start);
            if n > len {
                self.free.insert(start + len, n - len);
            }
            return Some(start);
        }
        let end = self.end.checked_add(len)?;
        if end > self.capacity {
            return None;
        }
        let start = self.end;
        self.end = end;
        Some(start)
    }

    /// Returns a range, joined with its free neighbours; a free range at the end shortens it.
    fn release(&mut self, start: u32, len: u32) {
        let (mut start, mut len) = (start, len);
        if let Some((&s, &n)) = self.free.range(..start).next_back()
            && s + n == start
        {
            self.free.remove(&s);
            start = s;
            len += n;
        }
        if let Some(n) = self.free.remove(&(start + len)) {
            len += n;
        }
        if start + len >= self.end {
            self.end = start;
        } else {
            self.free.insert(start, len);
        }
    }

    /// Takes `key` out of the pool: its range zeroed (slot 0, never drawn) and freed, its
    /// slots freed.
    fn evict(&mut self, device: &Device, key: (u32, u64)) {
        let Some(r) = self.groups.remove(&key) else {
            return;
        };
        if let Some(buffer) = self.buffer {
            let zeros = vec![0u8; r.len as usize * POOL_STRIDE as usize];
            let _ = device.write_buffer(buffer, u64::from(r.start) * POOL_STRIDE, &zeros);
        }
        self.release(r.start, r.len);
        self.free_slots.extend(r.segments.iter().map(|s| s.0));
    }

    /// Writes `group` at `start`, sorted into runs of one impostor, with `slots` for its runs.
    fn write(
        &mut self,
        device: &Device,
        group: &Group,
        impostors: &BTreeMap<ImpostorId, Arc<Impostor>>,
        start: u32,
        slots: &[Run],
    ) {
        let Some(buffer) = self.buffer else {
            return;
        };
        let mut order: Vec<&ImpostorPlacement> = group.placements.iter().collect();
        order.sort_by_key(|p| p.impostor);
        let mut bytes = Vec::with_capacity(order.len() * POOL_STRIDE as usize);
        for p in order {
            let Some(impostor) = impostors.get(&p.impostor) else {
                continue;
            };
            let slot = slots.iter().find(|s| s.1 == p.impostor).map_or(0, |s| s.0);
            let (c, radius) = p.sphere(impostor, group.origin);
            let r = p.rotation;
            for v in [
                c.x,
                c.y,
                c.z,
                radius,
                r.x,
                r.y,
                r.z,
                r.w,
                p.scale.x,
                p.scale.y,
                p.scale.z,
                f32::from_bits(slot),
            ] {
                bytes.extend(v.to_le_bytes());
            }
        }
        if device
            .write_buffer(buffer, u64::from(start) * POOL_STRIDE, &bytes)
            .is_ok()
        {
            self.writes += 1;
        }
    }

    /// Placements resident, over every group.
    fn placements(&self) -> u64 {
        self.groups.values().map(|r| u64::from(r.len)).sum()
    }
}

/// What this frame's GPU cull draws: the pool, the segment table, and per drawn impostor its
/// region of the visible list.
#[derive(Clone)]
struct GpuFrame {
    pool: Buffer,
    segments: Buffer,
    /// Pool entries the cull tests.
    entries: u32,
    /// Per drawn impostor, in index order: the impostor, its region's start and length.
    kinds: Vec<(ImpostorId, u32, u32)>,
    /// Entries of the visible list: the regions' total.
    total: u32,
}

/// Counts from the frames so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpostorCounters {
    /// Placements the CPU path drew, summed over views and frames.
    pub drawn: u64,
    /// Placements outside a view's frustum on the CPU path, summed over views and frames.
    pub culled: u64,
    /// Impostors whose atlases were uploaded.
    pub uploads: u64,
    /// Placements the CPU path drew into shadow views, summed over views and frames.
    pub shadow_drawn: u64,
    /// Placements outside a shadow view's frustum on the CPU path, summed over views and
    /// frames.
    pub shadow_culled: u64,
    /// Placements of ranged groups ([`ImpostorRange`]) inside a main view's frustum but out of
    /// their range on the CPU path, summed over views and frames.
    pub distance_culled: u64,
    /// Placements resident in the GPU pool now (GEOM-23); the GPU cull's own counts are read
    /// with [`ImpostorFeature::gpu_stats`].
    pub gpu_placements: u64,
    /// Groups written into the pool since the start.
    pub gpu_group_uploads: u64,
    /// Groups big enough for the pool left on the CPU path because the pool would pass the
    /// device's storage binding, now.
    pub gpu_overflow: u64,
}

/// One view's GPU cull results from the last frame that culled it (GEOM-23).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpostorCullStats {
    /// Pool placements the view considered: drawn at all in it (opacity above 0, and in
    /// shadow views a group that casts).
    pub tested: u32,
    pub frustum_culled: u32,
    /// Inside the frustum, out of their group's range (main perspective views).
    pub distance_culled: u32,
    /// Behind last frame's depth (main views, with the culling feature's HZB).
    pub occlusion_culled: u32,
    pub drawn: u32,
}

/// A shared handle to read the GPU cull's per-view results ([`ImpostorFeature::gpu_stats`]).
#[derive(Clone, Default)]
pub struct ImpostorStatsReader(Arc<Mutex<HashMap<ViewId, Buffer>>>);

impl ImpostorStatsReader {
    /// Reads `view`'s counts back, waiting for the GPU. For tests and tools.
    pub fn read(&self, device: &Device, view: ViewId) -> Option<ImpostorCullStats> {
        let buffer = *self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&view)?;
        let bytes = device.read_buffer(buffer, 0, CULL_STATS_WORDS * 4).ok()?;
        let (words, _) = bytes.as_chunks::<4>();
        let w: Vec<u32> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
        Some(ImpostorCullStats {
            tested: w[0],
            frustum_culled: w[1],
            distance_culled: w[2],
            occlusion_culled: w[3],
            drawn: w[4],
        })
    }
}

/// Draws [`Impostors`]' placements into each main view's G-buffer and each shadow view's depth.
pub struct ImpostorFeature {
    impostors: Impostors,
    enabled: bool,
    shadows: bool,
    gpu: Option<Gpu>,
    /// Placement bytes written this frame, so views share the buffer.
    cursor: u64,
    /// Bytes the frame's views asked for; the buffer grows to it before the next frame.
    wanted: u64,
    /// Placements of the groups on the CPU path that are drawn at all, this frame.
    cpu_placements: u64,
    counters: ImpostorCounters,
    /// Groups of at least this many placements are culled on the GPU.
    gpu_min: u32,
    /// Test pooled placements against the culling feature's HZB in main views.
    occlusion: bool,
    pool: Pool,
    frame: Option<GpuFrame>,
    stats: ImpostorStatsReader,
    /// Per view: the GPU cull's parameters.
    cull_params: HashMap<ViewId, Buffer>,
    /// At most this many pool entries below the device's binding ([`Self::with_pool_entries`]).
    pool_entries: Option<u32>,
}

impl ImpostorFeature {
    pub const NAME: &'static str = "geometry.impostors";

    pub fn new(impostors: Impostors) -> Self {
        Self {
            impostors,
            enabled: true,
            shadows: true,
            gpu: None,
            cursor: 0,
            wanted: 0,
            cpu_placements: 0,
            counters: ImpostorCounters::default(),
            gpu_min: GPU_CULL_MIN_PLACEMENTS,
            occlusion: true,
            pool: Pool::default(),
            frame: None,
            stats: ImpostorStatsReader::default(),
            cull_params: HashMap::new(),
            pool_entries: None,
        }
    }

    /// Bounds the pool at `entries` placements below the device's storage binding, so a test
    /// reaches the bound with a small group.
    #[doc(hidden)]
    pub fn with_pool_entries(mut self, entries: u32) -> Self {
        self.pool_entries = Some(entries);
        self
    }

    /// Culls groups of at least `placements` placements on the GPU ([`GPU_CULL_MIN_PLACEMENTS`]
    /// by default): 0 is every group, `u32::MAX` none, which leaves the CPU path alone.
    pub fn with_gpu_cull_min(mut self, placements: u32) -> Self {
        self.gpu_min = placements;
        self
    }

    /// Leaves out the GPU cull's HZB test. For tests and tools.
    pub fn without_occlusion(mut self) -> Self {
        self.occlusion = false;
        self
    }

    /// The handle to read each view's GPU cull results through ([`ImpostorCullStats`]).
    pub fn gpu_stats(&self) -> ImpostorStatsReader {
        self.stats.clone()
    }

    pub fn counters(&self) -> ImpostorCounters {
        ImpostorCounters {
            gpu_placements: self.pool.placements(),
            gpu_group_uploads: self.pool.writes,
            gpu_overflow: self.pool.overflow.len() as u64,
            ..self.counters
        }
    }

    /// Whether `group` belongs in the pool: big enough, and every impostor it places uploaded.
    fn pooled(gpu_min: u32, group: &Group, uploaded: &BTreeMap<ImpostorId, GpuImpostor>) -> bool {
        gpu_min != u32::MAX
            && !group.placements.is_empty()
            && group.placements.len() as u64 >= u64::from(gpu_min)
            && group
                .placements
                .iter()
                .all(|p| uploaded.contains_key(&p.impostor))
    }

    /// Brings the pool up to date with the table and writes this frame's segment table: groups
    /// that changed or left are evicted, new and changed ones written, and nothing else is
    /// touched. The CPU work is per group, never per placement, unless a group changed.
    fn prepare_pool(&mut self, device: &Device, origin: WorldPos) -> Result<(), RenderError> {
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        // The cull needs compute; without it every group stays on the CPU path.
        let gpu_min = if device.caps().compute {
            self.gpu_min
        } else {
            u32::MAX
        };
        let table = self.impostors.lock();
        // Groups that changed, left, or no longer belong.
        let stale: Vec<(u32, u64)> = self
            .pool
            .groups
            .iter()
            .filter(|(key, r)| {
                table.groups.get(key).is_none_or(|g| {
                    g.version != r.version || !Self::pooled(gpu_min, g, &gpu.impostors)
                })
            })
            .map(|(key, _)| *key)
            .collect();
        // Room freed: groups left out for want of it try again.
        if !stale.is_empty() {
            self.pool.overflow.clear();
        }
        for key in stale {
            self.pool.evict(device, key);
        }
        self.pool
            .overflow
            .retain(|key, version| table.groups.get(key).is_some_and(|g| g.version == *version));
        // Groups to write.
        let new: Vec<(u32, u64)> = table
            .groups
            .iter()
            .filter(|(key, g)| {
                !self.pool.groups.contains_key(key)
                    && !self.pool.overflow.contains_key(key)
                    && Self::pooled(gpu_min, g, &gpu.impostors)
            })
            .map(|(key, _)| *key)
            .collect();
        let caps = device.caps();
        let most = (caps
            .max_storage_buffer_binding_size
            .min(caps.max_buffer_size)
            / POOL_STRIDE)
            .min(u64::from(self.pool_entries.unwrap_or(u32::MAX))) as u32;
        for key in new {
            let group = &table.groups[&key];
            let len = group.placements.len() as u32;
            let start = match self.pool.allocate(len) {
                Some(start) => start,
                None => {
                    let needed = u64::from(self.pool.end) + u64::from(len);
                    if needed > u64::from(most) {
                        self.pool.overflow.insert(key, group.version);
                        continue;
                    }
                    // Grow by doubling and write every resident group again.
                    let capacity = (needed as u32).next_power_of_two().max(1024).min(most);
                    let buffer = device.create_buffer(&BufferDesc::new(
                        "geometry.impostor.pool",
                        u64::from(capacity) * POOL_STRIDE,
                        BufferUsage::STORAGE | BufferUsage::COPY_DST,
                    ))?;
                    if let Some(old) = self.pool.buffer.replace(buffer) {
                        device.destroy_buffer(old);
                    }
                    self.pool.capacity = capacity;
                    let residents: Vec<((u32, u64), u32, Vec<Run>)> = self
                        .pool
                        .groups
                        .iter()
                        .map(|(k, r)| (*k, r.start, r.segments.clone()))
                        .collect();
                    for (k, s, slots) in residents {
                        self.pool
                            .write(device, &table.groups[&k], &table.impostors, s, &slots);
                    }
                    match self.pool.allocate(len) {
                        Some(start) => start,
                        None => {
                            self.pool.overflow.insert(key, group.version);
                            continue;
                        }
                    }
                }
            };
            // Runs of one impostor each, in impostor order.
            let mut runs: BTreeMap<ImpostorId, u32> = BTreeMap::new();
            for p in &group.placements {
                *runs.entry(p.impostor).or_default() += 1;
            }
            let slots: Vec<Run> = runs
                .into_iter()
                .map(|(id, n)| (self.pool.take_slot(), id, n))
                .collect();
            self.pool
                .write(device, group, &table.impostors, start, &slots);
            self.pool.groups.insert(
                key,
                Resident {
                    version: group.version,
                    start,
                    len,
                    segments: slots,
                },
            );
        }
        // The CPU path's placements this frame.
        self.cpu_placements = table
            .groups
            .iter()
            .filter(|(key, g)| g.opacity > 0.0 && !self.pool.groups.contains_key(key))
            .map(|(_, g)| g.placements.len() as u64)
            .sum();
        // This frame's segment table and regions.
        let mut kinds: BTreeMap<ImpostorId, u32> = BTreeMap::new();
        for r in self.pool.groups.values() {
            for (_, id, n) in &r.segments {
                *kinds.entry(*id).or_default() += n;
            }
        }
        let index: BTreeMap<ImpostorId, u32> = kinds
            .keys()
            .enumerate()
            .map(|(i, id)| (*id, i as u32))
            .collect();
        let mut regions = Vec::with_capacity(kinds.len());
        let mut total = 0u32;
        for (id, n) in &kinds {
            regions.push((*id, total, *n));
            total += n;
        }
        let (Some(pool), true) = (self.pool.buffer, total > 0) else {
            self.frame = None;
            return Ok(());
        };
        let mut bytes = vec![0u8; (self.pool.next_slot as usize + 1) * SEGMENT_BYTES as usize];
        for (key, r) in &self.pool.groups {
            let group = &table.groups[key];
            let offset = group.origin.relative_to(origin);
            let flags = group.segment_flags();
            for (slot, id, _) in &r.segments {
                let at = *slot as usize * SEGMENT_BYTES as usize;
                let words: [u32; 12] = [
                    offset.x.to_bits(),
                    offset.y.to_bits(),
                    offset.z.to_bits(),
                    group.opacity.to_bits(),
                    group.range.min_distance.to_bits(),
                    group.range.max_distance.to_bits(),
                    flags,
                    index[id],
                    group.tint[0].to_bits(),
                    group.tint[1].to_bits(),
                    group.tint[2].to_bits(),
                    0,
                ];
                for (k, w) in words.iter().enumerate() {
                    bytes[at + k * 4..at + k * 4 + 4].copy_from_slice(&w.to_le_bytes());
                }
            }
        }
        drop(table);
        let size = bytes.len() as u64;
        if self.pool.segments.is_none_or(|(_, s)| s < size) {
            if let Some((old, _)) = self.pool.segments.take() {
                device.destroy_buffer(old);
            }
            let size = size.next_power_of_two().max(256);
            let buffer = device.create_buffer(&BufferDesc::new(
                "geometry.impostor.segments",
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            self.pool.segments = Some((buffer, size));
        }
        let Some((segments, _)) = self.pool.segments else {
            return Ok(());
        };
        device.write_buffer(segments, 0, &bytes)?;
        self.frame = Some(GpuFrame {
            pool,
            segments,
            entries: self.pool.end,
            kinds: regions,
            total,
        });
        Ok(())
    }

    fn view_cull_buffers(&mut self, device: &Device, view: ViewId) -> Option<(Buffer, Buffer)> {
        let mut stats = self.stats.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let (Some(params), Some(s)) = (self.cull_params.get(&view), stats.get(&view)) {
            return Some((*params, *s));
        }
        let params = device
            .create_buffer(&BufferDesc::new(
                "geometry.impostor.cull.params",
                32,
                BufferUsage::UNIFORM,
            ))
            .ok()?;
        let s = device
            .create_buffer(&BufferDesc::new(
                "geometry.impostor.cull.stats",
                CULL_STATS_WORDS * 4,
                BufferUsage::STORAGE | BufferUsage::COPY_SRC,
            ))
            .ok()?;
        self.cull_params.insert(view, params);
        stats.insert(view, s);
        Some((params, s))
    }

    /// The CPU path for `view`: every placement of the groups not in the pool culled against
    /// the view's frustum (and range), written into the frame's shared records, one draw per
    /// impostor.
    fn cpu_draws(&mut self, view: &View, ctx: &BuildContext<'_>) -> Vec<Draw> {
        let shadow = view.kind == ViewKind::Shadow;
        let Some(gpu) = &self.gpu else {
            return Vec::new();
        };
        let Some((instances, capacity)) = gpu.instances else {
            return Vec::new();
        };
        let origin = ctx.scene.origin();
        let planes = (view.jitter_matrix() * view.view_proj(origin)).frustum_planes();
        // The visible placements, impostor by impostor: one draw each.
        let table = self.impostors.lock();
        let mut by_impostor: BTreeMap<ImpostorId, Vec<u8>> = BTreeMap::new();
        let mut culled = 0u64;
        let mut distance_culled = 0u64;
        // The camera, as the instance cull sees it: main perspective views test distance.
        let perspective = matches!(view.projection, Projection::Perspective { .. });
        let eye = view.position.relative_to(origin);
        for (key, group) in &table.groups {
            if group.opacity <= 0.0 || self.pool.groups.contains_key(key) {
                continue;
            }
            let ranged = group.range.limited();
            // Shadow views draw only a group that casts; an orthographic main view no ranged
            // group.
            if (shadow && !group.range.shadows) || (ranged && !shadow && !perspective) {
                continue;
            }
            let test_distance = ranged && !shadow;
            // Centres from the group's origin, then moved by it in f32, as the GPU path does.
            let offset = group.origin.relative_to(origin);
            for p in &group.placements {
                let Some(impostor) = table.impostors.get(&p.impostor) else {
                    continue;
                };
                let (local, radius) = p.sphere(impostor, group.origin);
                let centre = local + offset;
                let outside = planes
                    .iter()
                    .any(|q| q[0] * centre.x + q[1] * centre.y + q[2] * centre.z + q[3] < -radius);
                if outside {
                    culled += 1;
                    continue;
                }
                if test_distance && !group.range.in_range((centre - eye).length()) {
                    distance_culled += 1;
                    continue;
                }
                let bytes = by_impostor.entry(p.impostor).or_default();
                let r = p.rotation;
                for v in [
                    centre.x,
                    centre.y,
                    centre.z,
                    radius,
                    r.x,
                    r.y,
                    r.z,
                    r.w,
                    p.scale.x,
                    p.scale.y,
                    p.scale.z,
                    group.opacity,
                    group.tint[0],
                    group.tint[1],
                    group.tint[2],
                    0.0,
                ] {
                    bytes.extend(v.to_le_bytes());
                }
            }
        }
        drop(table);
        if shadow {
            self.counters.shadow_culled += culled;
        } else {
            self.counters.culled += culled;
            self.counters.distance_culled += distance_culled;
        }
        let total: u64 = by_impostor.values().map(|b| b.len() as u64).sum();
        self.wanted += total;
        let mut draws = Vec::new();
        if total == 0 || self.cursor + total > capacity {
            return draws;
        }
        for (id, bytes) in by_impostor {
            let Some(g) = gpu.impostors.get(&id) else {
                continue;
            };
            if ctx
                .device
                .write_buffer(instances, self.cursor, &bytes)
                .is_err()
            {
                continue;
            }
            let first = (self.cursor / INSTANCE_STRIDE) as u32;
            let count = (bytes.len() as u64 / INSTANCE_STRIDE) as u32;
            self.cursor += bytes.len() as u64;
            if shadow {
                self.counters.shadow_drawn += u64::from(count);
            } else {
                self.counters.drawn += u64::from(count);
            }
            draws.push(Draw::Cpu {
                resources: vec![
                    BindingResource::buffer(g.params),
                    BindingResource::Texture(g.textures[0]),
                    BindingResource::Texture(g.textures[1]),
                    BindingResource::Texture(g.textures[2]),
                    BindingResource::Sampler(gpu.sampler),
                    BindingResource::buffer(instances),
                ],
                first,
                count,
            });
        }
        draws
    }

    /// The GPU path for `view`: the cull pass over the pool at `PreDepth` into the view's
    /// draws and visible list, and one indirect draw per impostor appended to `draws`. False
    /// when nothing is pooled.
    fn pool_cull(
        &mut self,
        view: &View,
        graph: &mut RenderGraph,
        ctx: &BuildContext<'_>,
        draws: &mut Vec<Draw>,
    ) -> bool {
        let shadow = view.kind == ViewKind::Shadow;
        let Some(frame) = self.frame.clone() else {
            return false;
        };
        let Some((params, stats)) = self.view_cull_buffers(ctx.device, view.id) else {
            return false;
        };
        let Some(gpu) = &self.gpu else {
            return false;
        };
        graph.create_buffer(
            IMPOSTOR_ARGS,
            GraphBufferDesc {
                size: frame.kinds.len() as u64 * ARGS_BYTES,
            },
        );
        graph.create_buffer(
            IMPOSTOR_VISIBLE,
            GraphBufferDesc {
                size: u64::from(frame.total).max(4) * 4,
            },
        );
        // Last frame's depth, from the culling feature, in main views.
        let hzb = if !shadow && self.occlusion && ctx.creates(HZB) {
            graph
                .texture(&format!("{HZB}.previous"))
                .and_then(|t| graph.texture_desc(t).map(|d| (t, d)))
        } else {
            None
        };
        let (cull, cull_layout, dummy_hzb) = (gpu.cull, gpu.cull_layout, gpu.dummy_hzb);
        let view_layout = ctx.view_layout;
        let (pool, segments, entries) = (frame.pool, frame.segments, frame.entries);
        let regions: Vec<u32> = frame.kinds.iter().map(|k| k.1).collect();
        graph.add_pass(
            IMPOSTOR_CULL_PASS,
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: true },
            move |pass| {
                let args = pass
                    .buffer(IMPOSTOR_ARGS)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                let visible = pass
                    .buffer(IMPOSTOR_VISIBLE)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                let hzb = hzb.map(|(t, d)| (pass.read_texture(t, TextureRead::Sampled), d));
                pass.side_effect();
                Box::new(move |ctx| {
                    let (Some(args), Some(visible), Some(view_buffer)) = (
                        args.and_then(|b| ctx.buffer(b)),
                        visible.and_then(|b| ctx.buffer(b)),
                        ctx.view_uniforms(),
                    ) else {
                        return;
                    };
                    let hzb_texture = hzb.and_then(|(t, d)| {
                        let texture = ctx.texture(t)?;
                        ctx.resources.history_valid(t).then_some((texture, d))
                    });
                    let row = ROW_WORKGROUPS * 64;
                    let (mips, width, height) = hzb_texture.map_or((1, 1.0, 1.0), |(_, d)| {
                        (u32::from(d.mips), d.width as f32, d.height as f32)
                    });
                    let flags = u32::from(hzb_texture.is_some()) | if shadow { 2 } else { 0 };
                    let mut bytes = Vec::with_capacity(32);
                    for word in [entries, flags, mips, row] {
                        bytes.extend(word.to_le_bytes());
                    }
                    for value in [width, height] {
                        bytes.extend(value.to_le_bytes());
                    }
                    for word in [regions.len() as u32, 0] {
                        bytes.extend(word.to_le_bytes());
                    }
                    ctx.encoder.update_buffer(params, 0, &bytes);
                    // Each draw starts empty at six times its region's start.
                    let mut initial = Vec::with_capacity(regions.len() * 16);
                    for start in &regions {
                        for word in [0, 1, 6 * start, 0] {
                            initial.extend(word.to_le_bytes());
                        }
                    }
                    ctx.encoder.update_buffer(args, 0, &initial);
                    ctx.encoder.clear_buffer(stats, 0, None);
                    let group = BindGroupDesc::sequential(
                        IMPOSTOR_CULL_PASS,
                        cull_layout,
                        vec![
                            BindingResource::buffer(params),
                            BindingResource::buffer(pool),
                            BindingResource::buffer(segments),
                            BindingResource::buffer(args),
                            BindingResource::buffer(visible),
                            BindingResource::buffer(stats),
                            BindingResource::Texture(hzb_texture.map_or(dummy_hzb, |(t, _)| t)),
                        ],
                    );
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new(IMPOSTOR_CULL_PASS));
                    ctx.encoder.set_pipeline(cull);
                    ctx.bind_sequential(
                        0,
                        "geometry.view",
                        view_layout,
                        [BindingResource::buffer(view_buffer)],
                    );
                    ctx.bind_desc(1, &group);
                    let groups = entries.div_ceil(64).max(1);
                    let x = groups.min(ROW_WORKGROUPS);
                    ctx.encoder.dispatch(x, groups.div_ceil(x), 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        for (index, (id, _, _)) in frame.kinds.iter().enumerate() {
            let Some(g) = gpu.impostors.get(id) else {
                continue;
            };
            draws.push(Draw::Pool {
                resources: vec![
                    BindingResource::buffer(g.params),
                    BindingResource::Texture(g.textures[0]),
                    BindingResource::Texture(g.textures[1]),
                    BindingResource::Texture(g.textures[2]),
                    BindingResource::Sampler(gpu.sampler),
                    BindingResource::buffer(pool),
                    BindingResource::buffer(segments),
                ],
                index: index as u32,
            });
        }
        true
    }

    /// The instances the culling feature's cull handed to the impostor path in this view
    /// (GEOM-24): one indirect draw per impostor from the view's hand-over buffer. False when
    /// the view has none.
    fn handover_draws(&mut self, graph: &RenderGraph, draws: &mut Vec<Draw>) -> bool {
        let Some(gpu) = &self.gpu else {
            return false;
        };
        if graph.buffer(IMPOSTOR_HANDOVER).is_none() {
            return false;
        }
        let handover = self.impostors.handover();
        for (index, (id, _, _)) in handover.kinds.iter().enumerate() {
            let Some(g) = gpu.impostors.get(id) else {
                continue;
            };
            draws.push(Draw::Scene {
                resources: vec![
                    BindingResource::buffer(g.params),
                    BindingResource::Texture(g.textures[0]),
                    BindingResource::Texture(g.textures[1]),
                    BindingResource::Texture(g.textures[2]),
                    BindingResource::Sampler(gpu.sampler),
                ],
                index: index as u32,
            });
        }
        !handover.kinds.is_empty()
    }

    fn upload(device: &Device, impostor: &Impostor) -> Result<GpuImpostor, String> {
        let format = |plane: PlaneFormat, srgb: bool| match plane {
            PlaneFormat::Rgba8 if srgb => Format::Rgba8UnormSrgb,
            PlaneFormat::Rgba8 => Format::Rgba8Unorm,
            PlaneFormat::Bc7 if srgb => Format::Bc7RgbaUnormSrgb,
            PlaneFormat::Bc7 => Format::Bc7RgbaUnorm,
            PlaneFormat::Bc5 => Format::Bc5RgUnorm,
            PlaneFormat::Etc2Rgba8 if srgb => Format::Etc2Rgba8UnormSrgb,
            PlaneFormat::Etc2Rgba8 => Format::Etc2Rgba8Unorm,
            PlaneFormat::EacRg11 => Format::EacRg11Unorm,
        };
        let planes = [
            (&impostor.albedo, true, "albedo"),
            (&impostor.normal, false, "normal"),
            (&impostor.surface, false, "surface"),
        ];
        let mut textures = Vec::with_capacity(3);
        for (plane, srgb, name) in planes {
            let px = impostor.atlas_px(0);
            let mut gpu_format = format(plane.format, srgb);
            // A plane whose compression family the device lacks (BC on a phone browser, ETC2
            // on a desktop one) is decoded to RGBA8 here, as the texture upload's CPU path
            // does (APIPE-50c); the shader reads the same channels either way.
            let decoded: Option<Vec<Vec<u8>>> = (!device.caps().supports(gpu_format)).then(|| {
                gpu_format = format(PlaneFormat::Rgba8, srgb);
                plane
                    .levels
                    .iter()
                    .enumerate()
                    .map(|(level, bytes)| {
                        decode_plane_level(plane.format, impostor.atlas_px(level), bytes)
                    })
                    .collect()
            });
            let desc = TextureDesc::d2(
                format!("geometry.impostor.{name}"),
                px,
                px,
                gpu_format,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            )
            .with_mips(plane.levels.len() as u16);
            let levels: Vec<&[u8]> = match &decoded {
                Some(levels) => levels.iter().map(Vec::as_slice).collect(),
                None => plane.levels.iter().map(Vec::as_slice).collect(),
            };
            let texture = device
                .create_texture_with_levels(&desc, &levels)
                .map_err(|e| e.to_string())?;
            textures.push(texture);
        }
        let b = impostor.bounds;
        let mut bytes = Vec::with_capacity(PARAMS_BYTES as usize);
        for word in [
            u32::from(impostor.frames),
            impostor.layout as u32,
            u32::from(impostor.frame_px),
            impostor.level_count() as u32,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        for value in [b.center[0], b.center[1], b.center[2], b.radius] {
            bytes.extend(value.to_le_bytes());
        }
        let params = device
            .create_buffer(&BufferDesc::new(
                "geometry.impostor.params",
                PARAMS_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            ))
            .map_err(|e| e.to_string())?;
        device
            .write_buffer(params, 0, &bytes)
            .map_err(|e| e.to_string())?;
        Ok(GpuImpostor {
            textures: [textures[0], textures[1], textures[2]],
            params,
        })
    }
}

/// One draw of the view's impostor pass: the bind group's resources, and which placements.
enum Draw {
    /// The CPU path: `count` placements from the frame's records, from `first`.
    Cpu {
        resources: Vec<BindingResource>,
        first: u32,
        count: u32,
    },
    /// The GPU path: the indirect draw at `index` of the view's args.
    Pool {
        resources: Vec<BindingResource>,
        index: u32,
    },
    /// Handed-over GPU scene instances: the indirect draw at `index` of the view's hand-over
    /// buffer, which also holds the slots.
    Scene {
        resources: Vec<BindingResource>,
        index: u32,
    },
}

impl RenderFeature for ImpostorFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees a gone view's GPU cull parameters and stats (REND-46).
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(params) = self.cull_params.remove(&view) {
            device.destroy_buffer(params);
        }
        let stats = self
            .stats
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&view);
        if let Some(stats) = stats {
            device.destroy_buffer(stats);
        }
    }

    /// Frees every view's cull parameters and stats, the uploaded impostors' atlases and
    /// parameters, the instance and pool buffers and the stand-in and sampler (REND-55).
    fn destroy(&mut self, device: &Device) {
        let mut views: Vec<ViewId> = self.cull_params.keys().copied().collect();
        views.extend(
            self.stats
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .keys()
                .copied(),
        );
        for view in views {
            self.forget_view(device, view);
        }
        if let Some(gpu) = self.gpu.take() {
            for (_, impostor) in gpu.impostors {
                for texture in impostor.textures {
                    device.destroy_texture(texture);
                }
                device.destroy_buffer(impostor.params);
            }
            if let Some((buffer, _)) = gpu.instances {
                device.destroy_buffer(buffer);
            }
            device.destroy_texture(gpu.dummy_hzb);
            device.destroy_sampler(gpu.sampler);
        }
        if let Some(buffer) = self.pool.buffer.take() {
            device.destroy_buffer(buffer);
        }
        if let Some((buffer, _)) = self.pool.segments.take() {
            device.destroy_buffer(buffer);
        }
        self.frame = None;
    }

    fn uses(&self) -> Vec<ResourceUse> {
        let mut uses = gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify);
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            SHADOW_DEPTH,
            UseKind::Modify,
        ));
        // The GPU cull reads the culling feature's HZB, and the draw the instances its cull
        // hands over, so this feature builds after that one.
        uses.push(ResourceUse::new(
            InsertionPoint::PreDepth,
            HZB,
            UseKind::Read,
        ));
        uses.push(ResourceUse::new(
            InsertionPoint::VisibilityBuffer,
            IMPOSTOR_HANDOVER,
            UseKind::Read,
        ));
        uses
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let draw_layout = |label: &str, extra: &[BindingType]| {
            let entries = [
                BindingType::UniformBuffer,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::TEXTURE_2D,
                BindingType::Sampler(SamplerKind::Filtering),
            ]
            .iter()
            .chain(extra)
            .enumerate()
            .map(|(i, ty)| {
                BindGroupLayoutEntry::new(
                    i as u32,
                    ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    *ty,
                )
            })
            .collect();
            device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))
        };
        let layout = draw_layout(IMPOSTOR_PASS, &[BindingType::STORAGE_READ])?;
        let pool_layout = draw_layout("geometry.impostors.pool", &[BindingType::STORAGE_READ; 3])?;
        let prelude = format!(
            "{VIEW_WGSL}{SCENE_WGSL}{GBUFFER_MODEL_WGSL}{IMPOSTOR_FRAMES_WGSL}\
             const IMP_SHADOW_CONSTANT_TEXELS: f32 = {IMPOSTOR_SHADOW_CONSTANT_TEXELS:?};\n\
             const IMP_SHADOW_SLOPE_TEXELS: f32 = {SHADOW_SLOPE_BIAS:?};\n\
             {IMPOSTOR_HEAD_WGSL}{IMPOSTOR_SEGMENT_WGSL}"
        );
        let cpu_source = format!("{prelude}{IMPOSTOR_FETCH_CPU_WGSL}{IMPOSTOR_WGSL}");
        let pool_source = format!("{prelude}{IMPOSTOR_FETCH_POOL_WGSL}{IMPOSTOR_WGSL}");
        let pipelines = |source: &str, layout: BindGroupLayout, label: &str| {
            let mut shadow = GraphicsPipelineDesc::new(
                format!("{label}.shadow"),
                ctx.shaders.stage(source, "vs_impostor"),
            );
            shadow.fragment = Some(ctx.shaders.stage(source, "fs_impostor_shadow"));
            shadow.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            shadow.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            shadow.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
            let shadow = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(shadow))?;
            let mut desc =
                GraphicsPipelineDesc::new(label, ctx.shaders.stage(source, "vs_impostor"));
            desc.fragment = Some(ctx.shaders.stage(source, "fs_impostor"));
            desc.color_targets = vec![
                ColorTarget::new(Format::Rgba8UnormSrgb),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rgba16Float),
                ColorTarget::new(Format::Rg16Float),
                ColorTarget::new(Format::R32Uint),
            ];
            desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
            desc.raster = RasterState {
                cull: CullMode::None,
                ..RasterState::default()
            };
            desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
            let main = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc))?;
            Ok::<_, RenderError>((main, shadow))
        };
        let (pipeline, shadow_pipeline) = pipelines(&cpu_source, layout, IMPOSTOR_PASS)?;
        let (pool_pipeline, pool_shadow_pipeline) =
            pipelines(&pool_source, pool_layout, "geometry.impostors.pool")?;
        let scene_source = format!("{prelude}{IMPOSTOR_FETCH_SCENE_WGSL}{IMPOSTOR_WGSL}");
        let (scene_pipeline, scene_shadow_pipeline) =
            pipelines(&scene_source, layout, "geometry.impostors.scene")?;
        let cull_layout = crate::culling::layout(
            device,
            IMPOSTOR_CULL_PASS,
            vec![
                BindingType::UniformBuffer,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_READ,
                BindingType::STORAGE_RW,
                BindingType::STORAGE_RW,
                BindingType::STORAGE_RW,
                BindingType::TEXTURE_2D_UNFILTERED,
            ],
        )?;
        let cull_source =
            format!("{VIEW_WGSL}{IMPOSTOR_SEGMENT_WGSL}{IMPOSTOR_CULL_WGSL}{OCCLUSION_WGSL}");
        let cull = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: IMPOSTOR_CULL_PASS.to_string(),
                shader: ctx.shaders.stage(&cull_source, "impostor_cull"),
                layouts: vec![ctx.view_layout, cull_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let dummy_hzb = device.create_texture(&TextureDesc::d2(
            "geometry.impostor.hzb.none",
            1,
            1,
            Format::R32Float,
            TextureUsage::SAMPLED,
        ))?;
        let sampler = device.create_sampler(&SamplerDesc::linear("geometry.impostor"))?;
        self.gpu = Some(Gpu {
            pipeline,
            shadow_pipeline,
            layout,
            pool_pipeline,
            pool_shadow_pipeline,
            pool_layout,
            scene_pipeline,
            scene_shadow_pipeline,
            cull,
            cull_layout,
            dummy_hzb,
            sampler,
            impostors: BTreeMap::new(),
            instances: None,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let device = ctx.device;
        // Atlases for new impostors; removed ones let go.
        let mut table = self.impostors.lock();
        if table.dirty {
            gpu.impostors.retain(|id, g| {
                let keep = table.impostors.contains_key(id);
                if !keep {
                    for t in g.textures {
                        device.destroy_texture(t);
                    }
                    device.destroy_buffer(g.params);
                }
                keep
            });
            let mut failed = Vec::new();
            for (id, impostor) in &table.impostors {
                if gpu.impostors.contains_key(id) {
                    continue;
                }
                match Self::upload(device, impostor) {
                    Ok(g) => {
                        gpu.impostors.insert(*id, g);
                        self.counters.uploads += 1;
                    }
                    Err(why) => failed.push(format!("impostor {}: {why}", id.0)),
                }
            }
            table.dirty = false;
            if !failed.is_empty() {
                return Err(RenderError::Rhi(RhiError::Device(failed.join("; "))));
            }
        }
        drop(table);
        self.prepare_pool(device, ctx.scene.origin())?;
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        // Room for the CPU path's placements in two views, or what the last frame asked for.
        let wanted = self
            .wanted
            .max(self.cpu_placements * INSTANCE_STRIDE * 2)
            .max(INSTANCE_STRIDE);
        if gpu.instances.is_none_or(|(_, size)| size < wanted) {
            if let Some((old, _)) = gpu.instances.take() {
                device.destroy_buffer(old);
            }
            let size = wanted.next_power_of_two();
            let buffer = device.create_buffer(&BufferDesc::new(
                "geometry.impostor.placements",
                size,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))?;
            gpu.instances = Some((buffer, size));
        }
        self.cursor = 0;
        self.wanted = 0;
        // The kit lighting's shadow maps draw impostor casters with (LGT-19), while impostor
        // shadows are drawn at all.
        let kit = (self.enabled && self.shadows).then(|| ImpostorCasterKit {
            pipeline: gpu.scene_shadow_pipeline,
            placement_pipeline: gpu.shadow_pipeline,
            layout: gpu.layout,
            sampler: gpu.sampler,
            impostors: Arc::new(
                gpu.impostors
                    .iter()
                    .map(|(id, g)| (*id, (g.textures, g.params)))
                    .collect(),
            ),
            frame: ctx.frame,
        });
        self.impostors.lock().caster_kit = kit;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let shadow = view.kind == ViewKind::Shadow;
        if !self.enabled || (shadow && !self.shadows) {
            return;
        }
        let target = if shadow { SHADOW_DEPTH } else { GBUFFER_ALBEDO };
        if self.gpu.is_none() || graph.texture(target).is_none() {
            return;
        }
        let mut draws = self.cpu_draws(view, ctx);
        let pooled = self.pool_cull(view, graph, ctx, &mut draws);
        let handed = self.handover_draws(graph, &mut draws);
        if draws.is_empty() {
            return;
        }
        let Some(gpu) = &self.gpu else {
            return;
        };
        let (pipeline, pool_pipeline, scene_pipeline) = if shadow {
            (
                gpu.shadow_pipeline,
                gpu.pool_shadow_pipeline,
                gpu.scene_shadow_pipeline,
            )
        } else {
            (gpu.pipeline, gpu.pool_pipeline, gpu.scene_pipeline)
        };
        let (layout, pool_layout) = (gpu.layout, gpu.pool_layout);
        let (view_layout, scene_group) = (ctx.view_layout, ctx.scene_group);
        let name = if shadow {
            IMPOSTOR_SHADOW_PASS
        } else {
            IMPOSTOR_PASS
        };
        graph.add_pass(
            name,
            InsertionPoint::VisibilityBuffer,
            PassKind::Raster,
            move |pass| {
                if shadow {
                    if let Some(depth) = pass.texture(SHADOW_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
                } else {
                    for (slot, name) in GBUFFER_COLORS.iter().enumerate() {
                        if let Some(target) = pass.texture(name) {
                            pass.color_target(slot as u8, target, LoadOp::Load, StoreOp::Store);
                        }
                    }
                    if let Some(depth) = pass.texture(GBUFFER_DEPTH) {
                        pass.depth_target(depth, LoadOp::Load, StoreOp::Store);
                    }
                }
                let lists = if pooled {
                    (
                        pass.buffer(IMPOSTOR_ARGS)
                            .map(|b| pass.read_buffer(b, BufferRead::Indirect)),
                        pass.buffer(IMPOSTOR_VISIBLE)
                            .map(|b| pass.read_buffer(b, BufferRead::Storage)),
                    )
                } else {
                    (None, None)
                };
                // The hand-over buffer holds both the draws and the slots.
                let handover = if handed {
                    pass.buffer(IMPOSTOR_HANDOVER).map(|b| {
                        pass.read_buffer(b, BufferRead::Indirect);
                        pass.read_buffer(b, BufferRead::Storage)
                    })
                } else {
                    None
                };
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    let args = lists.0.and_then(|b| ctx.buffer(b));
                    let visible = lists.1.and_then(|b| ctx.buffer(b));
                    let handover = handover.and_then(|b| ctx.buffer(b));
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    let view_group = BindGroupDesc::sequential(
                        "geometry.view",
                        view_layout,
                        vec![BindingResource::buffer(view)],
                    );
                    let mut bound = None;
                    for draw in draws {
                        let variant = match draw {
                            Draw::Cpu { .. } => pipeline,
                            Draw::Pool { .. } => pool_pipeline,
                            Draw::Scene { .. } => scene_pipeline,
                        };
                        if bound != Some(variant) {
                            ctx.encoder.set_pipeline(variant);
                            ctx.bind_desc(0, &view_group);
                            ctx.encoder.set_bind_group(1, scene_group);
                            bound = Some(variant);
                        }
                        match draw {
                            Draw::Cpu {
                                resources,
                                first,
                                count,
                            } => {
                                ctx.bind_sequential(2, IMPOSTOR_PASS, layout, resources);
                                ctx.encoder.draw(6 * count, 1, 6 * first, 0);
                            }
                            Draw::Pool {
                                mut resources,
                                index,
                            } => {
                                let (Some(args), Some(visible)) = (args, visible) else {
                                    continue;
                                };
                                resources.insert(5, BindingResource::buffer(visible));
                                ctx.bind_sequential(
                                    2,
                                    "geometry.impostors.pool",
                                    pool_layout,
                                    resources,
                                );
                                ctx.encoder
                                    .draw_indirect(args, u64::from(index) * ARGS_BYTES);
                            }
                            Draw::Scene {
                                mut resources,
                                index,
                            } => {
                                let Some(handover) = handover else {
                                    continue;
                                };
                                resources.push(BindingResource::buffer(handover));
                                ctx.bind_sequential(2, IMPOSTOR_PASS, layout, resources);
                                ctx.encoder
                                    .draw_indirect(handover, u64::from(index) * ARGS_BYTES);
                            }
                        }
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[IMPOSTERS, IMPOSTER_SHADOWS]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let Some(on) = value.as_bool() else {
            return false;
        };
        match key {
            IMPOSTERS => {
                self.enabled = on;
                self.impostors.lock().off = !on;
            }
            IMPOSTER_SHADOWS => self.shadows = on,
            _ => return false,
        }
        true
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let c = self.counters();
        vec![
            ("impostor.drawn", c.drawn),
            ("impostor.culled", c.culled),
            ("impostor.uploads", c.uploads),
            ("impostor.shadow_drawn", c.shadow_drawn),
            ("impostor.shadow_culled", c.shadow_culled),
            ("impostor.distance_culled", c.distance_culled),
            ("impostor.gpu_placements", c.gpu_placements),
            ("impostor.gpu_group_uploads", c.gpu_group_uploads),
            ("impostor.gpu_overflow", c.gpu_overflow),
        ]
    }
}

/// A block level of an impostor plane `px` texels a side as RGBA8 (APIPE-50c): BC7 and ETC2
/// RGBA8 as their texels, BC5 and EAC RG11 as x, y, 0, 255 (the shader reads x and y). Decoded
/// with `euc_asset_format`'s decoders, which match the GPU's; a reserved BC7 mode decodes to
/// zeros, as GPUs decode it. An `Rgba8` level comes back as it is.
pub fn decode_plane_level(format: PlaneFormat, px: u32, bytes: &[u8]) -> Vec<u8> {
    use euc_asset_format::bc::{bc4_decode_block, bc7_decode_block};
    use euc_asset_format::etc::{
        eac11_decode_block, eac11_to_u8, eac_decode_block, etc2_rgb_decode_block,
    };
    if !format.is_block() {
        return bytes.to_vec();
    }
    let px = px as usize;
    let blocks = px / 4;
    let mut out = vec![0u8; px * px * 4];
    for (b, block) in bytes.as_chunks::<16>().0.iter().enumerate() {
        let (lo, hi): (&[u8; 8], &[u8; 8]) = (
            block[..8].try_into().expect("8 bytes"),
            block[8..].try_into().expect("8 bytes"),
        );
        let texels: [[u8; 4]; 16] = match format {
            PlaneFormat::Bc7 => bc7_decode_block(block).unwrap_or([[0; 4]; 16]),
            PlaneFormat::Bc5 => {
                let (x, y) = (bc4_decode_block(lo), bc4_decode_block(hi));
                std::array::from_fn(|i| [x[i], y[i], 0, 255])
            }
            PlaneFormat::Etc2Rgba8 => {
                let (alpha, mut colour) = (eac_decode_block(lo), etc2_rgb_decode_block(hi));
                for (t, a) in colour.iter_mut().zip(alpha) {
                    t[3] = a;
                }
                colour
            }
            PlaneFormat::EacRg11 => {
                let (x, y) = (eac11_decode_block(lo), eac11_decode_block(hi));
                std::array::from_fn(|i| [eac11_to_u8(x[i]), eac11_to_u8(y[i]), 0, 255])
            }
            PlaneFormat::Rgba8 => unreachable!("not a block format"),
        };
        let (bx, by) = (b % blocks * 4, b / blocks * 4);
        for (i, t) in texels.iter().enumerate() {
            let at = ((by + i / 4) * px + bx + i % 4) * 4;
            out[at..at + 4].copy_from_slice(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InstanceCullData;

    #[test]
    fn the_caster_switch_is_the_culls_shadow_view_rule() {
        let (a, b) = (ImpostorId(3), ImpostorId(7));
        let switch = CasterSwitch::new(8, &[(1, 30.0, a), (4, 12.5, b), (6, 30.0, a)], 8.0);
        assert_eq!(switch.impostors(), &[a, b]);
        assert_eq!(switch.band_m(), 8.0);
        assert!(!switch.is_empty() && CasterSwitch::default().is_empty());
        // Against the instance cull's CPU twins, which a shadow view's hand-over follows.
        for (slot, at, impostor) in [(1, 30.0, a), (4, 12.5, b)] {
            let data = InstanceCullData::NONE.with_impostor(at);
            for band in [0.0, 0.5, 8.0, 40.0] {
                for i in 0..4000 {
                    let d = i as f32 * 0.0237;
                    let want = if !data.draws_impostor(d) {
                        CasterForm::Mesh
                    } else {
                        match data.fade(d, band) {
                            0 => CasterForm::Impostor(impostor),
                            f => CasterForm::Fading(impostor, f),
                        }
                    };
                    assert_eq!(
                        switch.form(slot, d, band),
                        want,
                        "slot {slot} at {d} m, band {band}"
                    );
                }
            }
        }
        // Slots that do not switch, past the table, and a distance that is not a number.
        for slot in [0, 2, 3, 5, 7, 8, 1000] {
            assert_eq!(switch.form(slot, 1e6, 8.0), CasterForm::Mesh);
        }
        assert_eq!(switch.form(1, f32::NAN, 8.0), CasterForm::Mesh);
        // A slot a fading entry cannot hold keeps the hard switch.
        let max = euc_renderer::shaders::DRAW_FADE_MAX_SLOT;
        assert_eq!(band_share(1.0, 8.0, max), 2);
        assert_eq!(band_share(1.0, 8.0, max + 1), 0);
        assert_eq!(band_share(8.0, 8.0, 0), 0);
        assert_eq!(band_share(0.0, 8.0, 0), 1);
        assert_eq!(band_share(1.0, f32::NAN, 0), 0);
    }

    #[test]
    fn ranges_test_distance_like_the_instance_cull() {
        let range = ImpostorRange {
            min_distance: 400.0,
            max_distance: 900.0,
            shadows: false,
        };
        // A mesh drawn to 400 m and its impostor from 400 m: exactly one at every distance.
        let mesh = InstanceCullData::new(0.0, 400.0);
        for d in [0.0, 1.0, 399.99, 400.0, 400.01, 650.0, 899.9] {
            assert!(mesh.in_range(d) != range.in_range(d), "at {d} m");
        }
        assert!(!range.in_range(900.0) && !mesh.in_range(900.0));
        assert!(ImpostorRange::ALL.in_range(0.0) && ImpostorRange::ALL.in_range(1e9));
        assert!(!ImpostorRange::ALL.limited() && range.limited());
        for bad in [-1.0, f32::NAN, f32::INFINITY] {
            let r = ImpostorRange {
                min_distance: bad,
                ..range
            };
            assert!(r.check().is_err(), "{bad}");
            let r = ImpostorRange {
                max_distance: bad,
                ..range
            };
            assert!(r.check().is_err(), "{bad}");
        }
    }

    #[test]
    fn pool_ranges_are_reused_and_joined() {
        let mut pool = Pool {
            capacity: 100,
            ..Pool::default()
        };
        assert_eq!(pool.allocate(30), Some(0));
        assert_eq!(pool.allocate(30), Some(30));
        assert_eq!(pool.allocate(30), Some(60));
        assert_eq!(pool.allocate(20), None, "past the capacity");
        // A freed range is reused first fit; what is left of it stays free.
        pool.release(0, 30);
        assert_eq!(pool.allocate(10), Some(0));
        assert_eq!(pool.free.get(&10), Some(&20));
        // Neighbours join, and a free range at the end shortens it.
        pool.release(30, 30);
        assert_eq!(pool.free.get(&10), Some(&50));
        pool.release(60, 30);
        assert_eq!((pool.end, pool.free.len()), (10, 0));
        assert_eq!(pool.allocate(90), Some(10));
        // Slots are handed out from 1 and reused.
        assert_eq!((pool.take_slot(), pool.take_slot()), (1, 2));
        pool.free_slots.push(1);
        assert_eq!((pool.take_slot(), pool.take_slot()), (1, 3));
    }

    #[test]
    fn segment_flags_follow_the_cpu_rules() {
        let group = |range| Group {
            placements: Vec::new(),
            opacity: 1.0,
            tint: [1.0; 3],
            range,
            version: 0,
            origin: WorldPos::ORIGIN,
        };
        assert_eq!(
            group(ImpostorRange::ALL).segment_flags(),
            SEG_SHADOWS | SEG_ORTHO
        );
        let shadowless = ImpostorRange {
            shadows: false,
            ..ImpostorRange::ALL
        };
        assert_eq!(group(shadowless).segment_flags(), SEG_ORTHO);
        let mut range = ImpostorRange {
            min_distance: 5.0,
            max_distance: 0.0,
            shadows: false,
        };
        assert_eq!(group(range).segment_flags(), SEG_RANGED);
        range.shadows = true;
        assert_eq!(group(range).segment_flags(), SEG_RANGED | SEG_SHADOWS);
    }

    #[test]
    fn group_casters_cull_per_map_and_skip_faded_and_shadowless_groups() {
        let all = Impostors::new();
        let mut impostor = Impostor::default();
        impostor.bounds.radius = 1.0;
        {
            let mut table = all.lock();
            table
                .impostors
                .insert(ImpostorId(0), Arc::new(impostor.clone()));
            table.impostors.insert(ImpostorId(1), Arc::new(impostor));
        }
        let place = |id, x| {
            ImpostorPlacement::new(
                ImpostorId(id),
                WorldPos::ORIGIN.offset(Vec3::new(x, 0.0, 0.0)),
            )
        };
        // Group 1: two of impostor 1 and one of impostor 0; group 2 faded out; group 3 casts
        // no shadow; group 4 is impostor 0 far to the right.
        all.set_group(1, vec![place(1, 0.0), place(0, 1.0), place(1, 2.0)])
            .unwrap();
        all.set_group(2, vec![place(0, 0.0)]).unwrap();
        all.set_opacity(2, 0.0);
        all.set_group(3, vec![place(0, 0.0)]).unwrap();
        all.set_range(
            3,
            ImpostorRange {
                shadows: false,
                ..ImpostorRange::ALL
            },
        )
        .unwrap();
        all.set_group(4, vec![place(0, 100.0)]).unwrap();
        all.set_opacity(4, 0.5);
        // Map 0 holds x in [-10, 10]; map 1 x in [90, 110].
        let slab = |lo: f32, hi: f32| {
            [
                [1.0, 0.0, 0.0, -lo],
                [-1.0, 0.0, 0.0, hi],
                [0.0, 1.0, 0.0, 10.0],
                [0.0, -1.0, 0.0, 10.0],
                [0.0, 0.0, 1.0, 10.0],
                [0.0, 0.0, -1.0, 10.0],
            ]
        };
        let planes = [slab(-10.0, 10.0), slab(90.0, 110.0)];
        let mut data = vec![7u8; 5];
        let table = all.lock();
        let runs = group_caster_runs(&table, WorldPos::ORIGIN, &planes, |_| true, &mut data);
        drop(table);
        // Padded to one record, then map 0's impostor 0 (one), impostor 1 (two), map 1's one.
        assert_eq!(
            runs,
            vec![
                vec![(ImpostorId(0), 1, 1), (ImpostorId(1), 2, 2)],
                vec![(ImpostorId(0), 4, 1)]
            ]
        );
        assert_eq!(data.len(), 5 * PLACEMENT_BYTES);
        let word = |record: usize, k: usize| {
            let at = record * PLACEMENT_BYTES + k * 4;
            f32::from_le_bytes(data[at..at + 4].try_into().unwrap())
        };
        // Centres and opacities as the CPU path writes them.
        assert_eq!((word(1, 0), word(1, 11)), (1.0, 1.0));
        assert_eq!((word(3, 0), word(4, 0), word(4, 11)), (2.0, 100.0, 0.5));
        // An impostor that is not uploaded is left out.
        let mut none = Vec::new();
        let table = all.lock();
        let runs = group_caster_runs(&table, WorldPos::ORIGIN, &planes, |id| id.0 == 1, &mut none);
        assert_eq!(runs, vec![vec![(ImpostorId(1), 0, 2)], vec![]]);
    }

    #[test]
    fn scoped_groups_never_meet() {
        let all = Impostors::new();
        let foliage = all.scoped(7);
        all.set_group(1, Vec::new()).unwrap();
        foliage.set_group(1, Vec::new()).unwrap();
        foliage.set_group(2, Vec::new()).unwrap();
        assert_eq!((all.group_count(), foliage.group_count()), (1, 2));
        let range = ImpostorRange {
            min_distance: 10.0,
            max_distance: 0.0,
            shadows: false,
        };
        foliage.set_range(1, range).unwrap();
        assert!(foliage.set_range(3, range).is_err(), "no such group");
        // Each scope's key 1 is its own group: one's range and removal leave the other.
        assert_eq!(all.lock().groups[&(0, 1)].range, ImpostorRange::ALL);
        assert_eq!(all.lock().groups[&(7, 1)].range, range);
        foliage.set_opacity(1, 0.0);
        assert_eq!(all.lock().groups[&(0, 1)].opacity, 1.0);
        foliage.remove_group(1);
        assert_eq!((all.group_count(), foliage.group_count()), (1, 1));
        // A group set again keeps its range and opacity.
        foliage.set_range(2, range).unwrap();
        foliage.set_group(2, Vec::new()).unwrap();
        assert_eq!(all.lock().groups[&(7, 2)].range, range);
        assert!(foliage
            .set_range(
                2,
                ImpostorRange {
                    min_distance: -1.0,
                    ..range
                }
            )
            .is_err());
    }
}
