//! The GPU scene: persistent per-instance data in structure-of-arrays storage buffers, updated
//! incrementally. Only instances that changed since the last upload are written, coalesced into
//! contiguous ranges.
//!
//! Per instance slot (group 1 of every scene pass, see [`crate::shaders::SCENE_WGSL`]):
//!
//! | Binding | Content | Bytes |
//! |---|---|---|
//! | 0 | transform, 3 affine rows relative to the scene origin | 48 |
//! | 1 | previous frame's transform | 48 |
//! | 2 | world bounding sphere `[x, y, z, radius]` | 16 |
//! | 3 | `[geometry, material, flags, joint palette offset or !0]` | 16 |
//! | 4 | materials ([`MaterialParams`]) | 48 each |
//! | 5 | geometry table ([`crate::mesh::GEOMETRY_STRIDE`]) | 112 each |
//! | 6, 7 | joint palette and last frame's palette, 3 affine rows per joint | 48 each |
//! | 8 | per-instance overrides ([`InstanceOverrides`]): tint, then added emission | 32 |
//!
//! A removed material's entry goes back to the default parameters and is reused by the next
//! [`GpuScene::add_material`].
//!
//! Slots stay dense: removing an instance moves the last one into its slot. The previous
//! transform is the transform at the end of the previous frame, so motion vectors are right for
//! anything moved once or many times per frame.
//!
//! # Static instances (REND-10)
//!
//! An instance spawned with [`GpuScene::spawn_static`] belongs to a static cell
//! ([`GpuScene::add_static_cell`]) and, when it fits, is kept as a 32-byte
//! [`StaticInstance`]: its position in step numbers of the cell's frame, not in world
//! coordinates. The CPU keeps that record in place of a full instance, the upload sends
//! those 32 bytes in place of 160, and a compute pass expands them into the columns above
//! (on a device without compute the CPU expands them). The scene keeps where each cell is
//! from the origin in a small table, so [`GpuScene::rebase`] rewrites one entry per cell and
//! runs the expansion once: static instances cost nothing per instance on the CPU when the
//! origin moves. Anything a record cannot hold (a move, a skin, overrides, a non-uniform
//! scale) puts the instance in the full layout, where it behaves as any other.

use euc_math::{CellFrame, Quat, Vec3, WorldPos};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, PipelineDesc, PipelineHandle, ShaderLibrary, ShaderStages,
};

use crate::deferred::BinPipelines;
use crate::forward_light::{ForwardBindings, ForwardLight};
use crate::math::{Mat4, Mat4Ext};
use crate::mesh::{GeometryId, MeshPool, RangeAllocator};
use crate::shading_model::{ShadingModelDesc, ShadingModelTable};
use crate::static_instance::{
    cell_entry, StaticInstance, MAX_STATIC_CELLS, NO_CELL, STATIC_CELL_STRIDE, STATIC_EXPAND_WGSL,
    STATIC_INSTANCE_BYTES,
};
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
/// Material flag: the material's surfaces are translucent (REND-07). The renderer's G-buffer,
/// depth-only and shadow pipelines skip its instances, so they never write the G-buffer or depth
/// and cast no shadows; visibility-buffer id rasters (REND-06) must skip them too. The
/// translucency feature draws them with the material's [`TranslucentDraw`], or with the default
/// translucent pipeline from this entry's parameters (base colour alpha is the opacity).
pub const MATERIAL_FLAG_TRANSLUCENT: u32 = 32;
/// An alpha-tested shadow caster pipeline a render feature registers for one material, so
/// shadow maps cut its surfaces out instead of drawing them solid (MAT-01). The pipelines take
/// the renderer's groups 0 to 2 (view, scene, visible list) and `bind_group` at group 3, and draw
/// only instances of `material`. Index 0 is static meshes, 1 skinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaskedShadowDraw {
    pub material: MaterialId,
    pub bind_group: BindGroup,
    pub pipelines: [PipelineHandle; 2],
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

