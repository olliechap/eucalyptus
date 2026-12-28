//! Ground cover on the GPU (TERR-09): grass and small plants scattered around the camera by a
//! compute pass and drawn into the G-buffer as tufts of blades that sway with the wind.
//!
//! **What grows** is `euc_terrain`'s integer scatter ([`euc_terrain::scatter_ground_cover`] is
//! its CPU twin): [`SCATTER_WGSL`] runs the same arithmetic over the same words
//! ([`GroundCoverTile::words`], [`GroundCoverRules::rule_words`]), so a chunk's instances are the
//! CPU's bit for bit, on any GPU (the GPU writes them in another order). Nothing in it depends on
//! the camera, the frame or the time: the camera only decides which chunks exist.
//!
//! **The ring.** Chunks of 64 m within `foliage.groundcover_distance_m` plus [`RING_MARGIN_M`]
//! of the main view, measured on the ground plane, are wanted; a chunk is kept until it is
//! [`RING_KEEP_M`] further. New chunks are scattered nearest first, at most
//! [`MAX_SCATTERS_PER_FRAME`] a frame, each into a slot of the instance buffer as large as the
//! point tile; the pass counts its instances into the slot's `draw_indirect` arguments. A chunk
//! is scattered again, in place, when its tile changes or the density scale does. The tiles the
//! chunks read are copied into a small pool of the feature's own when their cells come near
//! ([`GroundCoverFeature::sync`], from the world's [`Terrain`] at extract).
//!
//! **The draw.** One `draw_indirect` a chunk in view, main views only, into the G-buffer: a tuft
//! is [`TUFT_VERTICES`] vertices (three blades of three segments) made in the vertex shader.
//! Between 60 % and 100 % of the cull distance a tuft shrinks and, by its hash, drops out
//! ([`ground_cover_fade`]). Blades lean with the wind at the tuft ([`ground_cover_sway`]): the
//! handle's one velocity, or the environment's wind volume read as `euc_vfx` reads it. The wind
//! reaches the feature as data through its [`GroundCoverHandle`]; there is no edge to the
//! environment crates. A game wires `EnvironmentHandle::wind_texture` and `wind_bounds` into a
//! [`GroundWindVolume`].
//!
//! Drawing needs `indirect_first_instance` (as geometry's meshlets do); without it nothing is
//! drawn and `ground_cover.unsupported` counts the frames.
//!
//! **The material** (TERR-21): the tufts are a stage of `euc_materials`' Foliage domain
//! ([`ground_cover_stage`]): the feature's vertex entries make the blades and a Foliage-domain
//! material shades them, `standard.foliage` (TERR-09's look) unless the handle names another
//! ([`GroundCoverHandle::set_material`]). The material's alpha mask cuts in the G-buffer and in
//! shadows alike.
//!
//! **Shadows** (TERR-21): a type casts within its shadow reach of the main view
//! ([`ground_cover_shadow_reach`]: never for `ShadowMode::None`, within
//! `foliage.groundcover_shadow_distance_m` for `Near`, to its cull distance for `All`). Each
//! shadow view draws the chunks within the largest reach that its frustum touches into
//! `shadow.depth`. The fade is measured from the main view in every view, so a shadow view draws
//! exactly the tufts the camera sees.
//!
//! **Meshes** (TERR-22): a type whose draw entry's shape is [`GroundCoverShape::Mesh`] is drawn
//! as one of the feature's [`GroundCoverMesh`]es ([`GroundCoverFeature::with_meshes`]) instead
//! of a tuft. A compaction pass after the scatter sorts each chunk's mesh instances by type into
//! a list with one `draw_indirect` a mesh type, and a second Foliage stage
//! ([`crate::ground_cover_mesh_stage`]) draws them in the same passes, each mesh type with its
//! own material ([`GroundCoverHandle::set_type_material`]). What grows is unchanged. See
//! `ground_cover_mesh.rs`.
//!
//! **Splines** (TERR-19): rules can measure distance from roads, rivers, paths and rails. The
//! splines reach the feature as data through [`GroundCoverHandle::set_splines`] (the cook's
//! `euc_terrain_cook::ground_cover_splines` makes them from a world's roads); each tile's view
//! then carries every sample's distance to them, and the ground cover is scattered again.
//!
//! **Interaction** (TERR-10): characters and vehicles bend and flatten ground cover. A game
//! gives each frame's [`InteractionStamp`]s and its clock to
//! [`GroundCoverHandle::set_interactions`]; a compute pass ([`crate::INTERACTION_PASS`]) steps
//! a field of bend vectors around the main view (see `interaction.rs`), and the tuft and mesh
//! stages lay each plant over by the field at its root, scaled by its type's
//! [`GroundCoverTypeDraw::interaction`]. What grows is unchanged.
//!
//! **Competitive clamps** (TERR-19, module invariant 6): while `gameplay.competitive` is on, the
//! feature keeps the distance at least [`COMPETITIVE_MIN_GROUND_COVER_M`] and the density scale
//! at 1, whatever the two settings say, so no quality setting removes grass that can hide a
//! player. The settings' own rules ask the same; the feature holds it as well.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_ecs::World;
use euc_materials::{FoliagePass, FoliageStage, FoliageStageId, MaterialRuntime, SharedRuntime};
use euc_math::{Vec2, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{
    gbuffer_uses, BuildContext, InsertionPoint, Mat4Ext, MaterialId, PassKind, PrepareContext,
    RenderError, RenderFeature, RenderGraph, RenderWorld, ResourceUse, UseKind, View, ViewKind,
    GBUFFER_ALBEDO, GBUFFER_COLORS, GBUFFER_DEPTH, SHADOW_DEPTH,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device,
    Format, LoadOp, PipelineDesc, PipelineHandle, PrimitiveTopology, RhiError, SampleKind,
    ShaderStages, StoreOp, Texture, TextureDesc, TextureDimension, TextureUsage, ViewDimension,
};
use euc_terrain::{
    FoliageType, GroundCoverChunk, GroundCoverInstance, GroundCoverPoints, GroundCoverRules,
    GroundCoverSplines, GroundCoverTile, ShadowMode, Terrain, TerrainError, GROUND_COVER_CHUNK_M,
    GROUND_COVER_RULES_HEADER, GROUND_COVER_RULE_WORDS,
};
use euc_world::{CellId, GridDesc};

use crate::ground_cover_mesh::{
    compact_layout_desc, compact_wgsl, ground_cover_mesh_stage, mesh_classes,
    mesh_data_layout_desc, mesh_table_words, GroundCoverMesh, GroundCoverShape, MeshPool,
    GROUND_COVER_COMPACT_PASS, GROUND_COVER_MESH_STAGE, MESH_CLASSES,
};
use crate::interaction::{
    interaction_wgsl, InteractionStamp, InteractionStep, InteractionWindow,
    DEFAULT_INTERACTION_DECAY_S, DEFAULT_INTERACTION_WINDOW_M, INTERACTION_DECAY, INTERACTION_PASS,
    INTERACTION_TEXELS, INTERACTION_WINDOW, MAX_INTERACTION_DT_S, MAX_INTERACTION_STAMPS,
    STEP_WORDS,
};

/// The scatter pass, as it appears in timings: the budget's `foliage.scatter`.
pub const SCATTER_PASS: &str = "foliage.scatter";
/// The G-buffer pass: the budget's `foliage.draw`.
pub const GROUND_COVER_PASS: &str = "foliage.ground_cover";
/// The pass on shadow views (TERR-21).
pub const GROUND_COVER_SHADOW_PASS: &str = "foliage.ground_cover_shadow";
/// The Foliage-domain stage the feature registers with the material runtime
/// (`materials.<material>.foliage.ground_cover`).
pub const GROUND_COVER_STAGE: &str = "ground_cover";
/// `foliage.groundcover_shadow_distance_m` (live): how far from the camera ground cover of
/// `ShadowMode::Near` casts shadows.
pub const GROUND_COVER_SHADOW_DISTANCE: &str = "foliage.groundcover_shadow_distance_m";
/// `foliage.groundcover_shadow_distance_m`'s default, in metres.
pub const DEFAULT_GROUND_COVER_SHADOW_DISTANCE_M: f32 = 30.0;
/// `foliage.groundcover_distance_m` (live): how far ground cover grows around the camera.
pub const GROUND_COVER_DISTANCE: &str = "foliage.groundcover_distance_m";
/// `foliage.groundcover_density_scale` (live): multiplies every ground-cover rule's density.
pub const GROUND_COVER_DENSITY: &str = "foliage.groundcover_density_scale";
/// `gameplay.competitive` (live; the gameplay framework's setting, read here, SET-13):
/// competitive modes clamp ground cover (TERR-19).
pub const COMPETITIVE: &str = "gameplay.competitive";
/// The least ground-cover distance while `gameplay.competitive` is on, in metres: the
/// settings' rule `AtLeast("foliage.groundcover_distance_m", 80)`.
pub const COMPETITIVE_MIN_GROUND_COVER_M: f32 = 80.0;
/// `foliage.groundcover_distance_m`'s default, in metres.
pub const DEFAULT_GROUND_COVER_DISTANCE_M: f32 = 80.0;
/// Chunks this much past the distance are scattered already, so they are ready when seen.
pub const RING_MARGIN_M: f64 = 16.0;
/// A chunk is kept until it is this much further than it is wanted at.
pub const RING_KEEP_M: f64 = 32.0;
/// Most chunks scattered in one frame.
pub const MAX_SCATTERS_PER_FRAME: usize = 8;
/// Vertices of one tuft: three blades of five triangles.
pub const TUFT_VERTICES: u32 = BLADES * BLADE_VERTICES;

const BLADES: u32 = 3;
const BLADE_VERTICES: u32 = 15;
/// Tiles are kept this much past the chunks, so a camera that moved since the last extract
/// still finds its tiles.
const TILE_MARGIN_M: f64 = 64.0;
const TYPE_ROWS: usize = 4;

/// How one ground-cover type is drawn: a tuft of three blades.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundCoverTypeDraw {
    /// A blade's height and width at scale 1, in metres.
    pub height_m: f32,
    pub width_m: f32,
    /// The type's scale range ([`FoliageType::scale_range`]).
    pub scale_range: (f32, f32),
    /// Linear colour at the root and at the tip.
    pub base_colour: [f32; 3],
    pub tip_colour: [f32; 3],
    /// The wind speed in m/s at which a blade leans half way over.
    pub stiffness_m_s: f32,
    /// Not drawn from this distance on; 0 is `foliage.groundcover_distance_m`. Never further
    /// than that distance.
    pub cull_distance_m: f32,
    /// Whether the type casts shadows ([`ground_cover_shadow_reach`]).
    pub shadows: ShadowMode,
    /// A tuft, or one of the feature's meshes (TERR-22). A mesh type ignores the blade's
    /// height and width; its colours multiply the mesh's vertex colours from the ground
    /// (base) to its top (tip), and an infinite stiffness holds it still in any wind.
    pub shape: GroundCoverShape,
    /// How far the interaction field lays the type over (TERR-10): 1 as far as the field says
    /// (grass, flowers), 0 not at all (a stone), between for something stiffer.
    pub interaction: f32,
}

impl GroundCoverTypeDraw {
    /// Grass of `ty`'s scale range, cull distance and shadows: blades 0.45 m tall and 5 cm
    /// wide, dark green at the root and yellow-green at the tip, half over in a 6 m/s wind.
    pub fn new(ty: &FoliageType) -> GroundCoverTypeDraw {
        GroundCoverTypeDraw {
            height_m: 0.45,
            width_m: 0.05,
            scale_range: ty.scale_range,
            base_colour: [0.05, 0.12, 0.03],
            tip_colour: [0.28, 0.42, 0.10],
            stiffness_m_s: 6.0,
            cull_distance_m: ty.cull_distance_m,
            shadows: ty.shadows,
            shape: GroundCoverShape::Tuft,
            interaction: 1.0,
        }
    }

    /// The feature's mesh `mesh` for `ty`'s scale range, cull distance and shadows: its own
    /// colours (white base and tip), swaying half over in a 6 m/s wind and bending in the
    /// interaction field (set the stiffness to infinity and the interaction to 0 for a stone).
    pub fn mesh(ty: &FoliageType, mesh: u16) -> GroundCoverTypeDraw {
        GroundCoverTypeDraw {
            height_m: 0.0,
            width_m: 0.0,
            base_colour: [1.0; 3],
            tip_colour: [1.0; 3],
            shape: GroundCoverShape::Mesh(mesh),
            ..GroundCoverTypeDraw::new(ty)
        }
    }
}

/// The environment's wind volume as ground cover reads it: a 3D `Rgba32Float` texture of
/// `[x, y, z, gust]` in m/s a texel, x fastest (the environment renderer's `WindTexture`),
/// covering `extent_m` from `min_corner` (`EnvironmentHandle::wind_bounds`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundWindVolume {
    pub texture: Texture,
    pub min_corner: WorldPos,
    pub extent_m: Vec3,
}

/// The wind ground cover sways in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GroundCoverWind {
    /// The wind everywhere, in m/s, where no volume is set.
    pub velocity_m_s: Vec3,
    /// The wind volume: read in place of the one velocity, blended between texels and held at
    /// its edges.
    pub volume: Option<GroundWindVolume>,
}

