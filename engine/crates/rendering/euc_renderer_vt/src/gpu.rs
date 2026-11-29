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

use crate::format::{VtHeader, VtPageFormat};
use crate::layout::VirtualTextureId;
use crate::shader::VtParams;
use crate::system::{VirtualTextureSystem, VtFrame, VtSettings};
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
    }
}

struct GpuTexture {
    table: Texture,
    params: Buffer,
    group: BindGroup,
    table_bytes: u64,
}

/// One page format's atlas and every texture's indirection texture and parameters.
pub struct VtGpu {
    settings: VtSettings,
    format: VtPageFormat,
    atlas: Texture,
    sampler: Sampler,
    layout: BindGroupLayout,
    textures: BTreeMap<VirtualTextureId, GpuTexture>,
}

impl VtGpu {
    /// The atlas for `format`, `r.vt.atlas_size` texels a side.
    pub fn new(
        device: &Device,
        settings: VtSettings,
        format: VtPageFormat,
    ) -> Result<Self, VtError> {
        let side = settings.atlas_size;
        let max = device.caps().max_texture_dimension_2d;
        if side > max {
            return Err(VtError::Gpu(format!(
                "an atlas of {side} texels; this adapter allows {max}"
            )));
        }
        let atlas = device
            .create_texture(&TextureDesc::d2(
                "vt.atlas",
                side,
                side,
                atlas_format(format),
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))
            .map_err(rhi)?;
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
            atlas,
            sampler,
            layout,
            textures: BTreeMap::new(),
        })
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
        let params = VtParams::new(id, header, &self.settings);
        let params = device
            .create_buffer_init(
                &BufferDesc::new(
                    format!("vt.params.{}", id.0),
                    VtParams::BYTES,
                    BufferUsage::UNIFORM,
                ),
                &params.to_bytes(),
            )
            .map_err(rhi)?;
        let group = device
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
            .map_err(rhi)?;
        let table_bytes = u64::from(layout.page_count()) * 4;
        self.textures.insert(
            id,
            GpuTexture {
                table,
                params,
                group,
                table_bytes,
            },
        );
        Ok(())
    }

    pub fn remove(&mut self, device: &Device, id: VirtualTextureId) {
        if let Some(t) = self.textures.remove(&id) {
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

    /// Writes a frame's uploads into the atlas and its table rows into indirection textures.
    pub fn apply(&self, device: &Device, frame: &VtFrame) -> Result<(), VtError> {
        let s = self.settings.slot_texels();
        for upload in &frame.uploads {
            let (x, y) = slot_origin(upload.slot, self.settings.slots_per_side(), s);
            let region = TextureRegion {
                mip: 0,
                origin: [x, y, 0],
                extent: [s, s, 1],
                aspect: TextureAspect::All,
            };
            device
                .write_texture(self.atlas, &region, &upload.bytes, None)
                .map_err(rhi)?;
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
        Ok(())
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
        let side = u64::from(self.settings.atlas_size);
        side * side * 4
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
