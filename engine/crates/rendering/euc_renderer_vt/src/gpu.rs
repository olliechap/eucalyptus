//! The GPU side: the physical atlas, each texture's indirection texture and parameters, and the
//! feedback target with its readbacks.
//!
//! [`VtGpu::apply`] writes one [`VtFrame`]: page bytes into atlas slots and changed page table
//! rows into the indirection textures, through the staging ring, landing before the next
//! submit. [`FeedbackTarget::record_readback`] copies the feedback target and reads it in the
//! frame's own command list; [`FeedbackTarget::collect`] takes what has landed and never
//! waits, so feedback reaches [`crate::VirtualTextureSystem::submit_feedback`] a few frames
//! late, as the renderer spec's N−2 has it.

use std::collections::{BTreeMap, VecDeque};

use euc_rhi::{
    BindGroup, BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferTextureLayout, BufferUsage,
    CommandEncoder, Device, Format, Readback, Sampler, SamplerDesc, SamplerKind, ShaderStages,
    Texture, TextureAspect, TextureDesc, TextureRegion, TextureUsage,
};

use crate::format::{decode_page, VtHeader, VtPageFormat};
use crate::layout::VirtualTextureId;
use crate::shader::VtParams;
use crate::system::{AtlasResize, VirtualTextureSystem, VtFrame, VtSettings};
use crate::twin::slot_origin;
use crate::VtError;

fn rhi(e: euc_rhi::RhiError) -> VtError {
    VtError::Gpu(e.to_string())
}

/// The atlas's texture format for a page format.
pub fn atlas_format(format: VtPageFormat) -> Format {
    match format {
        VtPageFormat::Rgba8Unorm => Format::Rgba8Unorm,
        VtPageFormat::Rgba8Srgb => Format::Rgba8UnormSrgb,
        VtPageFormat::Rgba16Float => Format::Rgba16Float,
        VtPageFormat::Bc7Unorm => Format::Bc7RgbaUnorm,
        VtPageFormat::Bc7Srgb => Format::Bc7RgbaUnormSrgb,
        VtPageFormat::Bc5Unorm => Format::Bc5RgUnorm,
        VtPageFormat::Bc6hUfloat => Format::Bc6hRgbUfloat,
        VtPageFormat::Etc2Rgba8Unorm => Format::Etc2Rgba8Unorm,
        VtPageFormat::Etc2Rgba8Srgb => Format::Etc2Rgba8UnormSrgb,
        VtPageFormat::EacRg11Unorm => Format::EacRg11Unorm,
        VtPageFormat::Rgb9e5Ufloat => Format::Rgb9e5Ufloat,
    }
}

/// What an atlas of `format` pages holds on `device`: the format itself, or, for a block
/// format whose compression family the device lacks (an adapter without BC, or a device asked
/// for none), its uncompressed format, which each page is transcoded to as it lands (REND-40).
/// The family is checked against its own caps flag (APIPE-50 C4): BC pages need BC, and
/// `web-client-etc2`'s ETC2 and EAC pages need ETC2 (APIPE-50c). RGB9E5 is core and always held
/// as it is.
pub fn atlas_page_format(device: &Device, format: VtPageFormat) -> VtPageFormat {
    if !device.caps().supports(atlas_format(format)) {
        format.uncompressed()
    } else {
        format
    }
}

struct GpuTexture {
    table: Texture,
    params: Buffer,
    values: VtParams,
    group: BindGroup,
    table_bytes: u64,
}

/// One page format's atlas and every texture's indirection texture and parameters.
pub struct VtGpu {
    settings: VtSettings,
    format: VtPageFormat,
    /// What the atlas holds: `format`, or its uncompressed format when pages are transcoded.
    held: VtPageFormat,
    /// Pages transcoded on upload so far.
    transcoded: u64,
    atlas: Texture,
    /// The atlas's size now: [`VirtualTextureSystem::slots_per_side`] follows a budget and
    /// memory pressure (REND-42).
    slots_per_side: u32,
    side: u32,
    sampler: Sampler,
    layout: BindGroupLayout,
    textures: BTreeMap<VirtualTextureId, GpuTexture>,
}

impl VtGpu {
    /// The atlas for `format`, `r.vt.atlas_size` texels a side. A system that has already
    /// resized its atlas passes its size with [`VtGpu::with_slots`].
    pub fn new(
        device: &Device,
        settings: VtSettings,
        format: VtPageFormat,
    ) -> Result<Self, VtError> {
        Self::with_slots(device, settings, format, settings.slots_per_side())
    }