/// What the feature shares with the game and with tools.
#[derive(Default)]
struct Shared {
    wind: GroundCoverWind,
    /// The Foliage-domain instance ground cover is drawn with; `None` is `standard.foliage`.
    material: Option<MaterialId>,
    /// The splines rules measure distance from, and a count of times they were set.
    splines: Arc<GroundCoverSplines>,
    splines_set: u64,
    /// Generated chunks and their slots.
    chunks: BTreeMap<GroundCoverChunk, u32>,
    instances: Option<Buffer>,
    args: Option<Buffer>,
    capacity: u32,
    /// Mesh types' own Foliage-domain instances (TERR-22).
    type_materials: BTreeMap<u16, MaterialId>,
    /// The slots' lists and the mesh draws' arguments, and the type of each class.
    list: Option<Buffer>,
    mesh_args: Option<Buffer>,
    classes: Vec<u16>,
    /// The frame's interaction stamps and the game's clock (TERR-10).
    stamps: Vec<InteractionStamp>,
    interaction_time: Option<f64>,
    /// The field's buffer and its window's corner in world texels.
    field: Option<Buffer>,
    field_origin: Option<[i64; 2]>,
}

/// A handle on a [`GroundCoverFeature`] that stays with the game after the feature is given
/// to the renderer.
#[derive(Clone, Default)]
pub struct GroundCoverHandle(Arc<Mutex<Shared>>);

impl GroundCoverHandle {
    fn state(&self) -> MutexGuard<'_, Shared> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The wind from the next frame on.
    pub fn set_wind(&self, wind: GroundCoverWind) {
        self.state().wind = wind;
    }

    pub fn wind(&self) -> GroundCoverWind {
        self.state().wind
    }

    /// The Foliage-domain material instance all ground cover is drawn with, from the next frame
    /// on; `None` is `standard.foliage`. An id that names no Foliage-domain instance draws
    /// nothing (`ground_cover.unshaded`).
    pub fn set_material(&self, material: Option<MaterialId>) {
        self.state().material = material;
    }

    pub fn material(&self) -> Option<MaterialId> {
        self.state().material
    }

    /// The Foliage-domain material instance mesh type `type_index` is drawn with, from the next
    /// frame on (TERR-22); `None` draws it with [`GroundCoverHandle::material`]'s. Tufts are
    /// all drawn with that one material.
    pub fn set_type_material(&self, type_index: u16, material: Option<MaterialId>) {
        let mut s = self.state();
        match material {
            Some(m) => s.type_materials.insert(type_index, m),
            None => s.type_materials.remove(&type_index),
        };
    }

    /// What [`GroundCoverHandle::set_type_material`] set for `type_index`.
    pub fn type_material(&self, type_index: u16) -> Option<MaterialId> {
        self.state().type_materials.get(&type_index).copied()
    }

    /// The splines ground-cover rules measure distance from, from the next frame on. Every
    /// near tile is viewed again and its chunks scattered again.
    pub fn set_splines(&self, splines: GroundCoverSplines) {
        let mut s = self.state();
        s.splines = Arc::new(splines);
        s.splines_set += 1;
    }

    /// What bends ground cover from the next frame on (TERR-10): the frame's `stamps` (at most
    /// [`MAX_INTERACTION_STAMPS`]; more are left out) and the game's clock in seconds, whose
    /// change since the last call is how far the trails straighten. Stamps are used once: a
    /// frame with no call adds none and does not decay. Call it once a frame, before the
    /// renderer's extract.
    pub fn set_interactions(&self, time_s: f64, stamps: &[InteractionStamp]) {
        let mut s = self.state();
        s.stamps.clear();
        s.stamps
            .extend(stamps.iter().take(MAX_INTERACTION_STAMPS).copied());
        if time_s.is_finite() {
            s.interaction_time = Some(time_s);
        }
    }

    /// Reads the interaction field back from the GPU, for tests and tools: its window's corner
    /// in world texels and its 256² texels as [`crate::InteractionField::texels`] holds them.
    /// Waits for the GPU. `None` before the feature is registered.
    pub fn read_interaction(&self, device: &Device) -> Option<(Option<[i64; 2]>, Vec<u32>)> {
        let (field, origin) = {
            let s = self.state();
            (s.field?, s.field_origin)
        };
        let texels = u64::from(INTERACTION_TEXELS * INTERACTION_TEXELS);
        let bytes = device.read_buffer(field, 0, texels * 4).ok()?;
        let words = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w))
            .collect();
        Some((origin, words))
    }

    /// The chunks scattered on the GPU, in order.
    pub fn chunks(&self) -> Vec<GroundCoverChunk> {
        self.state().chunks.keys().copied().collect()
    }

    /// Reads `chunk`'s instances back from the GPU, for tests and tools: sorted, so they
    /// compare with [`euc_terrain::scatter_ground_cover`]'s sorted. Waits for the GPU.
    pub fn read_instances(
        &self,
        device: &Device,
        chunk: GroundCoverChunk,
    ) -> Option<Vec<GroundCoverInstance>> {
        let (slot, instances, args, capacity) = {
            let s = self.state();
            (*s.chunks.get(&chunk)?, s.instances?, s.args?, s.capacity)
        };
        let words = |bytes: Vec<u8>| -> Vec<u32> {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| u32::from_le_bytes(*w))
                .collect()
        };
        let arg = words(device.read_buffer(args, u64::from(slot) * 16, 16).ok()?);
        let count = arg[1].min(capacity);
        if count == 0 {
            return Some(Vec::new());
        }
        let at = u64::from(slot) * u64::from(capacity) * 16;
        let data = words(
            device
                .read_buffer(instances, at, u64::from(count) * 16)
                .ok()?,
        );
        let mut out: Vec<GroundCoverInstance> = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| GroundCoverInstance::from_words(*w))
            .collect();
        out.sort_unstable();
        Some(out)
    }

    /// Reads `chunk`'s compacted mesh instances back from the GPU, for tests and tools: for
    /// each mesh type in type order, its type index and its instances, sorted, as the list the
    /// mesh draw reads them through holds them. Waits for the GPU. `None` for a chunk that is
    /// not scattered or a feature without mesh types.
    pub fn read_mesh_instances(
        &self,
        device: &Device,
        chunk: GroundCoverChunk,
    ) -> Option<Vec<(u16, Vec<GroundCoverInstance>)>> {
        let (slot, instances, list, mesh_args, capacity, classes) = {
            let s = self.state();
            (
                *s.chunks.get(&chunk)?,
                s.instances?,
                s.list?,
                s.mesh_args?,
                s.capacity,
                s.classes.clone(),
            )
        };
        let words = |bytes: Vec<u8>| -> Vec<u32> {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| u32::from_le_bytes(*w))
                .collect()
        };
        let base = u64::from(slot) * u64::from(capacity);
        let args = words(
            device
                .read_buffer(
                    mesh_args,
                    u64::from(slot * MESH_CLASSES) * 16,
                    u64::from(MESH_CLASSES) * 16,
                )
                .ok()?,
        );
        let all = words(
            device
                .read_buffer(instances, base * 16, u64::from(capacity) * 16)
                .ok()?,
        );
        let entries = words(
            device
                .read_buffer(list, base * 4, u64::from(capacity) * 4)
                .ok()?,
        );
        let mut out = Vec::with_capacity(classes.len());
        for (class, ty) in classes.into_iter().enumerate() {
            let a = &args[class * 4..][..4];
            let (count, first) = (a[1], u64::from(a[3]).checked_sub(base)?);
            let mut found = Vec::with_capacity(count as usize);
            for k in 0..u64::from(count) {
                let at = u64::from(*entries.get(usize::try_from(first + k).ok()?)?);
                let i = usize::try_from(at.checked_sub(base)?).ok()?;
                let w = all.get(i * 4..i * 4 + 4)?;
                found.push(GroundCoverInstance::from_words([w[0], w[1], w[2], w[3]]));
            }
            found.sort_unstable();
            out.push((ty, found));
        }
        Some(out)
    }
}

/// Counts of what the feature does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroundCoverCounters {
    /// Tiles in the feature's pool.
    pub tiles: u64,
    /// Tiles the scatter cannot read (hero tiles, odd spacings), since the start.
    pub refused_tiles: u64,
    /// Chunks scattered and kept.
    pub chunks: u64,
    /// Chunks scattered since the start, again in place included.
    pub scatters: u64,
    /// Chunks drawn in the last main view.
    pub drawn: u64,
    /// Frames not drawn for want of `indirect_first_instance`.
    pub unsupported: u64,
    /// Chunks drawn into shadow views in the last frame, over every shadow view.
    pub shadow_drawn: u64,
    /// Draws with `standard.foliage` while the material's own pipeline compiled, since the
    /// start.
    pub fallback: u64,
    /// Views not drawn because the material names no Foliage-domain instance (or its pipeline
    /// is not ready with the fallback off), since the start.
    pub unshaded: u64,
    /// Mesh draws (a mesh type in a chunk) in the last main view (TERR-22).
    pub mesh_drawn: u64,
    /// Interaction field steps dispatched since the start (TERR-10); a frame that changes
    /// nothing dispatches none.
    pub interaction_steps: u64,
}

/// The fraction of its height a tuft's tip is pushed sideways along world X and Z by `wind`
/// (m/s) and its `gust` (m/s), for blades of `stiffness_m_s`, at `time_s` and the tuft's
/// `phase` (0 to 1). The vertex shader's `gc_sway`, on the CPU.
///
/// The lean is `speed / (speed + stiffness)` along the wind, so a blade leans half over at its
/// stiffness and never lies flat; it breathes by a sixth at 0.7 Hz, and the gust flutters it by
/// up to a third more at 1.9 Hz.
pub fn ground_cover_sway(
    wind: Vec3,
    gust: f32,
    stiffness_m_s: f32,
    time_s: f32,
    phase: f32,
) -> Vec2 {
    let flat = Vec2::new(wind.x, wind.z);
    let speed = flat.length();
    if !(speed.is_finite() && speed > 1e-4) {
        return Vec2::ZERO;
    }
    let stiffness = stiffness_m_s.max(0.1);
    let lean = speed / (speed + stiffness);
    let gust = if gust.is_finite() { gust.abs() } else { 0.0 };
    let flutter = gust / (gust + stiffness);
    let tau = std::f32::consts::TAU;
    let a = (tau * (0.7 * time_s + phase)).sin();
    let b = (tau * (1.9 * time_s + 1.7 * phase)).sin();
    flat / speed * (lean * (1.0 + a / 6.0) + flutter * b / 3.0)
}

/// How a tuft `distance_m` from the camera is drawn when its type ends at `cull_m`: its scale
/// factor, or `None` when it is not drawn. From 60 % of the cull distance on a tuft shrinks to
/// half and drops out once its `threshold` (0 to 1, from its hash) is below how far it is into
/// the fade. The vertex shader's fade, on the CPU.
pub fn ground_cover_fade(distance_m: f32, cull_m: f32, threshold: f32) -> Option<f32> {
    let drawn = cull_m > 0.0 && distance_m < cull_m;
    if !drawn {
        return None;
    }
    let fade = ((distance_m / cull_m - 0.6) / 0.4).clamp(0.0, 1.0);
    (threshold >= fade).then_some(1.0 - 0.5 * fade)
}

/// How far from the main view a tuft of `draw` casts a shadow, in metres, with ground cover
/// drawn to `distance_m` and `foliage.groundcover_shadow_distance_m` at `shadow_distance_m`:
/// 0 (never) for `ShadowMode::None`, the shadow distance for `Near`, the type's cull distance
/// for `All`, never further than the type is drawn.
pub fn ground_cover_shadow_reach(
    draw: &GroundCoverTypeDraw,
    distance_m: f32,
    shadow_distance_m: f32,
) -> f32 {
    let cull = if draw.cull_distance_m > 0.0 {
        draw.cull_distance_m.min(distance_m)
    } else {
        distance_m
    };
    match draw.shadows {
        ShadowMode::None => 0.0,
        ShadowMode::Near => shadow_distance_m.clamp(0.0, cull),
        ShadowMode::All => cull,
    }
}

