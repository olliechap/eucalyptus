//! Copy commands on Vulkan (RHI-10c), with `euc_rhi`'s checks: `copy_buffer`,
//! `copy_buffer_to_texture`, `clear_buffer`, `update_buffer`, `copy_from_staging` and
//! `copy_staging_to_texture`. A bad copy is logged (`EncoderState`, or `InvalidHandle` for a
//! destroyed resource) and skipped, as on `wgpu`, so nothing invalid reaches the driver.
//!
//! Until RHI-11 records the render graph's barriers, each copy has a full memory barrier before
//! it (unless one was just recorded) and its list ends with one, so a copy is ordered against
//! everything before and after it, in its list and in earlier and later submits on its queue, as
//! `wgpu` orders it. Images rest in `GENERAL` (the staging ring moves each new image there before
//! its first use), and copies into them use `GENERAL`.

use ash::vk;
use euc_rhi::staging_core::{check_texture_upload, round_up};
use euc_rhi::{
    Buffer, BufferTextureLayout, BufferUsage, QueueKind, StagingSlice, StagingTextureSlice,
    Texture, TextureDesc, TextureDimension, TextureRegion, ValidationKind,
};

use crate::command::{CommandEncoder, CommandList, Last};
use crate::device::Device;
use crate::resources::aspects;
use crate::staging::Pending;

/// Every mip and layer of a texture of `desc`, as its image was made.
pub(crate) fn whole_image(desc: &TextureDesc) -> vk::ImageSubresourceRange {
    let layers = match desc.dimension {
        TextureDimension::D3 => 1,
        TextureDimension::Cube => u32::from(desc.array_layers).max(6).next_multiple_of(6),
        _ => u32::from(desc.array_layers.max(1)),
    };
    vk::ImageSubresourceRange {
        aspect_mask: aspects(desc.format),
        base_mip_level: 0,
        level_count: u32::from(desc.mip_levels.max(1)),
        base_array_layer: 0,
        layer_count: layers,
    }
}

/// The copy of `region` of a `desc` texture from buffer rows `bytes_per_row` apart,
/// `rows_per_image` block rows to an image, starting at `offset`. A compressed region is copied
/// in whole blocks, clamped to the mip's edge as Vulkan asks
/// (VUID-vkCmdCopyBufferToImage-imageExtent-00207).
pub(crate) fn image_copy(
    desc: &TextureDesc,
    region: &TextureRegion,
    offset: u64,
    bytes_per_row: u32,
    rows_per_image: u32,
) -> vk::BufferImageCopy {
    let (bw, bh, block) = desc.format.block_size();
    let [mw, mh] = desc.mip_extent(region.mip);
    let [x, y, z] = region.origin;
    let [w, h, d] = region.extent;
    let width = (w.div_ceil(bw) * bw).min(mw.saturating_sub(x));
    let height = (h.div_ceil(bh) * bh).min(mh.saturating_sub(y));
    let (offset_z, depth, base_layer, layers) = match desc.dimension {
        TextureDimension::D3 => (z, d.max(1), 0, 1),
        _ => (0, 1, z, d.max(1)),
    };
    let aspect = if desc.format.is_depth() {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    };
    vk::BufferImageCopy {
        buffer_offset: offset,
        buffer_row_length: bytes_per_row / block * bw,
        buffer_image_height: rows_per_image * bh,
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: aspect,
            mip_level: region.mip,
            base_array_layer: base_layer,
            layer_count: layers,
        },
        image_offset: vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z: offset_z as i32,
        },
        image_extent: vk::Extent3D {
            width,
            height,
            depth,
        },
    }
}