    /// The atlas for `format` at `slots_per_side` slots a side.
    pub fn with_slots(
        device: &Device,
        settings: VtSettings,
        format: VtPageFormat,
        slots_per_side: u32,
    ) -> Result<Self, VtError> {
        let side = settings.atlas_side(slots_per_side);
        let max = device.caps().max_texture_dimension_2d;
        if side > max {
            return Err(VtError::Gpu(format!(
                "an atlas of {side} texels; this adapter allows {max}"
            )));
        }
        let held = atlas_page_format(device, format);
        // A block atlas is whole 4×4 blocks, and so is every slot in it (REND-40).
        if held.is_block() && (!side.is_multiple_of(4) || !settings.slot_texels().is_multiple_of(4))
        {
            return Err(VtError::Gpu(format!(
                "a {held:?} atlas needs whole 4x4 blocks; this one is {side} texels a side with {} texel slots",
                settings.slot_texels()
            )));
        }
        let atlas = Self::make_atlas(device, side, held)?;
        let mut sampler = SamplerDesc::linear("vt.atlas");
        sampler.mip_filter = euc_rhi::FilterMode::Nearest;
        let sampler = device.create_sampler(&sampler).map_err(rhi)?;
        let stages = ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE;
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "vt.texture",
                vec![
                    BindGroupLayoutEntry::new(0, stages, BindingType::UniformBuffer),
                    BindGroupLayoutEntry::new(1, stages, BindingType::TEXTURE_2D_UINT),
                    BindGroupLayoutEntry::new(2, stages, BindingType::TEXTURE_2D),
                    BindGroupLayoutEntry::new(
                        3,
                        stages,
                        BindingType::Sampler(SamplerKind::Filtering),
                    ),
                ],
            ))
            .map_err(rhi)?;
        Ok(Self {
            settings,
            format,
            held,
            transcoded: 0,
            atlas,
            slots_per_side,
            side,
            sampler,
            layout,
            textures: BTreeMap::new(),
        })
    }

    fn make_atlas(device: &Device, side: u32, format: VtPageFormat) -> Result<Texture, VtError> {
        device
            .create_texture(&TextureDesc::d2(
                "vt.atlas",
                side,
                side,
                atlas_format(format),
                // Copied from when the atlas resizes; an uncompressed atlas is also drawn into
                // by runtime textures' producers (REND-44). RGB9E5 cannot be rendered to
                // (APIPE-50c), so its atlas, as a block one, is only copied into.
                if format.is_block() || format == VtPageFormat::Rgb9e5Ufloat {
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC
                } else {
                    TextureUsage::SAMPLED
                        | TextureUsage::COPY_DST
                        | TextureUsage::COPY_SRC
                        | TextureUsage::COLOR_TARGET
                },
            ))
            .map_err(rhi)
    }

    fn make_group(
        &self,
        device: &Device,
        id: VirtualTextureId,
        params: Buffer,
        table: Texture,
    ) -> Result<BindGroup, VtError> {
        device
            .create_bind_group(&BindGroupDesc::sequential(
                format!("vt.texture.{}", id.0),
                self.layout,
                vec![
                    BindingResource::buffer(params),
                    BindingResource::Texture(table),
                    BindingResource::Texture(self.atlas),
                    BindingResource::Sampler(self.sampler),
                ],
            ))
            .map_err(rhi)
    }

    /// Slots a side of the atlas now.
    pub fn slots_per_side(&self) -> u32 {
        self.slots_per_side
    }

    /// The page format the textures are cooked in.
    pub fn format(&self) -> VtPageFormat {
        self.format
    }

    /// What the atlas holds: the page format, or its uncompressed format when this device has
    /// no BC and pages are transcoded as they land (REND-40). A system charges its atlas at
    /// this format's bytes ([`VirtualTextureSystem::set_atlas_format`]).
    pub fn atlas_page_format(&self) -> VtPageFormat {
        self.held
    }

    /// True when block pages are transcoded on upload.
    pub fn transcodes(&self) -> bool {
        self.held != self.format
    }

    /// Pages transcoded on upload so far.
    pub fn transcoded(&self) -> u64 {
        self.transcoded
    }

    /// Texels a side of the atlas now.
    pub fn atlas_side(&self) -> u32 {
        self.side
    }

    /// Group layout of a texture's bindings: 0 its `VtParams` uniform, 1 its indirection
    /// texture, 2 the atlas, 3 the sampler.
    pub fn bind_group_layout(&self) -> BindGroupLayout {
        self.layout
    }

    pub fn atlas(&self) -> Texture {
        self.atlas
    }

    /// Creates a texture's indirection texture and parameters. Its table is written by the
    /// next [`VtGpu::apply`].
    pub fn add(
        &mut self,
        device: &Device,
        id: VirtualTextureId,
        header: &VtHeader,
    ) -> Result<(), VtError> {
        if header.format != self.format {
            return Err(VtError::Layout(format!(
                "a {:?} texture in the {:?} atlas",
                header.format, self.format
            )));
        }
        let layout = header.layout;
        let (w, h) = layout.pages(0);
        let max = device.caps().max_texture_dimension_2d;
        if w > max || h > max {
            return Err(VtError::Gpu(format!(
                "{w}x{h} pages; an indirection texture may be {max} a side"
            )));
        }
        let table = device
            .create_texture(
                &TextureDesc::d2(
                    format!("vt.table.{}", id.0),
                    w,
                    h,
                    Format::R32Uint,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                )
                .with_mips(u16::from(layout.mips())),
            )
            .map_err(rhi)?;
        let values =
            VtParams::new(id, header, &self.settings).with_atlas(self.slots_per_side, self.side);
        let params = device
            .create_buffer_init(
                &BufferDesc::new(
                    format!("vt.params.{}", id.0),
                    VtParams::BYTES,
                    BufferUsage::UNIFORM,
                ),
                &values.to_bytes(),
            )
            .map_err(rhi)?;
        let group = self.make_group(device, id, params, table)?;
        let table_bytes = u64::from(layout.page_count()) * 4;
        self.textures.insert(
            id,
            GpuTexture {
                table,
                params,
                values,
                group,
                table_bytes,
            },
        );
        Ok(())
    }

    /// Frees the atlas, the sampler and every texture's table, parameters and group.
    pub fn destroy(self, device: &Device) {
        for (_, t) in self.textures {
            device.destroy_bind_group(t.group);
            device.destroy_texture(t.table);
            device.destroy_buffer(t.params);
        }
        device.destroy_texture(self.atlas);
        device.destroy_sampler(self.sampler);
    }

    pub fn remove(&mut self, device: &Device, id: VirtualTextureId) {
        if let Some(t) = self.textures.remove(&id) {
            device.destroy_bind_group(t.group);
            device.destroy_texture(t.table);
            device.destroy_buffer(t.params);
        }
    }

    /// The atlas's linear, clamping sampler with no mips.
    pub fn sampler(&self) -> Sampler {
        self.sampler
    }

    /// A texture's `VtParams` uniform and indirection texture, which a material binds with the
    /// atlas (REND-39).
    pub fn resources(&self, id: VirtualTextureId) -> Option<(Buffer, Texture)> {
        self.textures.get(&id).map(|t| (t.params, t.table))
    }

    /// The bind group a texture is sampled through.
    pub fn bind_group(&self, id: VirtualTextureId) -> Option<BindGroup> {
        self.textures.get(&id).map(|t| t.group)
    }

    /// Writes a frame's uploads into the atlas and its table rows into indirection textures,
    /// after resizing the atlas if the frame does ([`VtGpu::resize`]). True when the atlas
    /// texture changed, so whatever binds it (a material's group) must bind the new one.
    pub fn apply(&mut self, device: &Device, frame: &VtFrame) -> Result<bool, VtError> {
        let resized = match &frame.resize {
            Some(r) => {
                self.resize(device, r)?;
                true
            }
            None => false,
        };
        let s = self.settings.slot_texels();
        for upload in &frame.uploads {
            let (x, y) = slot_origin(upload.slot, self.slots_per_side, s);
            let region = TextureRegion {
                mip: 0,
                origin: [x, y, 0],
                extent: [s, s, 1],
                aspect: TextureAspect::All,
            };
            if self.transcodes() {
                // The system checked the page's length, so it decodes.
                let Ok(texels) = decode_page(self.format, s, &upload.bytes) else {
                    continue;
                };
                device
                    .write_texture(self.atlas, &region, &texels, None)
                    .map_err(rhi)?;
                self.transcoded += 1;
            } else {
                device
                    .write_texture(self.atlas, &region, &upload.bytes, None)
                    .map_err(rhi)?;
            }
        }
        for table in &frame.tables {
            let Some(t) = self.textures.get(&table.vt) else {
                continue;
            };
            let r = table.rect;
            let region = TextureRegion {
                mip: u32::from(r.mip),
                origin: [r.x, r.y, 0],
                extent: [r.width, r.height, 1],
                aspect: TextureAspect::All,
            };
            let bytes: Vec<u8> = table.words.iter().flat_map(|w| w.to_le_bytes()).collect();
            device
                .write_texture(t.table, &region, &bytes, None)
                .map_err(rhi)?;
        }
        Ok(resized)
    }

    /// Makes an atlas of the new size and copies every page that stays into its new slot, on
    /// the GPU: the pending uploads into the old atlas are submitted first, then one list of
    /// copies; nothing waits. The old atlas is destroyed once the GPU is done with it. Every
    /// texture's `VtParams` takes the new size and its group the new atlas.
    pub fn resize(&mut self, device: &Device, resize: &AtlasResize) -> Result<(), VtError> {
        let atlas = Self::make_atlas(device, resize.side, self.held)?;
        let old = self.atlas;
        let s = self.settings.slot_texels();
        let (from_side, to_side) = (self.slots_per_side, resize.slots_per_side);
        device.flush_uploads();
        device.submit_with("vt.atlas_resize", |encoder| {
            for &(from, to) in &resize.moves {
                let (fx, fy) = slot_origin(from, from_side, s);
                let (tx, ty) = slot_origin(to, to_side, s);
                let region = |x, y| TextureRegion {
                    mip: 0,
                    origin: [x, y, 0],
                    extent: [s, s, 1],
                    aspect: TextureAspect::All,
                };
                encoder.copy_texture(old, &region(fx, fy), atlas, &region(tx, ty));
            }
        });
        device.destroy_texture(old);
        self.atlas = atlas;
        self.slots_per_side = to_side;
        self.side = resize.side;
        let ids: Vec<VirtualTextureId> = self.textures.keys().copied().collect();
        for id in ids {
            let (params, table, values) = {
                let t = &self.textures[&id];
                (
                    t.params,
                    t.table,
                    t.values.with_atlas(self.slots_per_side, self.side),
                )
            };
            device
                .write_buffer(params, 0, &values.to_bytes())
                .map_err(rhi)?;
            let group = self.make_group(device, id, params, table)?;
            let t = self.textures.get_mut(&id).expect("listed");
            device.destroy_bind_group(t.group);
            t.group = group;
            t.values = values;
        }
        Ok(())
    }

    /// `r.vt.anisotropy` of the textures added from now on and of every texture already
    /// added: their `VtParams` are written again (REND-41). No pipeline or group changes.
    pub fn set_anisotropy(&mut self, device: &Device, anisotropy: u32) -> Result<(), VtError> {
        let anisotropy = anisotropy.clamp(1, 16);
        self.settings.anisotropy = anisotropy;
        for t in self.textures.values_mut() {
            if t.values.anisotropy == anisotropy {
                continue;
            }
            t.values = t.values.with_anisotropy(anisotropy);
            device
                .write_buffer(t.params, 0, &t.values.to_bytes())
                .map_err(rhi)?;
        }
        Ok(())
    }

    /// The `r.vt.anisotropy` the textures sample with.
    pub fn anisotropy(&self) -> u32 {
        self.settings.anisotropy.max(1)
    }

    /// Writes every texture's whole table: after [`VtGpu::add`] of a texture that already has
    /// resident pages.
    pub fn write_tables(
        &self,
        device: &Device,
        system: &VirtualTextureSystem,
    ) -> Result<(), VtError> {
        for (id, t) in &self.textures {
            let Some(table) = system.table(*id) else {
                continue;
            };
            let layout = table.layout();
            for m in 0..layout.mips() {
                let (w, h) = layout.pages(m);
                let bytes: Vec<u8> = table
                    .mip_words(m)
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect();
                let region = TextureRegion {
                    mip: u32::from(m),
                    origin: [0; 3],
                    extent: [w, h, 1],
                    aspect: TextureAspect::All,
                };
                device
                    .write_texture(t.table, &region, &bytes, None)
                    .map_err(rhi)?;
            }
        }
        Ok(())
    }

    /// GPU memory held: the atlas, the indirection textures and the parameters.
    pub fn memory_bytes(&self) -> u64 {
        self.held.image_bytes(self.side, self.side)
            + self
                .textures
                .values()
                .map(|t| t.table_bytes + VtParams::BYTES)
                .sum::<u64>()
    }
}