/// Horizontal distance from `(x, z)` to the square of `chunk`.
fn chunk_distance(chunk: GroundCoverChunk, grid: &GridDesc, x: f64, z: f64) -> f64 {
    let min = chunk.min_corner(grid).0;
    let dx = (min.x - x).max(x - (min.x + GROUND_COVER_CHUNK_M)).max(0.0);
    let dz = (min.z - z).max(z - (min.z + GROUND_COVER_CHUNK_M)).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

/// The chunks within `radius_m` of `eye` on the ground plane, nearest first (then by `(x, z)`).
fn ring(grid: &GridDesc, eye: WorldPos, radius_m: f64) -> Vec<(GroundCoverChunk, f64)> {
    let (x, z) = (eye.0.x, eye.0.z);
    let corner = |s: f64| {
        WorldPos(euc_math::DVec3::new(
            x + s * radius_m,
            0.0,
            z + s * radius_m,
        ))
    };
    let lo = GroundCoverChunk::containing(corner(-1.0), grid);
    let hi = GroundCoverChunk::containing(corner(1.0), grid);
    let mut out = Vec::new();
    for cz in lo.z..=hi.z {
        for cx in lo.x..=hi.x {
            let chunk = GroundCoverChunk { x: cx, z: cz };
            let d = chunk_distance(chunk, grid, x, z);
            if d <= radius_m {
                out.push((chunk, d));
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    out
}

/// Slots a ring of `radius_m` can need, `side` metres a slot.
fn slots_for(radius_m: f64, side: f64) -> u32 {
    let n = (2.0 * radius_m / side).ceil() as u32 + 1;
    n * n
}

struct TileSlot {
    slot: u32,
    revision: u64,
    /// Lowest and highest ground in the tile, in metres.
    heights: (f64, f64),
}

struct ChunkSlot {
    slot: u32,
    /// Scattered from the tile and rules as they are now; false while a stale scatter is drawn.
    fresh: bool,
}

struct Gpu {
    scatter: PipelineHandle,
    scatter_layout: BindGroupLayout,
    /// The Foliage-domain stage, and its groups 1 and 2.
    stage: FoliageStageId,
    data_layout: BindGroupLayout,
    inputs_layout: BindGroupLayout,
    no_wind: Texture,
    rules: Buffer,
    points: Buffer,
    jobs: Buffer,
    types: Buffer,
    uniform: Buffer,
    /// Sized by [`GroundCoverFeature::ensure_pools`].
    pools: Option<Pools>,
    /// The compaction and the mesh stage, when the feature has mesh types (TERR-22).
    mesh: Option<MeshGpu>,
    /// The interaction pass, its field and its step's words (TERR-10).
    interaction: PipelineHandle,
    interaction_layout: BindGroupLayout,
    field: Buffer,
    step: Buffer,
}

struct MeshGpu {
    compact: PipelineHandle,
    compact_layout: BindGroupLayout,
    stage: FoliageStageId,
    data_layout: BindGroupLayout,
    table: Buffer,
    vertices: Buffer,
    indices: Buffer,
}

struct Pools {
    tile_slots: u32,
    chunk_slots: u32,
    tiles: Buffer,
    tile_params: Buffer,
    instances: Buffer,
    args: Buffer,
    origins: Buffer,
    /// Each slot's mesh instances by class (indices into `instances`), and the mesh draws'
    /// arguments, [`MESH_CLASSES`] a slot. 16 bytes each without mesh types.
    list: Buffer,
    mesh_args: Buffer,
}

/// The ground-cover render feature: see the module documentation.
pub struct GroundCoverFeature {
    /// The material runtime; `None` only in unit tests, which never draw.
    runtime: Option<SharedRuntime>,
    grid: GridDesc,
    rules: GroundCoverRules,
    rules_dirty: bool,
    /// The type table needs writing (without scattering again).
    types_dirty: bool,
    draw: Vec<Option<GroundCoverTypeDraw>>,
    distance_m: f32,
    /// What the two settings ask for, before the competitive clamps.
    asked_distance_m: f32,
    asked_density: f32,
    competitive: bool,
    /// `foliage.groundcover_shadow_distance_m`.
    shadow_distance_m: f32,
    splines: Arc<GroundCoverSplines>,
    splines_set: u64,
    handle: GroundCoverHandle,
    terrain_id: Option<u64>,
    tiles: BTreeMap<CellId, TileSlot>,
    free_tiles: Vec<u32>,
    uploads: Vec<(u32, GroundCoverTile)>,
    chunks: BTreeMap<GroundCoverChunk, ChunkSlot>,
    free_chunks: Vec<u32>,
    eye: Option<WorldPos>,
    gpu: Option<Gpu>,
    capacity: u32,
    /// Chunks in view for the frame's main view: slot and chunk.
    visible: Vec<u32>,
    counters: GroundCoverCounters,
    /// The meshes (TERR-22), and the mesh types as `(type, mesh)`, one a class.
    meshes: MeshPool,
    classes: Vec<(u16, u16)>,
    /// `foliage.interaction_window_m` and `foliage.interaction_decay_s` (TERR-10).
    window_m: f32,
    decay_s: f32,
    /// The field's window after its last step, and the clock then.
    field_window: Option<InteractionWindow>,
    field_time: Option<f64>,
}

impl GroundCoverFeature {
    pub const NAME: &'static str = "terrain.ground_cover";

    /// Ground cover of `grid`'s terrain by `rules`, drawn with `draw` (by foliage type index; a
    /// type with no entry is scattered but not drawn) and shaded by `runtime`'s Foliage-domain
    /// materials. Refuses a grid whose leaf is not a whole number of 64 m chunks.
    pub fn new(
        runtime: SharedRuntime,
        grid: GridDesc,
        rules: GroundCoverRules,
        draw: Vec<Option<GroundCoverTypeDraw>>,
    ) -> Result<GroundCoverFeature, TerrainError> {
        Self::with_runtime(Some(runtime), grid, rules, draw)
    }

    fn with_runtime(
        runtime: Option<SharedRuntime>,
        grid: GridDesc,
        rules: GroundCoverRules,
        draw: Vec<Option<GroundCoverTypeDraw>>,
    ) -> Result<GroundCoverFeature, TerrainError> {
        if GroundCoverChunk::containing(WorldPos::ORIGIN, &grid)
            .offset_in_cell(&grid)
            .is_none()
        {
            return Err(TerrainError::BadTile(
                "the grid's leaf is not a whole number of 64 m chunks",
            ));
        }
        Ok(GroundCoverFeature {
            runtime,
            grid,
            rules,
            rules_dirty: true,
            types_dirty: true,
            draw,
            distance_m: DEFAULT_GROUND_COVER_DISTANCE_M,
            asked_distance_m: DEFAULT_GROUND_COVER_DISTANCE_M,
            asked_density: 1.0,
            competitive: false,
            shadow_distance_m: DEFAULT_GROUND_COVER_SHADOW_DISTANCE_M,
            splines: Arc::default(),
            splines_set: 0,
            handle: GroundCoverHandle::default(),
            terrain_id: None,
            tiles: BTreeMap::new(),
            free_tiles: Vec::new(),
            uploads: Vec::new(),
            chunks: BTreeMap::new(),
            free_chunks: Vec::new(),
            eye: None,
            gpu: None,
            capacity: GroundCoverPoints::get().points().len() as u32,
            visible: Vec::new(),
            counters: GroundCoverCounters::default(),
            meshes: MeshPool::default(),
            classes: Vec::new(),
            window_m: DEFAULT_INTERACTION_WINDOW_M,
            decay_s: DEFAULT_INTERACTION_DECAY_S,
            field_window: None,
            field_time: None,
        })
    }

    /// The feature with `meshes` for the types whose shape is [`GroundCoverShape::Mesh`]
    /// (TERR-22), before it is given to the renderer. Refuses a mesh that fails
    /// [`GroundCoverMesh::validate`], more than [`crate::MAX_GROUND_COVER_MESHES`] meshes or mesh
    /// types, a shape naming a mesh past `meshes` and a mesh type at index 256 or more.
    pub fn with_meshes(
        mut self,
        meshes: Vec<GroundCoverMesh>,
    ) -> Result<GroundCoverFeature, TerrainError> {
        let pool = MeshPool::new(&meshes)?;
        self.classes = mesh_classes(&self.draw, meshes.len())?;
        self.meshes = pool;
        self.handle.state().classes = self.classes.iter().map(|c| c.0).collect();
        self.rules_dirty = true;
        Ok(self)
    }

    pub fn handle(&self) -> GroundCoverHandle {
        self.handle.clone()
    }

    /// The distance in use: `foliage.groundcover_distance_m`, clamped in competitive modes.
    pub fn distance_m(&self) -> f32 {
        self.distance_m
    }

    /// The density scale in use: `foliage.groundcover_density_scale`, 1 in competitive modes.
    pub fn density_scale(&self) -> f32 {
        self.rules.density_scale()
    }

    /// Whether `gameplay.competitive` is on.
    pub fn competitive(&self) -> bool {
        self.competitive
    }

    /// `foliage.groundcover_shadow_distance_m`: how far `ShadowMode::Near` types cast.
    pub fn shadow_distance_m(&self) -> f32 {
        self.shadow_distance_m
    }

    fn runtime(&self) -> Option<MutexGuard<'_, MaterialRuntime>> {
        let runtime = self.runtime.as_ref()?;
        Some(
            runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// The largest shadow reach of any drawn type.
    fn shadow_reach_m(&self) -> f32 {
        self.draw
            .iter()
            .flatten()
            .map(|d| ground_cover_shadow_reach(d, self.distance_m, self.shadow_distance_m))
            .fold(0.0, f32::max)
    }

    /// Puts the asked distance and density through the competitive clamps.
    fn clamp_settings(&mut self) {
        let (distance, density) = if self.competitive {
            (
                self.asked_distance_m.max(COMPETITIVE_MIN_GROUND_COVER_M),
                1.0,
            )
        } else {
            (self.asked_distance_m, self.asked_density)
        };
        if distance != self.distance_m {
            self.distance_m = distance;
            // The type table holds the cull distances.
            self.rules_dirty = true;
        }
        let before = self.rules.density_scale();
        self.rules.set_density_scale(density);
        if self.rules.density_scale() != before {
            self.rules_dirty = true;
        }
    }

    pub fn counters(&self) -> GroundCoverCounters {
        GroundCoverCounters {
            tiles: self.tiles.len() as u64,
            chunks: self.chunks.len() as u64,
            ..self.counters
        }
    }

    fn keep_radius(&self) -> f64 {
        f64::from(self.distance_m) + RING_MARGIN_M + RING_KEEP_M
    }

    /// Copies the tiles of the cells near `eye` (or the last main view, at extract) out of
    /// `terrain` for the next frame, and lets go of the ones that left. Only tiles that are new
    /// or changed are copied.
    pub fn sync(&mut self, terrain: &Terrain, eye: Option<WorldPos>) {
        if let Some(eye) = eye {
            self.eye = Some(eye);
        }
        if self.terrain_id != Some(terrain.instance_id()) {
            self.terrain_id = Some(terrain.instance_id());
            for (_, tile) in std::mem::take(&mut self.tiles) {
                self.free_tiles.push(tile.slot);
            }
            self.uploads.clear();
            for chunk in self.chunks.values_mut() {
                chunk.fresh = false;
            }
        }
        let (splines, set) = {
            let s = self.handle.state();
            (Arc::clone(&s.splines), s.splines_set)
        };
        if set != self.splines_set {
            // View every tile again with the new distances: a revision no tile has.
            self.splines = splines;
            self.splines_set = set;
            for tile in self.tiles.values_mut() {
                tile.revision = u64::MAX;
            }
        }
        let Some(eye) = self.eye else {
            return;
        };
        let radius = self.keep_radius() + TILE_MARGIN_M;
        let mut wanted: Vec<CellId> = ring(&self.grid, eye, radius)
            .into_iter()
            .map(|(c, _)| c.cell(&self.grid))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let gone: Vec<CellId> = self
            .tiles
            .keys()
            .filter(|cell| {
                wanted.binary_search(cell).is_err() || terrain.tile_revision(**cell).is_none()
            })
            .copied()
            .collect();
        for cell in gone {
            if let Some(tile) = self.tiles.remove(&cell) {
                self.free_tiles.push(tile.slot);
                self.uploads.retain(|(slot, _)| *slot != tile.slot);
            }
            let grid = self.grid;
            let dropped: Vec<GroundCoverChunk> = self
                .chunks
                .keys()
                .filter(|c| c.cell(&grid) == cell)
                .copied()
                .collect();
            for chunk in dropped {
                self.drop_chunk(chunk);
            }
        }
        let tile_slots = slots_for(radius, self.grid.leaf_size_m);
        for cell in wanted {
            let (Some(tile), Some(revision)) = (terrain.tile(cell), terrain.tile_revision(cell))
            else {
                continue;
            };
            if self.tiles.get(&cell).map(|t| t.revision) == Some(revision) {
                continue;
            }
            let view = match GroundCoverTile::new(tile, &self.grid) {
                Ok(view) if self.splines.is_empty() => view,
                Ok(view) => view.with_splines(&self.splines, &self.grid),
                Err(_) => {
                    self.counters.refused_tiles += 1;
                    continue;
                }
            };
            let slot = match self.tiles.get(&cell) {
                Some(t) => t.slot,
                None => match self.take_tile_slot(tile_slots) {
                    Some(slot) => slot,
                    None => continue,
                },
            };
            let heights = tile.heights();
            let (lo, hi) = heights
                .iter()
                .fold((u16::MAX, 0u16), |(lo, hi), &h| (lo.min(h), hi.max(h)));
            let to_m = |q: u16| tile.height_offset_m() + f64::from(q) * tile.height_scale_m();
            self.tiles.insert(
                cell,
                TileSlot {
                    slot,
                    revision,
                    heights: (to_m(lo), to_m(hi)),
                },
            );
            self.uploads.retain(|(s, _)| *s != slot);
            self.uploads.push((slot, view));
            let grid = self.grid;
            for (c, chunk) in self.chunks.iter_mut() {
                if c.cell(&grid) == cell {
                    chunk.fresh = false;
                }
            }
        }
    }

    fn take_tile_slot(&mut self, limit: u32) -> Option<u32> {
        if let Some(slot) = self.free_tiles.pop() {
            return Some(slot);
        }
        let used = self.tiles.len() as u32;
        (used < limit).then_some(used)
    }

    fn drop_chunk(&mut self, chunk: GroundCoverChunk) {
        if let Some(c) = self.chunks.remove(&chunk) {
            self.free_chunks.push(c.slot);
            self.handle.state().chunks.remove(&chunk);
        }
    }

    /// Makes the pools large enough for the current distance; a pool that grows starts empty.
    fn ensure_pools(&mut self, device: &Device) -> Result<(), RenderError> {
        let keep = self.keep_radius();
        let tile_slots = slots_for(keep + TILE_MARGIN_M, self.grid.leaf_size_m);
        let chunk_slots = slots_for(keep, GROUND_COVER_CHUNK_M);
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        if let Some(p) = &gpu.pools
            && p.tile_slots >= tile_slots
            && p.chunk_slots >= chunk_slots
        {
            return Ok(());
        }
        let replaced = gpu.pools.is_some();
        if let Some(old) = gpu.pools.take() {
            for b in [
                old.tiles,
                old.tile_params,
                old.instances,
                old.args,
                old.origins,
                old.list,
                old.mesh_args,
            ] {
                device.destroy_buffer(b);
            }
        }
        let buffer = |label: &str, size: u64, usage: BufferUsage| {
            device.create_buffer(&BufferDesc::new(label, size.max(16), usage))
        };
        let store = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let meshes = !self.classes.is_empty();
        gpu.pools = Some(Pools {
            tile_slots,
            chunk_slots,
            tiles: buffer(
                "ground_cover.tiles",
                u64::from(tile_slots) * GroundCoverTile::WORDS as u64 * 4,
                store,
            )?,
            tile_params: buffer(
                "ground_cover.tile_params",
                u64::from(tile_slots) * 32,
                store,
            )?,
            instances: buffer(
                "ground_cover.instances",
                u64::from(chunk_slots) * u64::from(self.capacity) * 16,
                store | BufferUsage::COPY_SRC,
            )?,
            args: buffer(
                "ground_cover.args",
                u64::from(chunk_slots) * 16,
                store | BufferUsage::INDIRECT | BufferUsage::COPY_SRC,
            )?,
            origins: buffer("ground_cover.origins", u64::from(chunk_slots) * 16, store)?,
            list: buffer(
                "ground_cover.list",
                if meshes {
                    u64::from(chunk_slots) * u64::from(self.capacity) * 4
                } else {
                    0
                },
                store | BufferUsage::COPY_SRC,
            )?,
            mesh_args: buffer(
                "ground_cover.mesh_args",
                if meshes {
                    u64::from(chunk_slots) * u64::from(MESH_CLASSES) * 16
                } else {
                    0
                },
                store | BufferUsage::INDIRECT | BufferUsage::COPY_SRC,
            )?,
        });
        let mut shared = self.handle.state();
        if replaced {
            // Everything is uploaded (from the next extract) and scattered again.
            self.tiles.clear();
            self.free_tiles.clear();
            self.uploads.clear();
            self.chunks.clear();
            self.free_chunks.clear();
            shared.chunks.clear();
        }
        shared.instances = gpu.pools.as_ref().map(|p| p.instances);
        shared.args = gpu.pools.as_ref().map(|p| p.args);
        shared.capacity = self.capacity;
        if meshes {
            shared.list = gpu.pools.as_ref().map(|p| p.list);
            shared.mesh_args = gpu.pools.as_ref().map(|p| p.mesh_args);
        }
        Ok(())
    }

    /// The type table's rows: `[height, width, stiffness, cull]` (a mesh type's `[0, top,
    /// stiffness, cull]`), `[base, scale low]`, `[tip, scale high]`, `[shadow reach,
    /// interaction, 0, 0]`.
    fn type_bytes(&self) -> Vec<u8> {
        let max_type = (0..self.rules.len())
            .map(|r| usize::from(self.rules.type_index(r)) + 1)
            .max()
            .unwrap_or(1)
            .max(self.draw.len())
            .max(1);
        let mut rows = vec![[0f32; 4]; max_type * TYPE_ROWS];
        for (k, draw) in self.draw.iter().enumerate() {
            let Some(d) = draw else {
                continue;
            };
            let cull = if d.cull_distance_m > 0.0 {
                d.cull_distance_m.min(self.distance_m)
            } else {
                self.distance_m
            };
            rows[k * TYPE_ROWS] = match d.shape {
                GroundCoverShape::Tuft => [d.height_m, d.width_m, d.stiffness_m_s, cull],
                // No tuft (height 0); the mesh's top for its sway.
                GroundCoverShape::Mesh(m) => {
                    let top = self.meshes.tops.get(usize::from(m)).copied().unwrap_or(0.0);
                    [0.0, top, d.stiffness_m_s, cull]
                }
            };
            let [r, g, b] = d.base_colour;
            rows[k * TYPE_ROWS + 1] = [r, g, b, d.scale_range.0];
            let [r, g, b] = d.tip_colour;
            rows[k * TYPE_ROWS + 2] = [r, g, b, d.scale_range.1];
            let reach = ground_cover_shadow_reach(d, self.distance_m, self.shadow_distance_m);
            let interaction = if d.interaction.is_finite() {
                d.interaction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            rows[k * TYPE_ROWS + 3] = [reach, interaction, 0.0, 0.0];
        }
        rows.iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// The tallest a tuft or mesh can be, in metres.
    fn tallest_m(&self) -> f64 {
        self.draw
            .iter()
            .flatten()
            .map(|d| {
                let top = match d.shape {
                    GroundCoverShape::Tuft => d.height_m,
                    GroundCoverShape::Mesh(m) => {
                        self.meshes.tops.get(usize::from(m)).copied().unwrap_or(0.0)
                    }
                };
                f64::from(top * d.scale_range.1.max(d.scale_range.0))
            })
            .fold(0.0, f64::max)
    }

    /// How far a mesh can reach past its chunk's square, in metres (0 without meshes).
    fn widest_m(&self) -> f64 {
        self.draw
            .iter()
            .flatten()
            .filter_map(|d| match d.shape {
                GroundCoverShape::Tuft => None,
                GroundCoverShape::Mesh(m) => self
                    .meshes
                    .radii
                    .get(usize::from(m))
                    .map(|r| f64::from(r * d.scale_range.1.max(d.scale_range.0))),
            })
            .fold(0.0, f64::max)
    }

    /// Whether any drawn type is a tuft.
    fn has_tufts(&self) -> bool {
        self.draw
            .iter()
            .flatten()
            .any(|d| d.shape == GroundCoverShape::Tuft)
    }

    fn scatter(
        &mut self,
        device: &Device,
        jobs: &[(GroundCoverChunk, u32, u32)],
    ) -> Result<(), RenderError> {
        let (Some(gpu), true) = (&self.gpu, !jobs.is_empty()) else {
            return Ok(());
        };
        let Some(pools) = &gpu.pools else {
            return Ok(());
        };
        let mut job_words: Vec<u32> = Vec::with_capacity(jobs.len() * 8);
        for &(chunk, tile_slot, slot) in jobs {
            let local = chunk.offset_in_cell(&self.grid).unwrap_or([0, 0]);
            job_words.extend([tile_slot, chunk.x, chunk.z, slot]);
            job_words.extend([
                local[0],
                local[1],
                self.rules.chunk_hash(chunk),
                self.capacity,
            ]);
            let first = slot * self.capacity;
            device.write_buffer(
                pools.args,
                u64::from(slot) * 16,
                &words_bytes(&[TUFT_VERTICES, 0, 0, first]),
            )?;
        }
        device.write_buffer(gpu.jobs, 0, &words_bytes(&job_words))?;
        let group = BindGroupDesc::sequential(
            SCATTER_PASS,
            gpu.scatter_layout,
            vec![
                BindingResource::buffer(gpu.rules),
                BindingResource::buffer(pools.tiles),
                BindingResource::buffer(pools.tile_params),
                BindingResource::buffer(gpu.points),
                BindingResource::buffer(gpu.jobs),
                BindingResource::buffer(pools.instances),
                BindingResource::buffer(pools.args),
            ],
        );
        let pipeline = gpu.scatter;
        let groups_x = self.capacity.div_ceil(64);
        let count = jobs.len() as u32;
        // The scattered chunks' mesh instances sorted by class, in the same submission.
        let compact = gpu.mesh.as_ref().map(|m| {
            (
                m.compact,
                BindGroupDesc::sequential(
                    GROUND_COVER_COMPACT_PASS,
                    m.compact_layout,
                    vec![
                        BindingResource::buffer(m.table),
                        BindingResource::buffer(gpu.jobs),
                        BindingResource::buffer(pools.args),
                        BindingResource::buffer(pools.instances),
                        BindingResource::buffer(pools.list),
                        BindingResource::buffer(pools.mesh_args),
                    ],
                ),
            )
        });
        device.submit_with(SCATTER_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(SCATTER_PASS));
            encoder.set_pipeline(pipeline);
            encoder.bind_transient(0, &group);
            encoder.dispatch(groups_x, count, 1);
            encoder.end_compute_pass();
            if let Some((compact, group)) = &compact {
                encoder.begin_compute_pass(&ComputePassDesc::new(GROUND_COVER_COMPACT_PASS));
                encoder.set_pipeline(*compact);
                encoder.bind_transient(0, group);
                encoder.dispatch(1, count, 1);
                encoder.end_compute_pass();
            }
        });
        self.counters.scatters += u64::from(count);
        Ok(())
    }
}

impl GroundCoverFeature {
    /// `foliage.interaction_window_m` in use.
    pub fn interaction_window_m(&self) -> f32 {
        self.window_m
    }

    /// `foliage.interaction_decay_s` in use.
    pub fn interaction_decay_s(&self) -> f32 {
        self.decay_s
    }

    /// Steps the interaction field for this frame around `eye` with the handle's stamps and
    /// clock (TERR-10). A step that changes nothing is not dispatched.
    fn step_interaction(&mut self, device: &Device, eye: WorldPos) -> Result<(), RenderError> {
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let (stamps, time) = {
            let mut s = self.handle.state();
            (std::mem::take(&mut s.stamps), s.interaction_time)
        };
        let dt = match (self.field_time, time) {
            (Some(last), Some(now)) => ((now - last) as f32).clamp(0.0, MAX_INTERACTION_DT_S),
            _ => 0.0,
        };
        self.field_time = time;
        let step = InteractionStep::plan(
            self.field_window,
            eye,
            self.window_m,
            dt,
            self.decay_s,
            &stamps,
        );
        self.field_window = Some(InteractionWindow {
            origin: step.origin,
            window_m: self.window_m,
        });
        self.handle.state().field_origin = Some(step.origin);
        if step.idle {
            return Ok(());
        }
        device.write_buffer(gpu.step, 0, &words_bytes(&step.words))?;
        let group = BindGroupDesc::sequential(
            INTERACTION_PASS,
            gpu.interaction_layout,
            vec![
                BindingResource::buffer(gpu.field),
                BindingResource::buffer(gpu.step),
            ],
        );
        let pipeline = gpu.interaction;
        let groups = (INTERACTION_TEXELS * INTERACTION_TEXELS).div_ceil(64);
        device.submit_with(INTERACTION_PASS, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new(INTERACTION_PASS));
            encoder.set_pipeline(pipeline);
            encoder.bind_transient(0, &group);
            encoder.dispatch(groups, 1, 1);
            encoder.end_compute_pass();
        });
        self.counters.interaction_steps += 1;
        Ok(())
    }

    /// The compaction pipeline, the mesh stage and the mesh pools, when there are mesh types.
    fn register_meshes(
        &mut self,
        ctx: &mut PrepareContext<'_>,
    ) -> Result<Option<MeshGpu>, RenderError> {
        let refuse =
            |err: String| RenderError::Rhi(RhiError::Device(format!("ground cover: {err}")));
        // A mesh shape with no `with_meshes` is refused here.
        mesh_classes(&self.draw, self.meshes.ranges.len()).map_err(|e| refuse(e.to_string()))?;
        if self.classes.is_empty() {
            return Ok(None);
        }
        let device = ctx.device;
        let compact_layout = device.create_bind_group_layout(&compact_layout_desc())?;
        let compact = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: GROUND_COVER_COMPACT_PASS.to_string(),
                shader: ctx.shaders.stage(&compact_wgsl(), "cs_compact"),
                layouts: vec![compact_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let stage = {
            let Some(mut runtime) = self.runtime() else {
                return Err(refuse("no material runtime".into()));
            };
            match runtime.foliage_stage(GROUND_COVER_MESH_STAGE) {
                Some(stage) => stage,
                None => runtime
                    .add_foliage_stage(ground_cover_mesh_stage())
                    .map_err(|err| refuse(err.to_string()))?,
            }
        };
        let data_layout = device.create_bind_group_layout(&mesh_data_layout_desc())?;
        let store = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let upload = |label: &str, bytes: Vec<u8>| -> Result<Buffer, RenderError> {
            let buffer = device.create_buffer(&BufferDesc::new(
                label,
                (bytes.len() as u64).max(16),
                store,
            ))?;
            device.write_buffer(buffer, 0, &bytes)?;
            Ok(buffer)
        };
        let floats: Vec<u8> = self
            .meshes
            .vertices
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        Ok(Some(MeshGpu {
            compact,
            compact_layout,
            stage,
            data_layout,
            table: upload(
                "ground_cover.mesh_table",
                words_bytes(&mesh_table_words(&self.classes, &self.meshes)),
            )?,
            vertices: upload("ground_cover.mesh_vertices", floats)?,
            indices: upload(
                "ground_cover.mesh_indices",
                words_bytes(&self.meshes.indices),
            )?,
        }))
    }
}

fn words_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

pub(crate) fn storage_layout(
    label: &str,
    stages: ShaderStages,
    kinds: &[BindingType],
) -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        label,
        kinds
            .iter()
            .enumerate()
            .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
            .collect(),
    )
}

impl RenderFeature for GroundCoverFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees the scatter's tables, the pools, the mesh buffers, the interaction field and the
    /// windless texture, and clears the handle's copies of them (REND-55).
    fn destroy(&mut self, device: &Device) {
        if let Some(gpu) = self.gpu.take() {
            device.destroy_texture(gpu.no_wind);
            for buffer in [
                gpu.rules,
                gpu.points,
                gpu.jobs,
                gpu.types,
                gpu.uniform,
                gpu.field,
                gpu.step,
            ] {
                device.destroy_buffer(buffer);
            }
            if let Some(pools) = gpu.pools {
                for buffer in [
                    pools.tiles,
                    pools.tile_params,
                    pools.instances,
                    pools.args,
                    pools.origins,
                    pools.list,
                    pools.mesh_args,
                ] {
                    device.destroy_buffer(buffer);
                }
            }
            if let Some(mesh) = gpu.mesh {
                for buffer in [mesh.table, mesh.vertices, mesh.indices] {
                    device.destroy_buffer(buffer);
                }
            }
        }
        if let Ok(mut shared) = self.handle.0.lock() {
            shared.instances = None;
            shared.args = None;
            shared.list = None;
            shared.mesh_args = None;
            shared.field = None;
            shared.chunks.clear();
        }
        self.tiles.clear();
        self.chunks.clear();
    }

    fn uses(&self) -> Vec<ResourceUse> {
        gbuffer_uses(InsertionPoint::VisibilityBuffer, UseKind::Modify)
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let read = BindingType::STORAGE_READ;
        let scatter_layout = device.create_bind_group_layout(&storage_layout(
            SCATTER_PASS,
            ShaderStages::COMPUTE,
            &[
                read,
                read,
                read,
                read,
                read,
                BindingType::STORAGE_RW,
                BindingType::STORAGE_RW,
            ],
        ))?;
        let scatter = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: SCATTER_PASS.to_string(),
                shader: ctx.shaders.stage(&scatter_wgsl(), "cs_scatter"),
                layouts: vec![scatter_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let stage = {
            let Some(mut runtime) = self.runtime() else {
                return Err(RenderError::Rhi(RhiError::Device(
                    "ground cover: no material runtime".into(),
                )));
            };
            match runtime.foliage_stage(GROUND_COVER_STAGE) {
                Some(stage) => stage,
                None => runtime
                    .add_foliage_stage(ground_cover_stage())
                    .map_err(|err| {
                        RenderError::Rhi(RhiError::Device(format!("ground cover: {err}")))
                    })?,
            }
        };
        let data_layout = device.create_bind_group_layout(&data_layout_desc())?;
        let inputs_layout = device.create_bind_group_layout(&inputs_layout_desc())?;
        let interaction_layout = device.create_bind_group_layout(&storage_layout(
            INTERACTION_PASS,
            ShaderStages::COMPUTE,
            &[BindingType::STORAGE_RW, BindingType::UniformBuffer],
        ))?;
        let interaction = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: INTERACTION_PASS.to_string(),
                shader: ctx.shaders.stage(&interaction_wgsl(), "cs_interaction"),
                layouts: vec![interaction_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let mesh = self.register_meshes(ctx)?;
        let mut wind = TextureDesc::d2(
            "ground_cover.no_wind",
            1,
            1,
            Format::Rgba32Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        );
        wind.dimension = TextureDimension::D3;
        let points: Vec<u32> = GroundCoverPoints::get()
            .points()
            .iter()
            .map(|p| u32::from(p[0]) | u32::from(p[1]) << 16)
            .collect();
        let buffer = |label: &str, size: u64, usage: BufferUsage| {
            device.create_buffer(&BufferDesc::new(label, size.max(16), usage))
        };
        let store = BufferUsage::STORAGE | BufferUsage::COPY_DST;
        let points_buffer = buffer("ground_cover.points", points.len() as u64 * 4, store)?;
        device.write_buffer(points_buffer, 0, &words_bytes(&points))?;
        let rule_bytes = (GROUND_COVER_RULES_HEADER
            + euc_terrain::MAX_GROUND_COVER_RULES * GROUND_COVER_RULE_WORDS)
            as u64
            * 4;
        self.gpu = Some(Gpu {
            scatter,
            scatter_layout,
            stage,
            data_layout,
            inputs_layout,
            no_wind: device.create_texture(&wind)?,
            rules: buffer("ground_cover.rules", rule_bytes, store)?,
            points: points_buffer,
            jobs: buffer(
                "ground_cover.jobs",
                MAX_SCATTERS_PER_FRAME as u64 * 32,
                store,
            )?,
            types: buffer("ground_cover.types", 256 * TYPE_ROWS as u64 * 16, store)?,
            uniform: buffer(
                "ground_cover.draw",
                DRAW_UNIFORM_BYTES,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            )?,
            pools: None,
            mesh,
            interaction,
            interaction_layout,
            field: buffer(
                "ground_cover.interaction_field",
                u64::from(INTERACTION_TEXELS * INTERACTION_TEXELS) * 4,
                store | BufferUsage::COPY_SRC,
            )?,
            step: buffer(
                "ground_cover.interaction_step",
                STEP_WORDS as u64 * 4,
                BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            )?,
        });
        if let Some(gpu) = &self.gpu {
            let mut shared = self.handle.state();
            shared.field = Some(gpu.field);
            shared.field_origin = None;
        }
        self.field_window = None;
        self.rules_dirty = true;
        Ok(())
    }

    fn extract(&mut self, world: &World, _out: &mut RenderWorld) {
        if let Some(terrain) = world.resource::<Terrain>() {
            self.sync(terrain, None);
        }
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.visible.clear();
        self.counters.shadow_drawn = 0;
        self.counters.mesh_drawn = 0;
        if self.gpu.is_none() {
            return Ok(());
        }
        let eye = ctx
            .views
            .iter()
            .find(|view| view.kind == ViewKind::Main)
            .or(ctx.views.first())
            .map(|view| view.position);
        let Some(eye) = eye else {
            return Ok(());
        };
        self.eye = Some(eye);
        let device = ctx.device;
        self.ensure_pools(device)?;
        let Some(gpu) = &self.gpu else {
            return Ok(());
        };
        let Some(pools) = &gpu.pools else {
            return Ok(());
        };
        let (tiles_buf, params_buf, origins_buf) = (pools.tiles, pools.tile_params, pools.origins);
        let chunk_slots = pools.chunk_slots;
        let (rules_buf, types_buf, uniform_buf) = (gpu.rules, gpu.types, gpu.uniform);
        if std::mem::take(&mut self.rules_dirty) {
            device.write_buffer(rules_buf, 0, &words_bytes(&self.rules.rule_words()))?;
            self.types_dirty = true;
            for chunk in self.chunks.values_mut() {
                chunk.fresh = false;
            }
        }
        if std::mem::take(&mut self.types_dirty) {
            device.write_buffer(types_buf, 0, &self.type_bytes())?;
        }
        for (slot, tile) in std::mem::take(&mut self.uploads) {
            let at = u64::from(slot) * GroundCoverTile::WORDS as u64 * 4;
            device.write_buffer(tiles_buf, at, &words_bytes(tile.words()))?;
            device.write_buffer(
                params_buf,
                u64::from(slot) * 32,
                &words_bytes(&tile.params()),
            )?;
        }

        // The ring: drop what is out of reach, then scatter the nearest missing or stale chunks.
        let keep = self.keep_radius();
        let far: Vec<GroundCoverChunk> = self
            .chunks
            .keys()
            .filter(|c| chunk_distance(**c, &self.grid, eye.0.x, eye.0.z) > keep)
            .copied()
            .collect();
        for chunk in far {
            self.drop_chunk(chunk);
        }
        let want = f64::from(self.distance_m) + RING_MARGIN_M;
        let mut jobs = Vec::new();
        for (chunk, _) in ring(&self.grid, eye, want) {
            if jobs.len() >= MAX_SCATTERS_PER_FRAME {
                break;
            }
            if self.chunks.get(&chunk).is_some_and(|c| c.fresh) {
                continue;
            }
            let Some(tile) = self.tiles.get(&chunk.cell(&self.grid)) else {
                continue;
            };
            let tile_slot = tile.slot;
            let slot = match self.chunks.get(&chunk) {
                Some(c) => c.slot,
                None => match self.free_chunks.pop() {
                    Some(slot) => slot,
                    None if (self.chunks.len() as u32) < chunk_slots => self.chunks.len() as u32,
                    None => continue,
                },
            };
            self.chunks.insert(chunk, ChunkSlot { slot, fresh: true });
            self.handle.state().chunks.insert(chunk, slot);
            jobs.push((chunk, tile_slot, slot));
        }
        self.scatter(device, &jobs)?;
        self.step_interaction(device, eye)?;

        // Where each slot's chunk is, relative to the scene origin.
        let origin = ctx.scene.origin();
        let mut origins = vec![0f32; chunk_slots as usize * 4];
        for (chunk, c) in &self.chunks {
            let rel = chunk.min_corner(&self.grid).relative_to(origin);
            let o = &mut origins[c.slot as usize * 4..][..4];
            o.copy_from_slice(&[rel.x, rel.y, rel.z, 0.0]);
        }
        let bytes: Vec<u8> = origins.iter().flat_map(|v| v.to_le_bytes()).collect();
        device.write_buffer(origins_buf, 0, &bytes)?;

        let wind = self.handle.wind();
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let velocity = if finite(wind.velocity_m_s) {
            wind.velocity_m_s
        } else {
            Vec3::ZERO
        };
        let volume = wind.volume.filter(|v| {
            finite(v.extent_m) && v.extent_m.x.min(v.extent_m.y).min(v.extent_m.z) > 0.0
        });
        let mut u = [0f32; DRAW_UNIFORM_BYTES as usize / 4];
        u[..4].copy_from_slice(&[velocity.x, velocity.y, velocity.z, 0.0]);
        if let Some(v) = volume {
            let size = device
                .texture_desc(v.texture)
                .map(|d| d.extent)
                .unwrap_or([1, 1, 1]);
            let min = v.min_corner.relative_to(origin);
            u[3] = 1.0;
            u[4..8].copy_from_slice(&[min.x, min.y, min.z, 0.0]);
            u[8..12].copy_from_slice(&[
                size[0] as f32 / v.extent_m.x,
                size[1] as f32 / v.extent_m.y,
                size[2] as f32 / v.extent_m.z,
                0.0,
            ]);
        }
        u[12] = self.distance_m;
        u[13] = f32::from_bits(self.capacity);
        // The main view's eye: every view fades the tufts as the camera sees them.
        let eye_rel = eye.relative_to(origin);
        u[16..20].copy_from_slice(&[eye_rel.x, eye_rel.y, eye_rel.z, 0.0]);
        // The interaction field's window: its corner relative to the scene origin, texels a
        // metre, and the corner's texel modulo the field's side (TERR-10).
        if let Some(w) = self.field_window {
            let texel_m = f64::from(w.window_m) / f64::from(INTERACTION_TEXELS);
            let corner = WorldPos(euc_math::DVec3::new(
                w.origin[0] as f64 * texel_m,
                0.0,
                w.origin[1] as f64 * texel_m,
            ))
            .relative_to(origin);
            u[20..24].copy_from_slice(&[corner.x, corner.z, (1.0 / texel_m) as f32, 1.0]);
            let side = i64::from(INTERACTION_TEXELS);
            u[24] = f32::from_bits(w.origin[0].rem_euclid(side) as u32);
            u[25] = f32::from_bits(w.origin[1].rem_euclid(side) as u32);
        }
        device.write_buffer(
            uniform_buf,
            0,
            &u.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>(),
        )?;
        Ok(())
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let shadow = view.kind == ViewKind::Shadow;
        if !shadow && (view.kind != ViewKind::Main || graph.texture(GBUFFER_ALBEDO).is_none()) {
            return;
        }
        let Some(gpu) = &self.gpu else {
            return;
        };
        let Some(pools) = &gpu.pools else {
            return;
        };
        if !ctx.device.caps().indirect_first_instance {
            if !shadow {
                self.counters.unsupported += 1;
            }
            return;
        }
        // Main views draw what is within the distance of their eye; shadow views what casts,
        // within the largest shadow reach of the main view's eye.
        let (reach, centre) = if shadow {
            let Some(eye) = self.eye else {
                return;
            };
            (f64::from(self.shadow_reach_m()), eye.0)
        } else {
            (f64::from(self.distance_m), view.position.0)
        };
        if reach <= 0.0 {
            return;
        }
        let origin = ctx.scene.origin();
        let planes = (view.jitter_matrix() * view.view_proj(origin)).frustum_planes();
        let tall = self.tallest_m() + 1.0;
        let wide = self.widest_m();
        let mut slots = Vec::new();
        for (chunk, c) in &self.chunks {
            if chunk_distance(*chunk, &self.grid, centre.x, centre.z) > reach {
                continue;
            }
            let Some(tile) = self.tiles.get(&chunk.cell(&self.grid)) else {
                continue;
            };
            let min = chunk.min_corner(&self.grid);
            let lo = WorldPos(euc_math::DVec3::new(
                min.0.x - wide,
                tile.heights.0 - 1.0,
                min.0.z - wide,
            ))
            .relative_to(origin);
            let hi = WorldPos(euc_math::DVec3::new(
                min.0.x + GROUND_COVER_CHUNK_M + wide,
                tile.heights.1 + tall,
                min.0.z + GROUND_COVER_CHUNK_M + wide,
            ))
            .relative_to(origin);
            let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
            let inside = planes.iter().all(|p| {
                let mut d = p[3];
                for axis in 0..3 {
                    d += p[axis] * if p[axis] >= 0.0 { hi[axis] } else { lo[axis] };
                }
                d >= 0.0
            });
            if inside {
                slots.push(c.slot);
            }
        }
        if shadow {
            self.counters.shadow_drawn += slots.len() as u64;
        } else {
            self.counters.drawn = slots.len() as u64;
        }
        if slots.is_empty() {
            return;
        }
        // The materials' pipelines and instances for this view's pass, valid for this frame:
        // one for the tufts, one for each mesh type (TERR-22).
        let pass_kind = if shadow {
            FoliagePass::Shadow
        } else {
            FoliagePass::GBuffer
        };
        let (material, type_materials) = {
            let s = self.handle.state();
            (s.material, s.type_materials.clone())
        };
        let mesh_reaches: Vec<f32> = self
            .classes
            .iter()
            .map(|&(ty, _)| {
                self.draw
                    .get(usize::from(ty))
                    .copied()
                    .flatten()
                    .map_or(0.0, |d| {
                        ground_cover_shadow_reach(&d, self.distance_m, self.shadow_distance_m)
                    })
            })
            .collect();
        let has_tufts = self.has_tufts();
        let (tufts, meshes, unshaded) = {
            let Some(mut runtime) = self.runtime() else {
                return;
            };
            let mut unshaded = 0u64;
            let tufts = if has_tufts {
                let draw = runtime.foliage_draw(material, gpu.stage, pass_kind);
                unshaded += u64::from(draw.is_none());
                draw
            } else {
                None
            };
            let mut meshes = Vec::new();
            if let Some(mesh) = &gpu.mesh {
                for (class, &(ty, _)) in self.classes.iter().enumerate() {
                    if shadow && mesh_reaches[class] <= 0.0 {
                        continue;
                    }
                    let chosen = type_materials.get(&ty).copied().or(material);
                    match runtime.foliage_draw(chosen, mesh.stage, pass_kind) {
                        Some(draw) => meshes.push((draw, class as u32)),
                        None => unshaded += 1,
                    }
                }
            }
            (tufts, meshes, unshaded)
        };
        self.counters.unshaded += unshaded;
        self.counters.fallback += tufts.iter().filter(|d| d.fallback).count() as u64
            + meshes.iter().filter(|(d, _)| d.fallback).count() as u64;
        if !shadow {
            self.counters.mesh_drawn = (meshes.len() * slots.len()) as u64;
        }
        if tufts.is_none() && meshes.is_empty() {
            return;
        }
        let (data_layout, inputs_layout, view_layout) =
            (gpu.data_layout, gpu.inputs_layout, ctx.view_layout);
        let wind_texture = self.handle.wind().volume.map_or(gpu.no_wind, |v| v.texture);
        let data = vec![
            BindingResource::buffer(pools.instances),
            BindingResource::buffer(pools.origins),
            BindingResource::buffer(gpu.types),
            BindingResource::buffer(gpu.uniform),
        ];
        let mesh_data = gpu.mesh.as_ref().map(|m| {
            let mut d = data.clone();
            d.extend([
                BindingResource::buffer(pools.list),
                BindingResource::buffer(m.vertices),
                BindingResource::buffer(m.indices),
            ]);
            (m.data_layout, d)
        });
        let inputs = vec![
            BindingResource::Texture(wind_texture),
            BindingResource::buffer(gpu.field),
        ];
        let (args, mesh_args) = (pools.args, pools.mesh_args);
        let name = if shadow {
            GROUND_COVER_SHADOW_PASS
        } else {
            GROUND_COVER_PASS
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
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    let view_group = BindGroupDesc::sequential(
                        "renderer.view",
                        view_layout,
                        vec![BindingResource::buffer(view)],
                    );
                    let inputs_group =
                        BindGroupDesc::sequential("ground_cover.inputs", inputs_layout, inputs);
                    if let Some(draw) = tufts {
                        ctx.encoder.set_pipeline(draw.pipeline);
                        ctx.bind_desc(0, &view_group);
                        ctx.bind_sequential(1, GROUND_COVER_PASS, data_layout, data);
                        ctx.bind_desc(2, &inputs_group);
                        ctx.encoder.set_bind_group(3, draw.bind_group);
                        for &slot in &slots {
                            ctx.encoder.draw_indirect(args, u64::from(slot) * 16);
                        }
                    }
                    if let Some((mesh_layout, mesh_data)) = mesh_data {
                        let group =
                            BindGroupDesc::sequential("ground_cover.mesh", mesh_layout, mesh_data);
                        for (draw, class) in meshes {
                            ctx.encoder.set_pipeline(draw.pipeline);
                            ctx.bind_desc(0, &view_group);
                            ctx.bind_desc(1, &group);
                            ctx.bind_desc(2, &inputs_group);
                            ctx.encoder.set_bind_group(3, draw.bind_group);
                            for &slot in &slots {
                                let at = u64::from(slot * MESH_CLASSES + class) * 16;
                                ctx.encoder.draw_indirect(mesh_args, at);
                            }
                        }
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        &[
            GROUND_COVER_DISTANCE,
            GROUND_COVER_DENSITY,
            COMPETITIVE,
            GROUND_COVER_SHADOW_DISTANCE,
            INTERACTION_WINDOW,
            INTERACTION_DECAY,
        ]
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            GROUND_COVER_DISTANCE => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                self.asked_distance_m = v.clamp(20.0, 250.0) as f32;
            }
            GROUND_COVER_DENSITY => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                self.asked_density = if v.is_nan() {
                    1.0
                } else {
                    v.clamp(0.0, 2.0) as f32
                };
            }
            COMPETITIVE => {
                let Some(on) = value.as_bool() else {
                    return false;
                };
                self.competitive = on;
            }
            GROUND_COVER_SHADOW_DISTANCE => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                let v = if v.is_nan() {
                    0.0
                } else {
                    v.clamp(0.0, 250.0) as f32
                };
                if v != self.shadow_distance_m {
                    self.shadow_distance_m = v;
                    // The type table holds the reaches; what grows is unchanged.
                    self.types_dirty = true;
                }
                return true;
            }
            INTERACTION_WINDOW => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                // A new size starts the field straight at its next step.
                self.window_m = if v.is_nan() {
                    DEFAULT_INTERACTION_WINDOW_M
                } else {
                    v.clamp(16.0, 256.0) as f32
                };
                return true;
            }
            INTERACTION_DECAY => {
                let Some(v) = value.as_f64() else {
                    return false;
                };
                self.decay_s = if v.is_nan() {
                    DEFAULT_INTERACTION_DECAY_S
                } else {
                    v.clamp(1.0, 120.0) as f32
                };
                return true;
            }
            _ => return false,
        }
        self.clamp_settings();
        true
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let c = GroundCoverFeature::counters(self);
        vec![
            ("ground_cover.tiles", c.tiles),
            ("ground_cover.refused_tiles", c.refused_tiles),
            ("ground_cover.chunks", c.chunks),
            ("ground_cover.scatters", c.scatters),
            ("ground_cover.drawn", c.drawn),
            ("ground_cover.unsupported", c.unsupported),
            ("ground_cover.shadow_drawn", c.shadow_drawn),
            ("ground_cover.fallback", c.fallback),
            ("ground_cover.unshaded", c.unshaded),
            ("ground_cover.mesh_drawn", c.mesh_drawn),
            ("ground_cover.interaction_steps", c.interaction_steps),
        ]
    }
}