/// The staging ring's pending list as a command list for `kind`: image moves to `GENERAL` and a
/// full barrier, the copies, and a full barrier after them.
pub(crate) fn record_pending(device: &Device, kind: QueueKind, pending: &[Pending]) -> CommandList {
    let mut encoder = device.encoder_labeled(kind, "euc_rhi.staging.uploads");
    let images: Vec<vk::ImageMemoryBarrier2> = pending
        .iter()
        .filter_map(|p| match *p {
            Pending::Init { image, range } => Some(
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(range),
            ),
            _ => None,
        })
        .collect();
    encoder.full_barrier(&images);
    let Some(cmd) = encoder.entry.as_ref().map(|e| e.buffer) else {
        return encoder.finish();
    };
    let raw = &device.shared.raw;
    for p in pending {
        match *p {
            Pending::Buffer {
                src,
                src_offset,
                dst,
                dst_offset,
                size,
            } => {
                let region = [vk::BufferCopy {
                    src_offset,
                    dst_offset,
                    size,
                }];
                // SAFETY: the buffer is recording and only this encoder has it; `src` is a live
                // staging chunk with `TRANSFER_SRC` holding the range (the ring placed it, and
                // keeps the chunk until this submit completes); `dst` is live with
                // `TRANSFER_DST` (every buffer has it) and the range was checked by the upload
                // call; a destroyed destination outlives this submit (resources.rs waits one more
                // serial for pending destinations). VUID-vkCmdCopyBuffer-srcOffset-00113 and
                // -dstOffset-00114, -size-00115 and -00116.
                unsafe { raw.cmd_copy_buffer(cmd, src, dst, &region) };
            }
            Pending::Image { src, copy, dst } => {
                // SAFETY: as above for the chunk; `dst` is a live image with `TRANSFER_DST` (the
                // upload checked `COPY_DST`) in `GENERAL` (moved there by an earlier pending list,
                // or by this one's barrier above), and the copy's region was checked to lie in
                // the mip and to be whole blocks (`check_texture_upload`, `image_copy`), with a
                // row length of whole blocks at an offset aligned to 512.
                unsafe {
                    raw.cmd_copy_buffer_to_image(cmd, src, dst, vk::ImageLayout::GENERAL, &[copy])
                };
            }
            Pending::Init { .. } => {}
        }
        encoder.stats.copies += u32::from(!matches!(p, Pending::Init { .. }));
    }
    encoder.last = Last::Copy;
    encoder.finish()
}

impl CommandEncoder {
    /// Whether this list may copy to or from a texture (logged when not). A new image's move to
    /// `GENERAL` rides the graphics family's submits, and RHI-11 is what orders another family
    /// after it and hands images over, so until then only the graphics family copies textures.
    fn may_copy_textures(&mut self, what: &str) -> bool {
        let shared = &self.device.shared;
        if shared.on_graphics_family(shared.plan.for_kind(self.queue())) {
            return true;
        }
        let message = format!(
            "{what} on {:?}, whose queue family cannot use textures yet; copy on the graphics queue",
            self.queue()
        );
        self.report(ValidationKind::Unsupported, message);
        false
    }

    /// The command buffer for a copy, after the barrier that orders it against what came
    /// before; `None` on a lost device.
    fn begin_copy(&mut self) -> Option<vk::CommandBuffer> {
        if self.last != Last::Barrier {
            self.full_barrier(&[]);
        }
        let cmd = self.entry.as_ref()?.buffer;
        self.last = Last::Copy;
        self.stats.copies += 1;
        Some(cmd)
    }