impl InstanceOverrides {
    fn to_bytes(self) -> [u8; 32] {
        let values = [
            self.tint[0],
            self.tint[1],
            self.tint[2],
            self.tint[3],
            self.emissive[0],
            self.emissive[1],
            self.emissive[2],
            0.0,
        ];
        let mut out = [0u8; 32];
        for (chunk, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            chunk.copy_from_slice(&v.to_le_bytes());
        }
        out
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

/// What a slot holds: a compact static instance, or the index of a full one in `full`.
#[derive(Clone, Copy, Debug)]
enum SlotKind {
    Full(u32),
    Compact(StaticInstance),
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
    previous: Pose,
    geometry: GeometryId,
    material: MaterialId,
    flags: u32,
    skin: Option<(u32, u32)>,
    overrides: InstanceOverrides,
}

/// The buffers and pipeline of the GPU expansion of compact instances.
struct StaticGpu {
    records: Buffer,
    cell_table: Buffer,
    cell_capacity: u32,
    list: Buffer,
    list_capacity: u32,
    params: Buffer,
    layout: BindGroupLayout,
    pipeline: PipelineHandle,
    bind_group: Option<BindGroup>,
    /// `(scene epoch, mesh epoch)` the bind group was made for.
    bound: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
struct Instance {
    /// The slot this instance is in.
    slot: u32,
    /// Index of the static cell it was spawned into, or `NO_CELL`.
    cell: u32,
    current: Pose,
    previous: Pose,
    geometry: GeometryId,
    material: MaterialId,
    flags: u32,
    /// `(palette offset, joints)`.
    skin: Option<(u32, u32)>,
    overrides: InstanceOverrides,
}

/// Upload counters, for tests and the stats overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneStats {
    pub instances: u32,
    pub capacity: u32,
    /// Instance slots written by the last upload.
    pub uploaded_slots: u32,
    /// Separate ranges the last upload wrote.
    pub upload_ranges: u32,
    pub uploaded_bytes: u64,
    /// Instances kept in the compact static layout.
    pub compact_instances: u32,
    pub static_cells: u32,
    /// Compact instances the last upload expanded into the columns, on the GPU or the CPU.
    pub expanded_slots: u32,
}

/// Persistent instance, material, geometry and skinning data on the GPU.
pub struct GpuScene {
    meshes: MeshPool,
    materials: Vec<MaterialParams>,
    /// `MATERIAL_FLAG_*` bits per material.
    material_flags: Vec<u32>,
    /// `material_flags` as of the last upload: what this frame's shaders see.
    uploaded_flags: Vec<u32>,
    material_capacity: u32,
    materials_dirty: bool,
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
    compact_count: u32,
    /// `r.scene.compact_static`: off stores every static instance in the full layout.
    compact_static: bool,
    /// The device has what the GPU expansion needs; without it the CPU expands.
    expand_on_gpu: bool,
    static_gpu: Option<StaticGpu>,
    /// Per slot: the GPU's record there is a compact instance, so a full instance taking the
    /// slot must clear it.
    record_live: Vec<bool>,
    /// Every compact instance needs expanding at the next upload (the origin moved or the
    /// buffers were replaced).
    expand_all: bool,
    static_shaders: ShaderLibrary,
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
    transforms: Buffer,
    previous: Buffer,
    bounds: Buffer,
    info: Buffer,
    overrides: Buffer,
    material_buffer: Buffer,
    /// Counts spawns, despawns and geometry changes ([`Self::draw_revision`]).
    draw_revision: u64,
    palette: Vec<[f32; 12]>,
    prev_palette: Vec<[f32; 12]>,
    palette_alloc: RangeAllocator,
    palette_buffer: Buffer,
    prev_palette_buffer: Buffer,
    palette_dirty: bool,
    layout: BindGroupLayout,
    bind_group: Option<BindGroup>,
    bound: Option<(u64, u64)>,
    masked_shadow: Vec<MaskedShadowDraw>,
    /// Sorted by material.
    translucent: Vec<TranslucentDraw>,
    forward_light: ForwardLight,
    forward_light_buffer: Buffer,
    forward_fallbacks: ForwardBindings,
    shading_models: ShadingModelTable,
    epoch: u64,
    stats: SceneStats,
}

const NO_SLOT: u32 = u32::MAX;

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
        // A device with too few storage buffers in a stage for the scene's nine (WebGL2 has
        // none) gets an empty layout, so a 2D renderer still opens on it: 2D pipelines never
        // bind the scene.
        let entries = if Self::bindable(device) {
            (0..9)
                .map(|binding| {
                    BindGroupLayoutEntry::new(binding, ShaderStages::ALL, BindingType::STORAGE_READ)
                })
                .collect()
        } else {
            Vec::new()
        };
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("renderer.scene", entries))?;
        let mut scene = Self {
            meshes: MeshPool::new(device)?,
            materials: vec![MaterialParams::default()],
            material_flags: vec![0],
            uploaded_flags: Vec::new(),
            material_capacity: INITIAL_MATERIALS,
            materials_dirty: true,
            free_materials: Vec::new(),
            slots: Vec::new(),
            full: Vec::new(),
            cells: Vec::new(),
            free_cells: Vec::new(),
            live_cells: 0,
            cells_dirty: false,
            compact_count: 0,
            compact_static: true,
            expand_on_gpu: device.caps().compute
                && device.caps().max_storage_buffers_per_stage >= 9,
            static_gpu: None,
            record_live: Vec::new(),
            expand_all: false,
            static_shaders: ShaderLibrary::new(),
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
            transforms: storage(device, "renderer.scene.transforms", capacity as u64 * 48)?,
            previous: storage(device, "renderer.scene.previous", capacity as u64 * 48)?,
            bounds: storage(device, "renderer.scene.bounds", capacity as u64 * 16)?,
            info: storage(device, "renderer.scene.info", capacity as u64 * 16)?,
            overrides: storage(device, "renderer.scene.overrides", capacity as u64 * 32)?,
            material_buffer: storage(
                device,
                "renderer.scene.materials",
                INITIAL_MATERIALS as u64 * MATERIAL_STRIDE,
            )?,
            draw_revision: 0,
            palette: Vec::new(),
            prev_palette: Vec::new(),
            palette_alloc: RangeAllocator::new(INITIAL_JOINTS),
            palette_buffer: storage(device, "renderer.scene.palette", INITIAL_JOINTS as u64 * 48)?,
            prev_palette_buffer: storage(
                device,
                "renderer.scene.prev_palette",
                INITIAL_JOINTS as u64 * 48,
            )?,
            palette_dirty: false,
            layout,
            bind_group: None,
            bound: None,
            masked_shadow: Vec::new(),
            translucent: Vec::new(),
            forward_light: ForwardLight::default(),
            forward_light_buffer,
            forward_fallbacks: ForwardBindings::new(device, forward_light_buffer)?,
            shading_models: ShadingModelTable::default(),
            epoch: 0,
            stats: SceneStats::default(),
        };
        scene.palette.resize(INITIAL_JOINTS as usize, IDENTITY_ROWS);
        scene
            .prev_palette
            .resize(INITIAL_JOINTS as usize, IDENTITY_ROWS);
        Ok(scene)
    }

    /// Whether `device` can bind the scene: nine storage buffers in every stage.
    pub fn bindable(device: &Device) -> bool {
        device.caps().max_storage_buffers_per_stage >= 9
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
            return MaterialId(index);
        }
        self.materials.push(params);
        self.material_flags.push(0);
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
        }
        Ok(())
    }

    /// A material's `MATERIAL_FLAG_*` bits, or 0 for an unknown material.
    pub fn material_flags(&self, id: MaterialId) -> u32 {
        self.material_flags.get(id.0 as usize).copied().unwrap_or(0)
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

    /// Expands compact instances on the CPU from now on, as a device without compute does.
    /// For tests of that path on a device that has compute; call it before the first upload
    /// of a static instance.
    #[doc(hidden)]
    pub fn expand_static_on_cpu(&mut self) {
        if self.static_gpu.is_none() {
            self.expand_on_gpu = false;
        }
    }

    fn static_cell(&self, cell: StaticCellId) -> Option<&StaticCell> {
        self.cells
            .get(cell.index as usize)
            .filter(|c| c.generation == cell.generation)?
            .cell
            .as_ref()
    }

    fn spawn_in(
        &mut self,
        desc: InstanceDesc,
        cell: Option<u32>,
    ) -> Result<InstanceId, RenderError> {
        if self.meshes.geometry(desc.geometry).is_none() {
            return Err(RenderError::UnknownHandle(format!(
                "geometry {}",
                desc.geometry.0
            )));
        }
        if self.materials.get(desc.material.0 as usize).is_none() {
            return Err(RenderError::UnknownHandle(format!(
                "material {}",
                desc.material.0
            )));
        }
        if self.slots.len() as u32 >= self.max_instances {
            return Err(RenderError::SceneFull {
                capacity: self.max_instances,
            });
        }
        let index = match self.free_ids.pop() {
            Some(index) => index,
            None => {
                self.ids.push((NO_SLOT, 0));
                self.ids.len() as u32 - 1
            }
        };
        let slot = self.slots.len() as u32;
        self.ids[index as usize].0 = slot;
        let flags = desc.flags & !FLAG_MIRRORED;
        let record = cell.filter(|_| self.compact_static).and_then(|cell| {
            let frame = self.cells[cell as usize].cell.as_ref()?.frame;
            let skinned = self.meshes.geometry(desc.geometry)?.skinned;
            let desc = InstanceDesc { flags, ..desc };
            (!skinned)
                .then(|| StaticInstance::encode(&desc, &frame, cell).ok())
                .flatten()
        });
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
                self.full.push(Instance {
                    slot,
                    cell: cell.unwrap_or(NO_CELL),
                    current: pose,
                    previous: pose,
                    geometry: desc.geometry,
                    material: desc.material,
                    flags,
                    skin: None,
                    overrides: InstanceOverrides::default(),
                });
                SlotKind::Full(self.full.len() as u32 - 1)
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
            SlotKind::Full(index) => {
                let instance = self.full.swap_remove(index as usize);
                if let Some((offset, joints)) = instance.skin {
                    self.palette_alloc.free(offset, joints);
                }
                if let Some(moved) = self.full.get(index as usize) {
                    self.slots[moved.slot as usize].kind = SlotKind::Full(index);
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
            if let SlotKind::Full(index) = moved.kind {
                self.full[index as usize].slot = slot;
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

    /// Moves an instance. Its previous transform stays at last frame's end.
    pub fn set_transform(
        &mut self,
        id: InstanceId,
        position: WorldPos,
        rotation: Quat,
        scale: Vec3,
    ) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        self.full_mut(slot).current = Pose {
            position,
            rotation,
            scale,
        };
        self.moved_now.push(id.index);
        self.mark(slot);
        Ok(())
    }

    /// Moves an instance with no motion: previous and current transforms both change.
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
            SlotKind::Full(index) => self.full[*index as usize].material = material,
        }
        self.mark(slot);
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
        match &mut self.slots[slot as usize].kind {
            SlotKind::Compact(record) if !skinned => record.set_geometry(geometry),
            _ => self.full_mut(slot).geometry = geometry,
        }
        self.mark(slot);
        self.draw_revision += 1;
        Ok(())
    }

    /// The `FLAG_*` bits of an instance.
    pub fn flags(&self, id: InstanceId) -> Option<u32> {
        Some(match self.slots[self.slot(id)? as usize].kind {
            SlotKind::Compact(record) => record.flags(),
            SlotKind::Full(index) => self.full[index as usize].flags,
        })
    }

    pub fn set_flags(&mut self, id: InstanceId, flags: u32) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        let flags = flags & !FLAG_MIRRORED;
        match &mut self.slots[slot as usize].kind {
            SlotKind::Compact(record) if flags & !crate::static_instance::STATIC_FLAG_MASK == 0 => {
                record.set_flags(flags)
            }
            _ => self.full_mut(slot).flags = flags,
        }
        self.mark(slot);
        Ok(())
    }

    /// Sets a skinned instance's joint matrices (model space, already multiplied by the inverse
    /// bind matrices). The first call allocates its palette range.
    pub fn set_skin(&mut self, id: InstanceId, joints: &[Mat4]) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        let at = self.full_index(slot);
        let count = joints.len() as u32;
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
                    let grown = (self.palette_alloc.capacity() + count).next_power_of_two();
                    self.palette_alloc.grow(grown);
                    self.palette.resize(grown as usize, IDENTITY_ROWS);
                    self.prev_palette.resize(grown as usize, IDENTITY_ROWS);
                };
                self.full[at].skin = Some((offset, count));
                for (i, m) in joints.iter().enumerate() {
                    self.prev_palette[offset as usize + i] = m.to_affine_rows();
                }
                self.mark(slot);
                offset
            }
        };
        for (i, m) in joints.iter().enumerate() {
            self.palette[offset as usize + i] = m.to_affine_rows();
        }
        self.skinned_now.push(id.index);
        self.palette_dirty = true;
        Ok(())
    }

    /// Ends a frame: what moved this frame gets its previous transform caught up, so the next frame sees no motion unless it moves again.
    pub fn end_frame(&mut self) {
        let moved = std::mem::take(&mut self.moved_now);
        for index in moved {
            let slot = self.ids[index as usize].0;
            if slot == NO_SLOT {
                continue;
            }
            // Only a full instance moves: `set_transform` leaves none compact.
            let SlotKind::Full(at) = self.slots[slot as usize].kind else {
                continue;
            };
            let instance = &mut self.full[at as usize];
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
    /// positions at the next upload, and compact static instances are expanded again from
    /// their cells' new offsets, with no work per instance on the CPU. Previous transforms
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
        if self.expand_on_gpu {
            self.expand_all = true;
            for at in 0..self.full.len() {
                self.mark(self.full[at].slot);
            }
        } else {
            for slot in 0..self.slots.len() as u32 {
                self.mark(slot);
            }
        }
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

    /// `(slot, geometry, flags)` for every instance, with [`FLAG_MIRRORED`] as uploaded.
    pub fn draw_items(&self) -> impl Iterator<Item = (u32, GeometryId, u32)> + '_ {
        self.slots.iter().enumerate().map(|(slot, s)| {
            let (geometry, flags) = match s.kind {
                // A compact instance has one positive scale: never mirrored.
                SlotKind::Compact(record) => (record.geometry(), record.flags()),
                SlotKind::Full(at) => {
                    let i = &self.full[at as usize];
                    (i.geometry, i.flags | mirrored_flag(&i.current))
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

    /// World bounding sphere of the instance in `slot` (as [`Self::draw_items`] numbers them),
    /// relative to the origin. Lighting culls shadow casters per shadow map with it.
    pub fn slot_bounds(&self, slot: u32) -> Option<(Vec3, f32)> {
        self.unpacked(slot).map(|i| self.sphere(&i))
    }

    /// World-from-model matrix of an instance this frame, relative to the origin.
    pub fn transform(&self, id: InstanceId) -> Option<Mat4> {
        let slot = self.slot(id)?;
        Some(self.matrix(&self.unpacked(slot)?.current))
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
        let needed = self.len().max(1);
        if needed > self.capacity {
            let capacity = needed
                .next_power_of_two()
                .min(self.max_instances.next_power_of_two());
            for (buffer, label, stride) in [
                (&mut self.transforms, "renderer.scene.transforms", 48),
                (&mut self.previous, "renderer.scene.previous", 48),
                (&mut self.bounds, "renderer.scene.bounds", 16),
                (&mut self.info, "renderer.scene.info", 16),
                (&mut self.overrides, "renderer.scene.overrides", 32),
            ] {
                device.destroy_buffer(*buffer);
                *buffer = storage(device, label, capacity as u64 * stride)?;
            }
            self.capacity = capacity;
            self.epoch += 1;
            if let Some(gpu) = self.static_gpu.as_mut() {
                device.destroy_buffer(gpu.records);
                gpu.records = empty_records(device, capacity)?;
                stats.uploaded_bytes += capacity as u64 * STATIC_INSTANCE_BYTES;
                self.record_live.fill(false);
            }
            for slot in 0..self.slots.len() as u32 {
                self.mark(slot);
            }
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
                .flat_map(|(m, flags)| {
                    let mut entry = m.to_bytes();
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
            let joints = self.palette_alloc.capacity() as u64;
            if device
                .buffer_desc(self.palette_buffer)
                .is_none_or(|d| d.size < joints * 48)
            {
                device.destroy_buffer(self.palette_buffer);
                device.destroy_buffer(self.prev_palette_buffer);
                self.palette_buffer = storage(device, "renderer.scene.palette", joints * 48)?;
                self.prev_palette_buffer =
                    storage(device, "renderer.scene.prev_palette", joints * 48)?;
                self.epoch += 1;
            }
            let rows = |p: &[[f32; 12]]| -> Vec<u8> {
                p.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
            };
            device.write_buffer(self.palette_buffer, 0, &rows(&self.palette))?;
            device.write_buffer(self.prev_palette_buffer, 0, &rows(&self.prev_palette))?;
            stats.uploaded_bytes += self.palette.len() as u64 * 96;
            self.palette_dirty = false;
        }
        let on_gpu = self.expand_on_gpu && (self.compact_count > 0 || self.static_gpu.is_some());
        if on_gpu {
            self.prepare_static_gpu(device, &mut stats)?;
        }
        let mut slots = std::mem::take(&mut self.dirty_slots);
        slots.sort_unstable();
        slots.dedup();
        // Sort the changed slots by where their data goes: the columns (written from the CPU),
        // the compact records, and the list of records to expand.
        let mut columns = Vec::new();
        let mut records = Vec::new();
        let mut expand = Vec::new();
        for &slot in &slots {
            let compact = matches!(self.slots[slot as usize].kind, SlotKind::Compact(_));
            if !on_gpu {
                columns.push(slot);
                stats.expanded_slots += compact as u32;
            } else if compact {
                records.push(slot);
                expand.push(slot);
            } else {
                columns.push(slot);
                if self
                    .record_live
                    .get(slot as usize)
                    .copied()
                    .unwrap_or(false)
                {
                    records.push(slot);
                }
            }
        }
        let mut i = 0;
        while i < columns.len() {
            let start = columns[i];
            let mut end = start;
            // On the GPU path a range never crosses a compact slot: the expansion owns its
            // columns.
            while i + 1 < columns.len()
                && columns[i + 1] <= end + COALESCE_GAP
                && (!on_gpu
                    || (end + 1..columns[i + 1])
                        .all(|s| matches!(self.slots[s as usize].kind, SlotKind::Full(_))))
            {
                i += 1;
                end = columns[i];
            }
            i += 1;
            self.write_range(device, start, end + 1, &mut stats)?;
        }
        if on_gpu {
            let mut i = 0;
            while i < records.len() {
                let start = records[i];
                let mut end = start;
                while i + 1 < records.len() && records[i + 1] <= end + COALESCE_GAP {
                    i += 1;
                    end = records[i];
                }
                i += 1;
                self.write_records(device, start, end + 1, &mut stats)?;
            }
            self.expand(device, &expand, &mut stats)?;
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

    /// Creates the expansion's buffers and pipeline on first use, and writes the cell table
    /// when a cell or the origin changed.
    fn prepare_static_gpu(
        &mut self,
        device: &Device,
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        if self.static_gpu.is_none() {
            let compute = ShaderStages::COMPUTE;
            let mut entries = vec![BindGroupLayoutEntry::new(
                0,
                compute,
                BindingType::UniformBuffer,
            )];
            entries.extend(
                (1..5).map(|b| BindGroupLayoutEntry::new(b, compute, BindingType::STORAGE_READ)),
            );
            entries.extend(
                (5..10).map(|b| BindGroupLayoutEntry::new(b, compute, BindingType::STORAGE_RW)),
            );
            let layout = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
                "renderer.scene.expand",
                entries,
            ))?;
            let pipeline = crate::deferred::ready_pipeline(
                device,
                &self.static_shaders,
                PipelineDesc::Compute(ComputePipelineDesc {
                    label: "renderer.scene.expand".into(),
                    shader: self.static_shaders.stage(STATIC_EXPAND_WGSL, "cs_expand"),
                    layouts: vec![layout],
                    push_constant_bytes: 0,
                }),
            )?;
            let cell_capacity = (self.cells.len() as u32).next_power_of_two().max(16);
            self.static_gpu = Some(StaticGpu {
                records: empty_records(device, self.capacity)?,
                cell_table: storage(
                    device,
                    "renderer.scene.cells",
                    cell_capacity as u64 * STATIC_CELL_STRIDE,
                )?,
                cell_capacity,
                list: storage(device, "renderer.scene.expand_list", 1024 * 4)?,
                list_capacity: 1024,
                params: device.create_buffer(&BufferDesc::new(
                    "renderer.scene.expand_params",
                    16,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                ))?,
                layout,
                pipeline,
                bind_group: None,
                bound: None,
            });
            stats.uploaded_bytes += self.capacity as u64 * STATIC_INSTANCE_BYTES;
            self.record_live.clear();
            self.cells_dirty = true;
        }
        if self.record_live.len() < self.capacity as usize {
            self.record_live.resize(self.capacity as usize, false);
        }
        let Some(gpu) = self.static_gpu.as_mut() else {
            return Ok(());
        };
        if self.cells_dirty {
            if self.cells.len() as u32 > gpu.cell_capacity {
                gpu.cell_capacity = (self.cells.len() as u32).next_power_of_two();
                device.destroy_buffer(gpu.cell_table);
                gpu.cell_table = storage(
                    device,
                    "renderer.scene.cells",
                    gpu.cell_capacity as u64 * STATIC_CELL_STRIDE,
                )?;
                gpu.bound = None;
            }
            let origin = self.origin;
            let cells = &self.cells;
            let bytes = cells.len() as u64 * STATIC_CELL_STRIDE;
            if bytes > 0 {
                device.write_buffer_with(gpu.cell_table, 0, bytes, |out| {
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
        }
        Ok(())
    }

    /// Writes the compact records of slots `start..end`: an instance's record, or the empty
    /// record where a full instance is.
    fn write_records(
        &mut self,
        device: &Device,
        start: u32,
        end: u32,
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        let Some(gpu) = self.static_gpu.as_ref() else {
            return Ok(());
        };
        let slots = &self.slots[start as usize..end as usize];
        let stride = STATIC_INSTANCE_BYTES;
        let bytes = (end - start) as u64 * stride;
        device.write_buffer_with(gpu.records, start as u64 * stride, bytes, |out| {
            let rows = out.as_chunks_mut::<{ STATIC_INSTANCE_BYTES as usize }>().0;
            for (slot, row) in slots.iter().zip(rows) {
                match slot.kind {
                    SlotKind::Compact(record) => record.write(row),
                    SlotKind::Full(_) => StaticInstance::NONE.write(row),
                }
            }
        })?;
        for (slot, live) in slots
            .iter()
            .zip(&mut self.record_live[start as usize..end as usize])
        {
            *live = matches!(slot.kind, SlotKind::Compact(_));
        }
        stats.upload_ranges += 1;
        stats.uploaded_bytes += bytes;
        Ok(())
    }

    /// Runs the expansion over `list`, or over every slot when the origin moved or the buffers
    /// were replaced.
    fn expand(
        &mut self,
        device: &Device,
        list: &[u32],
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        let all = std::mem::take(&mut self.expand_all);
        let epoch = (self.epoch, self.meshes.epoch);
        let len = self.slots.len() as u32;
        let compact = self.compact_count;
        let buffers = [
            self.meshes.geometry_table(),
            self.transforms,
            self.previous,
            self.bounds,
            self.info,
            self.overrides,
        ];
        let Some(gpu) = self.static_gpu.as_mut() else {
            return Ok(());
        };
        let count = if all { len } else { list.len() as u32 };
        if count == 0 || compact == 0 {
            return Ok(());
        }
        if !all {
            if count > gpu.list_capacity {
                gpu.list_capacity = count.next_power_of_two();
                device.destroy_buffer(gpu.list);
                gpu.list = storage(
                    device,
                    "renderer.scene.expand_list",
                    gpu.list_capacity as u64 * 4,
                )?;
                gpu.bound = None;
            }
            device.write_buffer_with(gpu.list, 0, count as u64 * 4, |out| {
                for (b, slot) in out.as_chunks_mut::<4>().0.iter_mut().zip(list) {
                    b.copy_from_slice(&slot.to_le_bytes());
                }
            })?;
            stats.uploaded_bytes += count as u64 * 4;
        }
        // One invocation per slot, 64 to a group, in rows of at most 32,768 groups.
        let groups = count.div_ceil(64);
        let x = groups.min(32_768);
        let y = groups.div_ceil(x);
        let params = [count, all as u32, x * 64, 0];
        let bytes: Vec<u8> = params.iter().flat_map(|v| v.to_le_bytes()).collect();
        device.write_buffer(gpu.params, 0, &bytes)?;
        if gpu.bound != Some(epoch) {
            if let Some(old) = gpu.bind_group.take() {
                device.destroy_bind_group(old);
            }
            let [geometries, transforms, previous, bounds, info, overrides] = buffers;
            gpu.bind_group = Some(
                device.create_bind_group(&BindGroupDesc::sequential(
                    "renderer.scene.expand",
                    gpu.layout,
                    [
                        gpu.params,
                        gpu.records,
                        gpu.cell_table,
                        geometries,
                        gpu.list,
                        transforms,
                        previous,
                        bounds,
                        info,
                        overrides,
                    ]
                    .into_iter()
                    .map(BindingResource::buffer)
                    .collect(),
                ))?,
            );
            gpu.bound = Some(epoch);
        }
        let (pipeline, group) = (gpu.pipeline, gpu.bind_group);
        if let Some(group) = group {
            device.submit_with("renderer.scene.expand", |encoder| {
                encoder.begin_compute_pass(&ComputePassDesc::new("renderer.scene.expand"));
                encoder.set_pipeline(pipeline);
                encoder.set_bind_group(0, group);
                encoder.dispatch(x, y, 1);
                encoder.end_compute_pass();
            });
        }
        stats.expanded_slots += if all { compact } else { count };
        stats.uploaded_slots += if all { 0 } else { count };
        Ok(())
    }

    /// The full instance in `slot`, if the slot holds one.
    fn full_at(&self, slot: u32) -> Option<&Instance> {
        match self.slots.get(slot as usize)?.kind {
            SlotKind::Full(at) => self.full.get(at as usize),
            SlotKind::Compact(_) => None,
        }
    }

    /// Index in `full` of the instance in `slot`, moving a compact one to the full layout
    /// first: what a change a record cannot hold does.
    fn full_index(&mut self, slot: u32) -> usize {
        let entry = self.slots[slot as usize];
        match entry.kind {
            SlotKind::Full(at) => at as usize,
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
                self.full.push(Instance {
                    slot,
                    cell,
                    current: pose,
                    previous: pose,
                    geometry: desc.geometry,
                    material: desc.material,
                    flags: desc.flags,
                    skin: None,
                    overrides: InstanceOverrides::default(),
                });
                let at = self.full.len() - 1;
                self.slots[slot as usize].kind = SlotKind::Full(at as u32);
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

    fn kind_material(&self, kind: &SlotKind) -> MaterialId {
        match kind {
            SlotKind::Compact(record) => record.material(),
            SlotKind::Full(at) => self.full[*at as usize].material,
        }
    }

    /// The instance in `slot` with nothing packed. A compact instance's position comes from
    /// its record and its cell's frame in `f64`.
    fn unpacked(&self, slot: u32) -> Option<Unpacked> {
        Some(match self.slots.get(slot as usize)?.kind {
            SlotKind::Full(at) => {
                let i = &self.full[at as usize];
                Unpacked {
                    current: i.current,
                    previous: i.previous,
                    geometry: i.geometry,
                    material: i.material,
                    flags: i.flags,
                    skin: i.skin,
                    overrides: i.overrides,
                }
            }
            SlotKind::Compact(record) => {
                let frame = self.cells[record.cell() as usize].cell.as_ref()?.frame;
                let pose = Pose {
                    position: record.position(&frame),
                    rotation: record.rotation(),
                    scale: crate::static_instance::uniform(record.scale()),
                };
                Unpacked {
                    current: pose,
                    previous: pose,
                    geometry: record.geometry(),
                    material: record.material(),
                    flags: record.flags(),
                    skin: None,
                    overrides: InstanceOverrides::default(),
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
                self.transforms,
                self.previous,
                self.bounds,
                self.info,
                self.material_buffer,
                self.meshes.geometry_table(),
                self.palette_buffer,
                self.prev_palette_buffer,
                self.overrides,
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

    /// `[transforms, previous, bounds, info]` buffers.
    pub fn instance_buffers(&self) -> [Buffer; 4] {
        [self.transforms, self.previous, self.bounds, self.info]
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
        let (center, radius) = self
            .meshes
            .geometry(instance.geometry)
            .map_or((Vec3::ZERO, 0.0), |g| g.sphere);
        let m = self.matrix(&instance.current);
        let s = instance.current.scale;
        let scale = s.x.abs().max(s.y.abs()).max(s.z.abs());
        (m.transform_point(center), radius * scale)
    }

    fn write_range(
        &mut self,
        device: &Device,
        start: u32,
        end: u32,
        stats: &mut SceneStats,
    ) -> Result<(), RenderError> {
        let count = (end - start) as usize;
        let this = &*self;
        let instances: Vec<Unpacked> = (start..end).filter_map(|s| this.unpacked(s)).collect();
        debug_assert_eq!(instances.len(), count);
        let words = |out: &mut [u8], stride: usize, row: &dyn Fn(&Unpacked, &mut [u8])| {
            for (instance, bytes) in instances.iter().zip(out.chunks_exact_mut(stride)) {
                row(instance, bytes);
            }
        };
        let put = |bytes: &mut [u8], values: &[f32]| {
            for (slot, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                slot.copy_from_slice(&v.to_le_bytes());
            }
        };
        // Each range fills the staging ring in place, rows in instance order.
        let at = |stride: u64| start as u64 * stride;
        let len = |stride: u64| count as u64 * stride;
        device.write_buffer_with(this.transforms, at(48), len(48), |out| {
            words(out, 48, &|i, b| {
                put(b, &this.matrix(&i.current).to_affine_rows())
            })
        })?;
        device.write_buffer_with(this.previous, at(48), len(48), |out| {
            words(out, 48, &|i, b| {
                put(b, &this.matrix(&i.previous).to_affine_rows())
            })
        })?;
        device.write_buffer_with(this.bounds, at(16), len(16), |out| {
            words(out, 16, &|i, b| {
                let (c, r) = this.sphere(i);
                put(b, &[c.x, c.y, c.z, r]);
            })
        })?;
        device.write_buffer_with(this.info, at(16), len(16), |out| {
            words(out, 16, &|i, b| {
                let skin = i.skin.map_or(NO_SKIN, |(offset, _)| offset);
                let values = [
                    i.geometry.0,
                    i.material.0,
                    i.flags | mirrored_flag(&i.current),
                    skin,
                ];
                for (slot, v) in b.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                    slot.copy_from_slice(&v.to_le_bytes());
                }
            })
        })?;
        device.write_buffer_with(this.overrides, at(32), len(32), |out| {
            words(out, 32, &|i, b| b.copy_from_slice(&i.overrides.to_bytes()))
        })?;
        stats.uploaded_slots += count as u32;
        stats.upload_ranges += 1;
        stats.uploaded_bytes += (count * 160) as u64;
        Ok(())
    }
}

/// A records buffer for `capacity` slots with the empty record in every one.
fn empty_records(device: &Device, capacity: u32) -> Result<Buffer, RenderError> {
    let buffer = storage(
        device,
        "renderer.scene.records",
        capacity as u64 * STATIC_INSTANCE_BYTES,
    )?;
    device.write_buffer_with(buffer, 0, capacity as u64 * STATIC_INSTANCE_BYTES, |out| {
        for row in out.as_chunks_mut::<{ STATIC_INSTANCE_BYTES as usize }>().0 {
            StaticInstance::NONE.write(row);
        }
    })?;
    Ok(buffer)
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
                .find_map(|l| l.trim().strip_prefix(prefix.as_str()))
                .unwrap_or_else(|| panic!("{name} is not in SCENE_WGSL"));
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
        let device = Device::headless().ok()?;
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

    fn read_f32(device: &Device, buffer: Buffer, offset: u64, n: u64) -> Vec<f32> {
        let bytes = device.read_buffer(buffer, offset, n * 4).unwrap();
        let (chunks, _) = bytes.as_chunks::<4>();
        chunks.iter().map(|c| f32::from_le_bytes(*c)).collect()
    }

    #[test]
    fn forward_bindings_are_the_fallbacks() {
        let Some((device, scene, _)) = scene() else {
            return;
        };
        let b = scene.forward_bindings();
        assert_eq!(b.light, scene.forward_light_buffer());
        for (buffer, size) in [
            (b.view_light, 432),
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
        assert_eq!((stats.uploaded_slots, stats.upload_ranges), (100, 1));
        // Nothing changed: nothing written.
        scene.end_frame();
        assert_eq!(scene.upload(&device).unwrap().uploaded_slots, 0);
        // Two neighbours and one far away: two ranges.
        for &i in &[10usize, 12, 80] {
            scene
                .set_transform(ids[i], at(500.0), Quat::IDENTITY, Vec3::ONE)
                .unwrap();
        }
        let stats = scene.upload(&device).unwrap();
        assert_eq!((stats.uploaded_slots, stats.upload_ranges), (4, 2));
        let row = read_f32(&device, scene.instance_buffers()[0], 80 * 48, 12);
        assert_eq!(row[3], 500.0);
        // Previous transform still holds the old place until the next frame.
        let prev = read_f32(&device, scene.instance_buffers()[1], 80 * 48, 12);
        assert_eq!(prev[3], 80.0);
        scene.end_frame();
        let stats = scene.upload(&device).unwrap();
        // Slots 10..=12 coalesce (11 rides along) and 80 is its own range.
        assert_eq!((stats.uploaded_slots, stats.upload_ranges), (4, 2));
        let prev = read_f32(&device, scene.instance_buffers()[1], 80 * 48, 12);
        assert_eq!(prev[3], 500.0);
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
        let row = read_f32(&device, scene.instance_buffers()[0], 0, 12);
        assert_eq!(row[3], 3.0);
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
        let row = read_f32(&device, scene.instance_buffers()[0], 1499 * 48, 12);
        assert_eq!(row[3], 1499.0);
        let sphere = read_f32(&device, scene.instance_buffers()[2], 10 * 16, 4);
        assert_eq!(sphere[0], 10.0);
        assert!((sphere[3] - 3f32.sqrt()).abs() < 1e-5);
    }
}