const DRAW_UNIFORM_BYTES: u64 = 7 * 16;

/// The scatter: `euc_terrain::scatter_ground_cover` in WGSL, integers only. Group 0: the rules,
/// the tile pool's words and parameters, the point tile, the frame's jobs (two `vec4<u32>` a
/// chunk: tile slot, chunk x, chunk z, instance slot; offset in the cell x and z, the chunk's
/// hash, the slot's capacity), the instances and the `draw_indirect` arguments.
pub fn scatter_wgsl() -> String {
    format!(
        "const TILE_WORDS: u32 = {}u;\nconst WEIGHTS_AT: u32 = {}u;\nconst QUADS_AT: u32 = {}u;\nconst SPLINES_AT: u32 = {}u;\nconst RULES_HEADER: u32 = {}u;\nconst RULE_WORDS: u32 = {}u;\n{SCATTER_WGSL}",
        GroundCoverTile::WORDS,
        GroundCoverTile::WEIGHTS_AT,
        GroundCoverTile::QUADS_AT,
        GroundCoverTile::SPLINES_AT,
        GROUND_COVER_RULES_HEADER,
        GROUND_COVER_RULE_WORDS,
    )
}

/// The scatter's body; [`scatter_wgsl`] puts the layout constants in front of it.
pub const SCATTER_WGSL: &str = r#"
struct Job {
    a: vec4<u32>,
    b: vec4<u32>,
};
@group(0) @binding(0) var<storage, read> rules: array<u32>;
@group(0) @binding(1) var<storage, read> tiles: array<u32>;
@group(0) @binding(2) var<storage, read> tile_params: array<u32>;
@group(0) @binding(3) var<storage, read> points: array<u32>;
@group(0) @binding(4) var<storage, read> jobs: array<Job>;
@group(0) @binding(5) var<storage, read_write> instances: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read_write> args: array<atomic<u32>>;