    /// What is wrong with a buffer range, as `euc_rhi` checks it.
    fn range_problem(
        what: &str,
        size: u64,
        usage: BufferUsage,
        offset: u64,
        len: u64,
        need: BufferUsage,
    ) -> Option<String> {
        if !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
            Some(format!(
                "{what}: offset {offset} and size {len} must be multiples of 4"
            ))
        } else if offset.checked_add(len).is_none_or(|end| end > size) {
            Some(format!(
                "{what}: {offset}..{} is outside the buffer ({size} bytes)",
                offset.saturating_add(len)
            ))
        } else if !usage.contains(need) {
            Some(format!("{what}: the buffer lacks {need:?}"))
        } else {
            None
        }
    }

    /// Copies `size` bytes between buffers. Offsets and size must be multiples of 4, the ranges
    /// inside `src` (`COPY_SRC`) and `dst` (`COPY_DST`), and the buffers different; a bad copy
    /// is logged as `EncoderState` and skipped.
    pub fn copy_buffer(
        &mut self,
        src: Buffer,
        src_offset: u64,
        dst: Buffer,
        dst_offset: u64,
        size: u64,
    ) {
        if size == 0 {
            return;
        }
        self.use_buffer(src);
        self.use_buffer(dst);
        let (Some(from), Some(to)) = (self.device.buffer_info(src), self.device.buffer_info(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_buffer on a destroyed buffer".into(),
            );
            return;
        };
        let problem = Self::range_problem(
            "copy_buffer source",
            from.size,
            from.usage,
            src_offset,
            size,
            BufferUsage::COPY_SRC,
        )
        .or_else(|| {
            Self::range_problem(
                "copy_buffer destination",
                to.size,
                to.usage,
                dst_offset,
                size,
                BufferUsage::COPY_DST,
            )
        })
        .or_else(|| {
            (src == dst)
                .then(|| "copy_buffer source and destination must be different buffers".into())
        });
        if let Some(message) = problem {
            self.report(ValidationKind::EncoderState, message);
            return;
        }
        let Some(cmd) = self.begin_copy() else { return };
        let region = [vk::BufferCopy {
            src_offset,
            dst_offset,
            size,
        }];
        // SAFETY: the buffer is recording and only this encoder has it; both buffers are live
        // (a destroyed one is freed only after the submit that uses it completes), distinct, and
        // made with both transfer usages, and both ranges lie inside them (checked above:
        // VUID-vkCmdCopyBuffer-srcOffset-00113, -dstOffset-00114, -size-00115, -00116).
        unsafe {
            self.device
                .shared
                .raw
                .cmd_copy_buffer(cmd, from.raw, to.raw, &region)
        };
    }

    /// Copies buffer rows into a texture region. `layout.bytes_per_row` must be a multiple of
    /// 256 holding a row of the region, `layout.offset` a multiple of 4 and of the format's
    /// block size, the bytes inside a `COPY_SRC` buffer, and the region an upload could write;
    /// a bad copy is logged and skipped.
    pub fn copy_buffer_to_texture(
        &mut self,
        src: Buffer,
        layout: &BufferTextureLayout,
        dst: Texture,
        region: &TextureRegion,
    ) {
        if !self.may_copy_textures("copy_buffer_to_texture") {
            return;
        }
        self.use_buffer(src);
        self.use_texture(dst);
        let (Some(from), Some((image, desc))) =
            (self.device.buffer_info(src), self.device.texture_info(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_buffer_to_texture on a destroyed resource".into(),
            );
            return;
        };
        let (bw, bh, block) = desc.format.block_size();
        let row = region.extent[0].div_ceil(bw).saturating_mul(block);
        let rows = region.extent[1].div_ceil(bh);
        let depth = u64::from(region.extent[2].max(1));
        let pitch = u64::from(layout.bytes_per_row);
        let image_rows = layout.rows_per_image.max(rows);
        let end = pitch
            .checked_mul(u64::from(image_rows))
            .and_then(|image| image.checked_mul(depth - 1))
            .and_then(|n| n.checked_add(pitch * u64::from(rows.saturating_sub(1))))
            .and_then(|n| n.checked_add(u64::from(row)))
            .and_then(|n| n.checked_add(layout.offset));
        let problem = if let Err(err) = check_texture_upload(&desc, region) {
            Some(format!("copy_buffer_to_texture: {err}"))
        } else if !layout.bytes_per_row.is_multiple_of(256) || layout.bytes_per_row < row {
            Some(format!(
                "copy_buffer_to_texture: {} bytes per row is not a multiple of 256 holding {row}",
                layout.bytes_per_row
            ))
        } else if !layout.offset.is_multiple_of(4)
            || !layout.offset.is_multiple_of(u64::from(block))
        {
            Some(format!(
                "copy_buffer_to_texture: offset {} is not a multiple of 4 and {block}",
                layout.offset
            ))
        } else if end.is_none_or(|end| end > from.size) {
            Some(format!(
                "copy_buffer_to_texture: the rows overrun the {}-byte source",
                from.size
            ))
        } else if !from.usage.contains(BufferUsage::COPY_SRC) {
            Some("copy_buffer_to_texture: the source lacks COPY_SRC".into())
        } else {
            None
        };
        if let Some(message) = problem {
            self.report(ValidationKind::EncoderState, message);
            return;
        }
        let copy = image_copy(
            &desc,
            region,
            layout.offset,
            layout.bytes_per_row,
            image_rows,
        );
        let Some(cmd) = self.begin_copy() else { return };
        // SAFETY: the buffer is recording; the source is live with `TRANSFER_SRC` and holds
        // every row read (checked above); the image is live, has `TRANSFER_DST` (`COPY_DST`
        // checked), is single-sampled and in `GENERAL` (moved there by a submit
        // on the graphics family, the only one this list can run on, no later than its own), and the region lies in its mip in whole blocks (`check_texture_upload`), with a
        // row length of whole blocks and an offset aligned to the block size
        // (VUID-vkCmdCopyBufferToImage-bufferOffset-01558, -pRegions-06218 and -06219).
        unsafe {
            self.device.shared.raw.cmd_copy_buffer_to_image(
                cmd,
                from.raw,
                image,
                vk::ImageLayout::GENERAL,
                &[copy],
            )
        };
    }

    /// Zeroes `size` bytes (to the end with `None`). Offset and size must be multiples of 4 and
    /// inside a `COPY_DST` buffer; a bad clear is logged as `EncoderState` and skipped.
    pub fn clear_buffer(&mut self, buffer: Buffer, offset: u64, size: Option<u64>) {
        self.use_buffer(buffer);
        let Some(info) = self.device.buffer_info(buffer) else {
            self.report(
                ValidationKind::InvalidHandle,
                "clear_buffer on a destroyed buffer".into(),
            );
            return;
        };
        if offset > info.size {
            self.report(
                ValidationKind::EncoderState,
                "clear_buffer offset is past the buffer's end".into(),
            );
            return;
        }
        let length = size.unwrap_or(info.size - offset);
        if let Some(message) = Self::range_problem(
            "clear_buffer",
            info.size,
            info.usage,
            offset,
            length,
            BufferUsage::COPY_DST,
        ) {
            self.report(ValidationKind::EncoderState, message);
            return;
        }
        if length == 0 {
            return;
        }
        let Some(cmd) = self.begin_copy() else { return };
        // SAFETY: the buffer is recording; the buffer is live with `TRANSFER_DST`, and the
        // offset and size are multiples of 4 inside it (checked above:
        // VUID-vkCmdFillBuffer-dstOffset-00024, -00025, -size-00026, -00027, -00028).
        unsafe {
            self.device
                .shared
                .raw
                .cmd_fill_buffer(cmd, info.raw, offset, length, 0)
        };
    }

    /// Writes bytes into a buffer at this point of the command stream, through a staging copy.
    /// The length and offset must be multiples of 4.
    pub fn update_buffer(&mut self, buffer: Buffer, offset: u64, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if !data.len().is_multiple_of(4) || !offset.is_multiple_of(4) {
            self.use_buffer(buffer);
            self.report(
                ValidationKind::EncoderState,
                "update_buffer offset and length must be multiples of 4".into(),
            );
            return;
        }
        if self.device.buffer_info(buffer).is_none() {
            self.use_buffer(buffer);
            self.report(
                ValidationKind::InvalidHandle,
                "update_buffer on a destroyed buffer".into(),
            );
            return;
        }
        match self.device.staging().write(data, 4) {
            Ok(slice) => self.copy_from_staging(&slice, buffer, offset),
            Err(err) => self.report(ValidationKind::Backend, format!("update_buffer: {err}")),
        }
    }

    /// The chunk behind a slice of this frame, or an error recorded.
    fn staging_source(&mut self, slice: &StagingSlice) -> Option<vk::Buffer> {
        let frame = self.device.staging().frame();
        if slice.frame() != frame {
            self.report(
                ValidationKind::InvalidHandle,
                format!(
                    "staging slice from frame {} used in frame {frame}",
                    slice.frame()
                ),
            );
            return None;
        }
        let buffer = self.device.staging().slice_buffer(slice);
        if buffer.is_none() {
            self.report(ValidationKind::InvalidHandle, "stale staging slice".into());
        }
        buffer
    }

    /// Copies `src` (its size rounded up to 4) to `dst` at `dst_offset` here in the stream.
    pub fn copy_from_staging(&mut self, src: &StagingSlice, dst: Buffer, dst_offset: u64) {
        self.use_buffer(dst);
        let Some(chunk) = self.staging_source(src) else {
            return;
        };
        let Some(to) = self.device.buffer_info(dst) else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_from_staging into a destroyed buffer".into(),
            );
            return;
        };
        let size = round_up(src.size(), 4);
        // Checked (RHI-28): an offset near `u64::MAX` is refused, not wrapped.
        if !dst_offset.is_multiple_of(4)
            || dst_offset.checked_add(size).is_none_or(|end| end > to.size)
        {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "copy_from_staging of {size} bytes at {dst_offset} into a {}-byte buffer \
                     (offset a multiple of 4)",
                    to.size
                ),
            );
            return;
        }
        self.staging_frame.get_or_insert(src.frame());
        let Some(cmd) = self.begin_copy() else { return };
        let region = [vk::BufferCopy {
            src_offset: src.offset(),
            dst_offset,
            size,
        }];
        // SAFETY: the buffer is recording; the chunk is live and holds the slice's padded bytes
        // (the ring placed them, and keeps the chunk until the frame's end is tagged and that
        // serial completes; a list from another frame is refused at submit); the destination is
        // live with `TRANSFER_DST` and the range inside it (checked above).
        unsafe {
            self.device
                .shared
                .raw
                .cmd_copy_buffer(cmd, chunk, to.raw, &region)
        };
    }

    /// Copies a texture slice into `region` of `dst` (the extents must match) here in the stream.
    pub fn copy_staging_to_texture(
        &mut self,
        src: &StagingTextureSlice,
        dst: Texture,
        region: &TextureRegion,
    ) {
        if !self.may_copy_textures("copy_staging_to_texture") {
            return;
        }
        self.use_texture(dst);
        let Some(chunk) = self.staging_source(&src.slice()) else {
            return;
        };
        let Some((image, desc)) = self.device.texture_info(dst) else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_staging_to_texture into a destroyed texture".into(),
            );
            return;
        };
        if desc.format != src.format() || region.extent != src.extent() {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "copy_staging_to_texture of {:?} {:?} into {:?} {:?} of {}",
                    src.format(),
                    src.extent(),
                    desc.format,
                    region.extent,
                    desc.label
                ),
            );
            return;
        }
        if let Err(err) = check_texture_upload(&desc, region) {
            self.report(
                ValidationKind::EncoderState,
                format!("copy_staging_to_texture: {err}"),
            );
            return;
        }
        let copy = image_copy(
            &desc,
            region,
            src.slice().offset(),
            src.bytes_per_row(),
            src.rows_per_image(),
        );
        self.staging_frame.get_or_insert(src.slice().frame());
        let Some(cmd) = self.begin_copy() else { return };
        // SAFETY: as `copy_buffer_to_texture`, with the chunk holding the slice's rows at a
        // 256-byte pitch from an offset aligned to 512 (the ring's texture slices).
        unsafe {
            self.device.shared.raw.cmd_copy_buffer_to_image(
                cmd,
                chunk,
                image,
                vk::ImageLayout::GENERAL,
                &[copy],
            )
        };
    }
}
