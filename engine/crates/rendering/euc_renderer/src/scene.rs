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

use euc_math::{Quat, Vec3, WorldPos};
use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, Device, PipelineHandle,
    ShaderStages,
};

use crate::deferred::BinPipelines;
use crate::forward_light::{ForwardBindings, ForwardLight};
use crate::math::{Mat4, Mat4Ext};
use crate::mesh::{GeometryId, MeshPool, RangeAllocator};
use crate::shading_model::{ShadingModelDesc, ShadingModelTable};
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

#[derive(Clone, Debug)]
struct Instance {
    id: u32,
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
    instances: Vec<Instance>,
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
        let entries = (0..9)
            .map(|binding| {
                BindGroupLayoutEntry::new(binding, ShaderStages::ALL, BindingType::STORAGE_READ)
            })
            .collect();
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
            instances: Vec::new(),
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
        if let Some(user) = self.instances.iter().find(|i| i.material == id) {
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
        self.instances[slot as usize].overrides = overrides;
        self.mark(slot);
        Ok(())
    }

    pub fn overrides(&self, id: InstanceId) -> Option<InstanceOverrides> {
        Some(self.instances[self.slot(id)? as usize].overrides)
    }

    /// The material an instance draws with.
    pub fn material_of(&self, id: InstanceId) -> Option<MaterialId> {
        Some(self.instances[self.slot(id)? as usize].material)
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
        if self.instances.len() as u32 >= self.max_instances {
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
        let slot = self.instances.len() as u32;
        self.ids[index as usize].0 = slot;
        let pose = Pose {
            position: desc.position,
            rotation: desc.rotation,
            scale: desc.scale,
        };
        self.instances.push(Instance {
            id: index,
            current: pose,
            previous: pose,
            geometry: desc.geometry,
            material: desc.material,
            flags: desc.flags & !FLAG_MIRRORED,
            skin: None,
            overrides: InstanceOverrides::default(),
        });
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
        if let Some((offset, joints)) = self.instances[slot as usize].skin {
            self.palette_alloc.free(offset, joints);
        }
        let last = self.instances.len() as u32 - 1;
        self.instances.swap_remove(slot as usize);
        self.dirty.pop();
        if slot != last {
            let moved = self.instances[slot as usize].id;
            self.ids[moved as usize].0 = slot;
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
        self.instances[slot as usize].current = Pose {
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
        let slot = self.slot_or_err(id)? as usize;
        self.instances[slot].previous = self.instances[slot].current;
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
        self.instances[slot as usize].material = material;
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
        if self.meshes.geometry(geometry).is_none() {
            return Err(RenderError::UnknownHandle(format!(
                "geometry {}",
                geometry.0
            )));
        }
        self.instances[slot as usize].geometry = geometry;
        self.mark(slot);
        self.draw_revision += 1;
        Ok(())
    }

    /// The `FLAG_*` bits of an instance.
    pub fn flags(&self, id: InstanceId) -> Option<u32> {
        Some(self.instances[self.slot(id)? as usize].flags)
    }

    pub fn set_flags(&mut self, id: InstanceId, flags: u32) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)?;
        self.instances[slot as usize].flags = flags & !FLAG_MIRRORED;
        self.mark(slot);
        Ok(())
    }

    /// Sets a skinned instance's joint matrices (model space, already multiplied by the inverse
    /// bind matrices). The first call allocates its palette range.
    pub fn set_skin(&mut self, id: InstanceId, joints: &[Mat4]) -> Result<(), RenderError> {
        let slot = self.slot_or_err(id)? as usize;
        let count = joints.len() as u32;
        let offset = match self.instances[slot].skin {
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
                self.instances[slot].skin = Some((offset, count));
                for (i, m) in joints.iter().enumerate() {
                    self.prev_palette[offset as usize + i] = m.to_affine_rows();
                }
                self.mark(slot as u32);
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
            let instance = &mut self.instances[slot as usize];
            if instance.previous != instance.current {
                instance.previous = instance.current;
                self.mark(slot);
            }
        }
        let skinned = std::mem::take(&mut self.skinned_now);
        for index in skinned {
            let slot = self.ids[index as usize].0;
            if let Some((offset, n)) = self.instances.get(slot as usize).and_then(|i| i.skin) {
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

    /// Moves the origin and rewrites every transform. The renderer calls this when the main
    /// camera strays far from the origin.
    pub fn rebase(&mut self, origin: WorldPos) {
        self.origin = origin;
        for slot in 0..self.instances.len() as u32 {
            self.mark(slot);
        }
    }

    pub fn len(&self) -> u32 {
        self.instances.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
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
        self.instances
            .iter()
            .enumerate()
            .map(|(slot, i)| (slot as u32, i.geometry, i.flags | mirrored_flag(&i.current)))
    }

    /// True when the instance's transform mirrors it ([`FLAG_MIRRORED`]).
    pub fn is_mirrored(&self, id: InstanceId) -> Option<bool> {
        let instance = &self.instances[self.slot(id)? as usize];
        Some(mirrored_flag(&instance.current) != 0)
    }

    /// Material of the instance in `slot`, as [`Self::draw_items`] numbers them.
    pub fn slot_material(&self, slot: u32) -> Option<MaterialId> {
        self.instances.get(slot as usize).map(|i| i.material)
    }

    /// The instance in `slot`, as [`Self::draw_items`] numbers them.
    pub fn slot_instance(&self, slot: u32) -> Option<InstanceId> {
        let index = self.instances.get(slot as usize)?.id;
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
        self.instances.get(slot as usize).map(|i| self.sphere(i))
    }

    /// World-from-model matrix of an instance this frame, relative to the origin.
    pub fn transform(&self, id: InstanceId) -> Option<Mat4> {
        let slot = self.slot(id)?;
        Some(self.matrix(&self.instances[slot as usize].current))
    }

    /// World bounding sphere of an instance, relative to the origin.
    pub fn bounds(&self, id: InstanceId) -> Option<(Vec3, f32)> {
        let slot = self.slot(id)?;
        Some(self.sphere(&self.instances[slot as usize]))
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
            for slot in 0..self.instances.len() as u32 {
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
        let mut slots = std::mem::take(&mut self.dirty_slots);
        slots.sort_unstable();
        slots.dedup();
        let mut i = 0;
        while i < slots.len() {
            let start = slots[i];
            let mut end = start;
            while i + 1 < slots.len() && slots[i + 1] <= end + COALESCE_GAP {
                i += 1;
                end = slots[i];
            }
            i += 1;
            self.write_range(device, start, end + 1, &mut stats)?;
        }
        for slot in slots {
            if let Some(flag) = self.dirty.get_mut(slot as usize) {
                *flag = false;
            }
        }
        stats.capacity = self.capacity;
        self.stats = stats;
        Ok(stats)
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
        let group = device.create_bind_group(&BindGroupDesc::sequential(
            "renderer.scene",
            self.layout,
            [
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
            .into_iter()
            .map(BindingResource::buffer)
            .collect(),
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

    fn sphere(&self, instance: &Instance) -> (Vec3, f32) {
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
        let instances = &this.instances[start as usize..end as usize];
        let words = |out: &mut [u8], stride: usize, row: &dyn Fn(&Instance, &mut [u8])| {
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