const SAMPLES: u32 = 129u;
const QUADS: u32 = 128u;
const RULE_HEADER: u32 = 8u;
const CURVE_WORDS: u32 = 33u;

var<private> tile_base: u32;

fn fmix32(x: u32) -> u32 {
    var h = x;
    h = h ^ (h >> 16u);
    h = h * 0x85ebca6bu;
    h = h ^ (h >> 13u);
    h = h * 0xc2b2ae35u;
    return h ^ (h >> 16u);
}

fn hash2(a: u32, b: u32) -> u32 {
    return fmix32(a ^ fmix32(b + 0x9e3779b9u));
}

fn height(i: u32, j: u32) -> i32 {
    let k = j * SAMPLES + i;
    let w = tiles[tile_base + k / 2u];
    return i32(select(w >> 16u, w & 0xffffu, (k & 1u) == 0u));
}

fn weight(slot: u32, i: u32, j: u32) -> u32 {
    let w = tiles[tile_base + WEIGHTS_AT + (slot / 4u) * SAMPLES * SAMPLES + j * SAMPLES + i];
    return (w >> (8u * (slot % 4u))) & 255u;
}

fn spline_at(i: u32, j: u32, shift: u32) -> u32 {
    return (tiles[tile_base + SPLINES_AT + j * SAMPLES + i] >> shift) & 255u;
}