/// Feedback readbacks a target keeps in flight before it skips a frame.
pub const FEEDBACK_IN_FLIGHT: usize = 4;

/// The feedback target, `Rg32Uint` at `1/r.vt.feedback_scale` of the view, and its readbacks.
pub struct FeedbackTarget {
    texture: Texture,
    buffer: Buffer,
    width: u32,
    height: u32,
    row_bytes: u32,
    pending: VecDeque<(u64, Readback)>,
    skipped: u64,
}

impl FeedbackTarget {
    pub fn new(
        device: &Device,
        view_width: u32,
        view_height: u32,
        scale: u32,
    ) -> Result<Self, VtError> {
        let scale = scale.max(1);
        let width = view_width.div_ceil(scale).max(1);
        let height = view_height.div_ceil(scale).max(1);
        let texture = device
            .create_texture(&TextureDesc::d2(
                "vt.feedback",
                width,
                height,
                Format::Rg32Uint,
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
            ))
            .map_err(rhi)?;
        let row_bytes = (width * 8).div_ceil(256) * 256;
        let buffer = device
            .create_buffer(&BufferDesc::new(
                "vt.feedback.copy",
                u64::from(row_bytes) * u64::from(height),
                BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
            ))
            .map_err(rhi)?;
        Ok(Self {
            texture,
            buffer,
            width,
            height,
            row_bytes,
            pending: VecDeque::new(),
            skipped: 0,
        })
    }