fn slot_of(pbase: u32, id: u32) -> u32 {
    for (var k = 0u; k < 8u; k = k + 1u) {
        if (((tile_params[pbase + 3u + k / 4u] >> (8u * (k % 4u))) & 255u) == id) {
            return k;
        }
    }
    return 255u;
}

fn curve_at(base: u32, x: i32) -> i32 {
    let n = rules[base];
    if (n == 0u) {
        return 32768;
    }
    if (x <= bitcast<i32>(rules[base + 1u])) {
        return bitcast<i32>(rules[base + 2u]);
    }
    for (var k = 0u; k + 1u < n; k = k + 1u) {
        let x0 = bitcast<i32>(rules[base + 1u + 2u * k]);
        let x1 = bitcast<i32>(rules[base + 3u + 2u * k]);
        if (x < x1) {
            var span = bitcast<u32>(x1 - x0);
            var dx = bitcast<u32>(x - x0);
            loop {
                if (span < 65536u) {
                    break;
                }
                span = span >> 1u;
                dx = dx >> 1u;
            }
            let t = bitcast<i32>((dx << 15u) / max(span, 1u));
            let y0 = bitcast<i32>(rules[base + 2u + 2u * k]);
            let y1 = bitcast<i32>(rules[base + 4u + 2u * k]);
            return y0 + (((y1 - y0) * t) >> 15u);
        }
    }
    return bitcast<i32>(rules[base + 2u * n]);
}

fn noise_axis(v: u32, period: u32) -> vec2<u32> {
    let cell = v / period;
    var span = period;
    var rem = v % period;
    loop {
        if (span < 2097152u) {
            break;
        }
        span = span >> 1u;
        rem = rem >> 1u;
    }
    let f = (rem << 10u) / span;
    return vec2<u32>(cell, (((f * f) >> 10u) * (3072u - 2u * f)) >> 10u);
}

fn noise_value(seed: u32, x: u32, z: u32) -> i32 {
    return i32(hash2(hash2(seed, x), z) & 0xffffu) - 32768;
}

fn noise_lerp(a: i32, b: i32, t: i32) -> i32 {
    return a + (((b - a) * t) >> 10u);
}

fn value_noise(seed: u32, period: u32, wx: u32, wz: u32) -> i32 {
    let ax = noise_axis(wx, period);
    let az = noise_axis(wz, period);
    let sx = i32(ax.y);
    let sz = i32(az.y);
    let near = noise_lerp(noise_value(seed, ax.x, az.x), noise_value(seed, ax.x + 1u, az.x), sx);
    let far = noise_lerp(noise_value(seed, ax.x, az.x + 1u), noise_value(seed, ax.x + 1u, az.x + 1u), sx);
    return noise_lerp(near, far, sz);
}

@compute @workgroup_size(64)
fn cs_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let job = jobs[gid.y];
    let index = gid.x;
    if (index >= job.b.w) {
        return;
    }
    tile_base = job.a.x * TILE_WORDS;
    let pbase = job.a.x * 8u;
    let packed = points[index];
    let px = packed & 0xffffu;
    let pz = packed >> 16u;
    let spacing = tile_params[pbase + 2u];
    let lx = job.b.x + px;
    let lz = job.b.y + pz;
    let qi = lx / spacing;
    let qj = lz / spacing;
    if (qi >= QUADS || qj >= QUADS) {
        return;
    }
    let fx = ((lx % spacing) << 10u) / spacing;
    let fz = ((lz % spacing) << 10u) / spacing;
    let quad = tiles[tile_base + QUADS_AT + qj * QUADS + qi];
    if ((quad & 0x8000u) != 0u) {
        return;
    }
    let fxi = i32(fx);
    let fzi = i32(fz);
    var hq: i32;
    var slope: u32;
    if (fx + fz <= 1024u) {
        let h00 = height(qi, qj);
        hq = h00 * 1024 + fxi * (height(qi + 1u, qj) - h00) + fzi * (height(qi, qj + 1u) - h00);
        slope = quad & 0x7fffu;
    } else {
        let h11 = height(qi + 1u, qj + 1u);
        hq = h11 * 1024 - (1024 - fxi) * (h11 - height(qi, qj + 1u)) - (1024 - fzi) * (h11 - height(qi + 1u, qj));
        slope = quad >> 16u;
    }
    let y = bitcast<i32>(tile_params[pbase]) + (hq >> tile_params[pbase + 1u]);
    let draw = hash2(job.b.z, index);
    let u = draw & 0xffffu;
    let wx = job.a.y * 65536u + px;
    let wz = job.a.z * 65536u + pz;
    var sum = 0u;
    let count = rules[0];
    for (var r = 0u; r < count; r = r + 1u) {
        let rb = RULES_HEADER + r * RULE_WORDS;
        let info = rules[rb + 1u];
        var chance = rules[rb];
        let layers = (info >> 16u) & 255u;
        if (layers > 0u) {
            var best = 0;
            for (var k = 0u; k < layers; k = k + 1u) {
                let id = (rules[rb + 5u] >> (8u * k)) & 255u;
                let slot = slot_of(pbase, id);
                var wq = 0;
                if (slot != 255u) {
                    let a = weight(slot, qi, qj) * (1024u - fx) + weight(slot, qi + 1u, qj) * fx;
                    let b = weight(slot, qi, qj + 1u) * (1024u - fx) + weight(slot, qi + 1u, qj + 1u) * fx;
                    wq = i32((a * (1024u - fz) + b * fz) >> 10u);
                }
                best = max(best, curve_at(rb + RULE_HEADER + k * CURVE_WORDS, wq));
            }
            chance = (chance * u32(best)) >> 15u;
        }
        chance = (chance * u32(curve_at(rb + RULE_HEADER + 4u * CURVE_WORDS, i32(slope)))) >> 15u;
        chance = (chance * u32(curve_at(rb + RULE_HEADER + 5u * CURVE_WORDS, y))) >> 15u;
        if (((info >> 24u) & 1u) != 0u) {
            let n = value_noise(rules[rb + 3u], rules[rb + 4u], wx, wz);
            chance = (chance * u32(curve_at(rb + RULE_HEADER + 6u * CURVE_WORDS, n))) >> 15u;
        }
        if (((info >> 25u) & 1u) != 0u) {
            let shift = 8u * ((info >> 26u) & 3u);
            let a = spline_at(qi, qj, shift) * (1024u - fx) + spline_at(qi + 1u, qj, shift) * fx;
            let b = spline_at(qi, qj + 1u, shift) * (1024u - fx) + spline_at(qi + 1u, qj + 1u, shift) * fx;
            let d = i32((a * (1024u - fz) + b * fz) >> 10u);
            chance = (chance * u32(curve_at(rb + RULE_HEADER + 7u * CURVE_WORDS, d))) >> 15u;
        }
        sum = sum + chance;
        if (u < sum) {
            let look = hash2(draw, rules[rb + 2u]);
            let at = atomicAdd(&args[job.a.w * 4u + 1u], 1u);
            instances[job.a.w * job.b.w + at] = vec4<u32>(
                px | (pz << 16u),
                bitcast<u32>(y),
                (info & 0xffffu) | (look & 0xffff0000u),
                hash2(look, 0x51edu),
            );
            return;
        }
    }
}
"#;

/// The tuft: group 1 holds the instances, each slot's chunk corner relative to the scene
/// origin, the type table, the draw uniform and the wind volume. Instance `i` of the draw is in
/// slot `i / capacity` (the draw's first instance is the slot's start).
/// Group 1 of the tuft stage: the instances, the chunk origins, the type table and the draw
/// uniform, read by the vertex entries.
fn data_layout_desc() -> BindGroupLayoutDesc {
    let read = BindingType::STORAGE_READ;
    storage_layout(
        GROUND_COVER_PASS,
        ShaderStages::VERTEX,
        &[read, read, read, BindingType::UniformBuffer],
    )
}

/// Group 2 of the tuft and mesh stages: the wind volume and the interaction field (TERR-10).
pub(crate) fn inputs_layout_desc() -> BindGroupLayoutDesc {
    storage_layout(
        "ground_cover.inputs",
        ShaderStages::VERTEX,
        &[
            BindingType::SampledTexture {
                sample: SampleKind::Float { filterable: false },
                dimension: ViewDimension::D3,
                multisampled: false,
            },
            BindingType::STORAGE_READ,
        ],
    )
}

/// The Foliage-domain stage the feature registers: tufts of [`TUFT_VERTICES`] vertices made in
/// the vertex shader from the scatter's instances, one `draw_indirect` a chunk. A cook that has
/// no device gives it to `PsoCook::add_foliage_stage`, so the ground-cover pipelines are in the
/// payload.
pub fn ground_cover_stage() -> FoliageStage {
    FoliageStage {
        name: GROUND_COVER_STAGE.into(),
        wgsl: STAGE_WGSL.into(),
        vertex_entry: "vs_ground_cover".into(),
        shadow_vertex_entry: Some("vs_ground_cover_shadow".into()),
        layout: data_layout_desc(),
        inputs_layout: inputs_layout_desc(),
        topology: PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
    }
}

/// The tuft stage's WGSL. It follows a Foliage module (which declares `u_view` and
/// `FoliageVarying`). Every uniform and the wind volume's size are read before the first branch
/// or early return: llvmpipe faults on a uniform load in a branch no lane takes (GEOM-27).
pub(crate) const STAGE_WGSL: &str = r#"
struct GcDraw {
    // xyz: the one wind in m/s; w: 1 when the volume is read.
    wind: vec4<f32>,
    // The volume's minimum corner relative to the scene origin.
    wind_min: vec4<f32>,
    // Texels a metre along each axis.
    wind_scale: vec4<f32>,
    // x: distance in metres; y: a slot's capacity, as bits.
    info: vec4<f32>,
    // The main view's eye relative to the scene origin: tufts fade by their distance from it in
    // every view, so shadows fall from the tufts the camera sees.
    eye: vec4<f32>,
    // The interaction field's window (TERR-10): its corner's x and z relative to the scene
    // origin, texels a metre, 1 once the field has a window.
    push: vec4<f32>,
    // x, y: the corner's texel modulo 256, as bits.
    push_wrap: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> gc_instances: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> gc_origins: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read> gc_types: array<vec4<f32>>;
@group(1) @binding(3) var<uniform> u_gc: GcDraw;
@group(2) @binding(0) var gc_wind_tex: texture_3d<f32>;
@group(2) @binding(1) var<storage, read> gc_push: array<u32>;

const GC_TAU: f32 = 6.2831853;
const GC_TYPE_ROWS: u32 = 4u;

// The wind and gust at `x` (relative to the scene origin), as euc_vfx reads the volume. `g` is
// the draw uniform and `size` the volume's texels, both read before any branch.
fn gc_wind(g: GcDraw, size: vec3<u32>, x: vec3<f32>) -> vec4<f32> {
    if (g.wind.w == 0.0) {
        return vec4<f32>(g.wind.xyz, 0.0);
    }
    let top = vec3<f32>(size) - vec3<f32>(1.0);
    let p = clamp((x - g.wind_min.xyz) * g.wind_scale.xyz - vec3<f32>(0.5), vec3<f32>(0.0), top);
    let i0 = vec3<i32>(floor(p));
    let i1 = min(i0 + vec3<i32>(1), vec3<i32>(top));
    let f = p - floor(p);
    let c000 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i0.y, i0.z), 0);
    let c100 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i0.y, i0.z), 0);
    let c010 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i1.y, i0.z), 0);
    let c110 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i1.y, i0.z), 0);
    let c001 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i0.y, i1.z), 0);
    let c101 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i0.y, i1.z), 0);
    let c011 = textureLoad(gc_wind_tex, vec3<i32>(i0.x, i1.y, i1.z), 0);
    let c111 = textureLoad(gc_wind_tex, vec3<i32>(i1.x, i1.y, i1.z), 0);
    let near = mix(mix(c000, c100, f.x), mix(c010, c110, f.x), f.y);
    let far = mix(mix(c001, c101, f.x), mix(c011, c111, f.x), f.y);
    return mix(near, far, f.z);
}

// ground_cover_sway in WGSL.
fn gc_sway(wind: vec3<f32>, gust: f32, stiffness: f32, t: f32, phase: f32) -> vec2<f32> {
    let flat = wind.xz;
    let speed = length(flat);
    if (!(speed > 1e-4) || speed > 1e30) {
        return vec2<f32>(0.0);
    }
    let s = max(stiffness, 0.1);
    let lean = speed / (speed + s);
    let gu = abs(gust);
    let flutter = gu / (gu + s);
    let a = sin(GC_TAU * (0.7 * t + phase));
    let b = sin(GC_TAU * (1.9 * t + 1.7 * phase));
    return flat / speed * (lean * (1.0 + a / 6.0) + flutter * b / 3.0);
}

// The interaction field's bend at `x` (relative to the scene origin): a direction scaled by how
// far over, 1 laid flat; zero outside the window. Read without a branch; `g` is the draw uniform,
// read before any branch.
fn gc_push_at(g: GcDraw, x: vec3<f32>) -> vec2<f32> {
    let rel = (x.xz - g.push.xy) * g.push.z;
    let l = vec2<i32>(floor(rel));
    let inside = g.push.w > 0.0 && l.x >= 0 && l.y >= 0 && l.x < 256 && l.y < 256;
    let lc = vec2<u32>(clamp(l, vec2<i32>(0), vec2<i32>(255)));
    let wrap = bitcast<vec2<u32>>(g.push_wrap.xy);
    let w = gc_push[((lc.y + wrap.y) % 256u) * 256u + (lc.x + wrap.x) % 256u];
    let v = vec2<f32>(f32(bitcast<i32>(w << 16u) >> 16u), f32(bitcast<i32>(w) >> 16u)) / 32767.0;
    return select(vec2<f32>(0.0), v, inside);
}

fn gc_hidden() -> FoliageVarying {
    var out: FoliageVarying;
    out.clip = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = out.clip;
    out.uv = vec2<f32>(0.0);
    out.world = vec3<f32>(0.0);
    out.normal = vec3<f32>(0.0, 1.0, 0.0);
    out.color = vec4<f32>(0.0);
    return out;
}

// One vertex of a tuft: blade `vertex / 15`, triangle `vertex % 15 / 3`. In shadow views a tuft
// past its type's shadow reach is hidden too.
fn gc_vertex(vertex: u32, instance: u32, shadow: bool) -> FoliageVarying {
    // Uniforms and the volume's size first, before any branch (GEOM-27).
    let g = u_gc;
    let view_proj = u_view.view_proj;
    let prev_view_proj = u_view.prev_view_proj;
    let time = u_view.params.z;
    let wind_size = textureDimensions(gc_wind_tex);

    let capacity = max(bitcast<u32>(g.info.y), 1u);
    let slot = instance / capacity;
    let p = gc_instances[instance];
    let kind = p.z & 0xffffu;
    let t0 = gc_types[kind * GC_TYPE_ROWS];
    let t1 = gc_types[kind * GC_TYPE_ROWS + 1u];
    let t2 = gc_types[kind * GC_TYPE_ROWS + 2u];
    let t3 = gc_types[kind * GC_TYPE_ROWS + 3u];
    let corner = gc_origins[slot].xyz;
    let base = vec3<f32>(
        corner.x + f32(p.x & 0xffffu) / 1024.0,
        corner.y + f32(bitcast<i32>(p.y)) / 1024.0,
        corner.z + f32(p.x >> 16u) / 1024.0,
    );
    let distance = length((base - g.eye.xyz).xz);
    let cull = t0.w;
    let threshold = f32(p.w & 0xffffu) / 65536.0;
    if (!(cull > 0.0) || !(distance < cull) || t0.x <= 0.0) {
        return gc_hidden();
    }
    if (shadow && !(distance < t3.x)) {
        return gc_hidden();
    }
    let fade = clamp((distance / cull - 0.6) / 0.4, 0.0, 1.0);
    if (threshold < fade) {
        return gc_hidden();
    }
    let scale = mix(t1.w, t2.w, f32(p.z >> 24u) / 255.0) * (1.0 - 0.5 * fade);
    let height = t0.x * scale;
    let width = t0.y * scale;

    let blade = vertex / 15u;
    let tv = vertex % 15u;
    let tri = tv / 3u;
    let c = tv % 3u;
    var side = 0.0;
    var level = 0u;
    if (tri < 4u) {
        let seg = tri / 2u;
        if (tri % 2u == 0u) {
            // (L_s, R_s, L_s+1)
            side = select(select(-1.0, 1.0, c == 1u), -1.0, c == 2u);
            level = seg + select(0u, 1u, c == 2u);
        } else {
            // (R_s, R_s+1, L_s+1)
            side = select(1.0, -1.0, c == 2u);
            level = seg + select(0u, 1u, c != 0u);
        }
    } else {
        // (L_2, R_2, tip)
        side = select(select(-1.0, 1.0, c == 1u), 0.0, c == 2u);
        level = select(2u, 3u, c == 2u);
    }
    let h = f32(level) / 3.0;
    let yaw = f32((p.z >> 16u) & 255u) / 256.0 * GC_TAU + f32(blade) * GC_TAU / 6.0;
    let across = vec3<f32>(cos(yaw), 0.0, sin(yaw));
    let facing = vec3<f32>(-sin(yaw), 0.0, cos(yaw));
    let spread = f32(blade) * 2.1 + f32((p.w >> 24u) & 255u) / 40.0;
    let root = base + vec3<f32>(cos(spread), 0.0, sin(spread)) * width * 1.5;
    let wind = gc_wind(g, wind_size, base + vec3<f32>(0.0, height * 0.5, 0.0));
    let phase = f32((p.w >> 16u) & 255u) / 256.0;
    // The interaction field lays the tuft over, up to 80 degrees, away from what pushed it, and
    // a pushed tuft sways less (TERR-10).
    let push = gc_push_at(g, base) * t3.y;
    let pushed = min(length(push), 1.0);
    let away = push / max(length(push), 1e-6);
    let lay = pushed * 1.4;
    let sway = gc_sway(wind.xyz, wind.w, t0.z, time, phase) * (1.0 - pushed);
    let bend = sway * h * h * height + away * sin(lay) * h * height;
    let rise = height * h / sqrt(1.0 + dot(sway, sway)) * cos(lay);
    let world = root + across * side * 0.5 * width * (1.0 - h) + vec3<f32>(bend.x, rise, bend.y);

    var out: FoliageVarying;
    out.clip = view_proj * vec4<f32>(world, 1.0);
    out.cur_clip = out.clip;
    out.prev_clip = prev_view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    // Across the blade 0 to 1, and from the tip (0) to the root (1).
    out.uv = vec2<f32>(0.5 + 0.5 * side, 1.0 - h);
    out.normal = normalize(mix(facing, vec3<f32>(0.0, 1.0, 0.0), 0.6));
    let tint = 0.85 + 0.3 * f32((p.w >> 8u) & 255u) / 255.0;
    out.color = vec4<f32>(mix(t1.xyz, t2.xyz, h) * tint, 1.0);
    return out;
}