    pub fn texture(&self) -> Texture {
        self.texture
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// This frame's sample spot ([`crate::feedback_jitter`]) as a clip-space offset: what the
    /// feedback pass adds to `clip.xy / clip.w`.
    pub fn clip_jitter(&self, frame: u64, scale: u32) -> [f32; 2] {
        let [x, y] = crate::feedback::feedback_jitter(frame, scale);
        [2.0 * x / self.width as f32, 2.0 * y / self.height as f32]
    }

    /// Frames whose feedback was not read because [`FEEDBACK_IN_FLIGHT`] reads were pending.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Copies the target and reads it, after the feedback pass, in the same list. Outside any
    /// pass.
    pub fn record_readback(
        &mut self,
        encoder: &mut CommandEncoder,
        frame: u64,
    ) -> Result<(), VtError> {
        if self.pending.len() >= FEEDBACK_IN_FLIGHT {
            self.skipped += 1;
            return Ok(());
        }
        encoder.copy_texture_to_buffer(
            self.texture,
            &TextureRegion::full(self.width, self.height),
            self.buffer,
            &BufferTextureLayout {
                offset: 0,
                bytes_per_row: self.row_bytes,
                rows_per_image: self.height,
            },
        );
        let read = encoder
            .read_buffer(
                self.buffer,
                0,
                u64::from(self.row_bytes) * u64::from(self.height),
            )
            .map_err(rhi)?;
        self.pending.push_back((frame, read));
        Ok(())
    }

    /// The feedback frames that have landed, oldest first, as word pairs, rows in order.
    /// Polls the device once and never waits.
    pub fn collect(&mut self, device: &Device) -> Vec<(u64, Vec<u32>)> {
        device.poll();
        let mut out = Vec::new();
        while let Some((frame, read)) = self.pending.front_mut() {
            let frame = *frame;
            match read.try_take() {
                None => break,
                Some(result) => {
                    self.pending.pop_front();
                    if let Ok(bytes) = result {
                        out.push((frame, self.unpad(&bytes)));
                    }
                }
            }
        }
        out
    }

    fn unpad(&self, bytes: &[u8]) -> Vec<u32> {
        let mut words = Vec::with_capacity((self.width * self.height * 2) as usize);
        for row in 0..self.height as usize {
            let start = row * self.row_bytes as usize;
            let line = &bytes[start..start + self.width as usize * 8];
            words.extend(
                line.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c)),
            );
        }
        words
    }
}