@vertex
fn vs_ground_cover(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FoliageVarying {
    return gc_vertex(vertex, instance, false);
}

@vertex
fn vs_ground_cover_shadow(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> FoliageVarying {
    return gc_vertex(vertex, instance, true);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(euc_math::DVec3::new(x, 0.0, z))
    }

    #[test]
    fn sway_leans_downwind_more_in_stronger_wind_and_less_when_stiff() {
        assert_eq!(
            ground_cover_sway(Vec3::ZERO, 3.0, 6.0, 1.0, 0.2),
            Vec2::ZERO
        );
        assert_eq!(
            ground_cover_sway(Vec3::new(f32::NAN, 0.0, 0.0), 0.0, 6.0, 1.0, 0.2),
            Vec2::ZERO
        );
        // Steady wind, no gust, at a time the breathing is zero: exactly the lean.
        let s = ground_cover_sway(Vec3::new(6.0, 4.0, 0.0), 0.0, 6.0, 0.0, 0.0);
        assert!((s - Vec2::new(0.5, 0.0)).length() < 1e-6, "{s:?}");
        let mut last = 0.0;
        for speed in [1.0, 3.0, 6.0, 12.0, 40.0] {
            let s = ground_cover_sway(Vec3::new(0.0, 0.0, -speed), 0.0, 6.0, 0.0, 0.0);
            assert!(s.x.abs() < 1e-6 && s.y < -last, "{speed}: {s:?}");
            last = -s.y;
            assert!(last < 1.0);
            let stiff = ground_cover_sway(Vec3::new(0.0, 0.0, -speed), 0.0, 20.0, 0.0, 0.0);
            assert!(-stiff.y < last);
        }
        // Over time it breathes about the lean, and a gust widens the swing.
        let swing = |gust: f32| {
            (0..200)
                .map(|k| ground_cover_sway(Vec3::X * 6.0, gust, 6.0, k as f32 * 0.037, 0.3).x)
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let (calm, gusty) = (swing(0.0), swing(8.0));
        assert!(calm.0 > 0.0 && calm.1 < 0.6);
        assert!(gusty.1 - gusty.0 > calm.1 - calm.0 + 0.2);
    }

    #[test]
    fn tufts_fade_out_between_sixty_and_one_hundred_percent_of_the_cull_distance() {
        assert_eq!(ground_cover_fade(10.0, 80.0, 0.0), Some(1.0));
        assert_eq!(ground_cover_fade(48.0, 80.0, 0.0), Some(1.0));
        assert_eq!(ground_cover_fade(80.0, 80.0, 1.0), None);
        assert_eq!(ground_cover_fade(10.0, 0.0, 1.0), None);
        // Half way into the fade: half the tufts (by threshold) remain, at three quarters size.
        assert_eq!(ground_cover_fade(64.0, 80.0, 0.49), None);
        assert_eq!(ground_cover_fade(64.0, 80.0, 0.51), Some(0.75));
        let kept = (0..1000)
            .filter(|k| ground_cover_fade(72.0, 80.0, *k as f32 / 1000.0).is_some())
            .count();
        assert!((240..=260).contains(&kept), "{kept}");
    }

    #[test]
    fn the_ring_is_nearest_first_and_kept_with_hysteresis() {
        let g = grid();
        let r = ring(&g, at(10.0, 10.0), 96.0);
        // The chunk under the eye first, then by distance.
        assert_eq!(r[0].0, GroundCoverChunk::containing(at(10.0, 10.0), &g));
        assert_eq!(r[0].1, 0.0);
        assert!(r.windows(2).all(|w| w[0].1 <= w[1].1));
        assert!(r
            .iter()
            .all(|(c, d)| *d <= 96.0 && chunk_distance(*c, &g, 10.0, 10.0) == *d));
        assert!(r.len() <= slots_for(96.0, GROUND_COVER_CHUNK_M) as usize);
        // Every chunk within the radius is there.
        let n = ring(&g, at(10.0, 10.0), 500.0)
            .iter()
            .filter(|(_, d)| *d <= 96.0)
            .count();
        assert_eq!(n, r.len());

        let rules = GroundCoverRules::new(1, &[], &[]).unwrap();
        let f = GroundCoverFeature::with_runtime(None, g, rules, Vec::new()).unwrap();
        assert_eq!(f.keep_radius(), 80.0 + RING_MARGIN_M + RING_KEEP_M);
        // A grid whose leaf is not whole chunks is refused.
        let odd = GridDesc::new(96.0, 3, 4, 64.0).unwrap();
        let rules = GroundCoverRules::new(1, &[], &[]).unwrap();
        assert!(GroundCoverFeature::with_runtime(None, odd, rules, Vec::new()).is_err());
    }

    #[test]
    fn competitive_modes_clamp_the_distance_and_the_density() {
        let rules = GroundCoverRules::new(1, &[], &[]).unwrap();
        let mut f = GroundCoverFeature::with_runtime(
            None,
            GridDesc::new(128.0, 3, 4, 64.0).unwrap(),
            rules,
            Vec::new(),
        )
        .unwrap();
        assert!(f.settings().contains(&COMPETITIVE));
        assert!(f.apply_setting(GROUND_COVER_DISTANCE, &SettingValue::Int(40)));
        assert!(f.apply_setting(GROUND_COVER_DENSITY, &SettingValue::Float(0.25)));
        assert_eq!((f.distance_m(), f.density_scale()), (40.0, 0.25));
        // On: at least 80 m and the full density, whatever the two settings say.
        assert!(f.apply_setting(COMPETITIVE, &SettingValue::Bool(true)));
        assert!(f.competitive());
        assert_eq!((f.distance_m(), f.density_scale()), (80.0, 1.0));
        assert!(f.apply_setting(GROUND_COVER_DENSITY, &SettingValue::Float(0.0)));
        assert!(f.apply_setting(GROUND_COVER_DISTANCE, &SettingValue::Int(20)));
        assert_eq!((f.distance_m(), f.density_scale()), (80.0, 1.0));
        // Further than the clamp, and a denser scale, are a machine's own business only off.
        assert!(f.apply_setting(GROUND_COVER_DISTANCE, &SettingValue::Int(120)));
        assert!(f.apply_setting(GROUND_COVER_DENSITY, &SettingValue::Float(2.0)));
        assert_eq!((f.distance_m(), f.density_scale()), (120.0, 1.0));
        // Off again: what was asked.
        assert!(f.apply_setting(COMPETITIVE, &SettingValue::Bool(false)));
        assert_eq!((f.distance_m(), f.density_scale()), (120.0, 2.0));
        assert!(!f.apply_setting(COMPETITIVE, &SettingValue::Float(1.0)));
        assert!(!f.apply_setting("foliage.other", &SettingValue::Float(1.0)));
    }

    #[test]
    fn the_shader_meets_the_layout_it_is_given() {
        let s = scatter_wgsl();
        assert!(s.contains(&format!(
            "const TILE_WORDS: u32 = {}u;",
            GroundCoverTile::WORDS
        )));
        assert!(s.contains("fn cs_scatter("));
        assert!(s.contains(&format!(
            "const SPLINES_AT: u32 = {}u;",
            GroundCoverTile::SPLINES_AT
        )));
        // No float type in the scatter: every decision is in integers.
        assert!(!s.contains("f32"), "the scatter must not use floats");
        assert!(
            STAGE_WGSL.contains("fn vs_ground_cover(")
                && STAGE_WGSL.contains("fn vs_ground_cover_shadow(")
        );
    }

    #[test]
    fn the_shadow_reach_follows_the_mode_the_cull_and_the_setting() {
        let mut ty = FoliageType::new(0, "grass", euc_terrain::FoliageTier::GroundCover, 0.25);
        ty.shadows = ShadowMode::Near;
        let mut d = GroundCoverTypeDraw::new(&ty);
        assert_eq!(d.shadows, ShadowMode::Near);
        // Near: the setting, within what is drawn.
        assert_eq!(ground_cover_shadow_reach(&d, 80.0, 30.0), 30.0);
        assert_eq!(ground_cover_shadow_reach(&d, 20.0, 30.0), 20.0);
        assert_eq!(ground_cover_shadow_reach(&d, 80.0, 0.0), 0.0);
        d.cull_distance_m = 12.0;
        assert_eq!(ground_cover_shadow_reach(&d, 80.0, 30.0), 12.0);
        // All: as far as the type is drawn.
        d.shadows = ShadowMode::All;
        assert_eq!(ground_cover_shadow_reach(&d, 80.0, 0.0), 12.0);
        d.cull_distance_m = 0.0;
        assert_eq!(ground_cover_shadow_reach(&d, 80.0, 5.0), 80.0);
        // None: never.
        d.shadows = ShadowMode::None;
        assert_eq!(ground_cover_shadow_reach(&d, 80.0, 30.0), 0.0);
    }

    #[test]
    fn the_shadow_distance_is_a_setting_that_does_not_scatter_again() {
        let ty = FoliageType::new(0, "grass", euc_terrain::FoliageTier::GroundCover, 0.25);
        let rules = GroundCoverRules::new(1, std::slice::from_ref(&ty), &[]).unwrap();
        let mut f = GroundCoverFeature::with_runtime(
            None,
            grid(),
            rules,
            vec![Some(GroundCoverTypeDraw::new(&ty))],
        )
        .unwrap();
        assert!(RenderFeature::settings(&f).contains(&GROUND_COVER_SHADOW_DISTANCE));
        assert_eq!(
            f.shadow_distance_m(),
            DEFAULT_GROUND_COVER_SHADOW_DISTANCE_M
        );
        f.rules_dirty = false;
        f.types_dirty = false;
        assert!(f.apply_setting(GROUND_COVER_SHADOW_DISTANCE, &SettingValue::Float(400.0)));
        assert_eq!(f.shadow_distance_m(), 250.0);
        assert!(f.types_dirty && !f.rules_dirty);
        assert!(f.apply_setting(GROUND_COVER_SHADOW_DISTANCE, &SettingValue::Int(-3)));
        assert_eq!(f.shadow_distance_m(), 0.0);
        // `All` by default: the type casts to the distance whatever the setting.
        assert_eq!(f.shadow_reach_m(), DEFAULT_GROUND_COVER_DISTANCE_M);
    }

    #[test]
    fn the_stage_reads_its_uniforms_before_branching() {
        // GEOM-27: llvmpipe faults on a uniform load in a branch no lane of a group takes, so
        // the tuft vertex reads `u_gc`, `u_view` and the volume's size before any branch.
        let body = &STAGE_WGSL[STAGE_WGSL.find("fn gc_vertex(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let first_branch = ["if (", "return ", "select("]
            .iter()
            .filter_map(|k| body.find(k))
            .min()
            .unwrap();
        for read in ["u_gc", "u_view", "textureDimensions("] {
            let last = body.rfind(read).expect(read);
            assert!(last < first_branch, "{read} is read after a branch");
        }
        // gc_wind takes the uniform as a value, never reading it itself.
        let wind = &STAGE_WGSL[STAGE_WGSL.find("fn gc_wind(").unwrap()..];
        let wind = &wind[..wind.find("\n}\n").unwrap()];
        assert!(!wind.contains("u_gc") && !wind.contains("u_view"));
        // The stage passes the material runtime's checks.
        let stage = ground_cover_stage();
        assert_eq!(stage.name, GROUND_COVER_STAGE);
        let mut cook = euc_materials::PsoCook::new(euc_materials::MaterialSettings::default());
        cook.add_foliage_stage(stage).unwrap();
        let labels: Vec<String> = cook
            .manifest()
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.label)
            .collect();
        assert_eq!(
            labels,
            [
                "materials.fallback.foliage.ground_cover",
                "materials.fallback.foliage_shadow.ground_cover"
            ]
        );
    }
}
