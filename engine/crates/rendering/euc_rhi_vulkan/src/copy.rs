//! Copy commands on Vulkan (RHI-10c), with `euc_rhi`'s checks: `copy_buffer`,
//! `copy_buffer_to_texture`, `clear_buffer`, `update_buffer`, `copy_from_staging` and
//! `copy_staging_to_texture`; and those that need the source's texels (RHI-10d): `copy_texture`,
//! `copy_texture_to_buffer` and `read_buffer`. A bad copy is logged (`EncoderState`, or
//! `InvalidHandle` for a destroyed resource) and skipped, as on `wgpu`, so nothing invalid reaches
//! the driver.
//!
//! Each copy asks for the barrier it needs (`barriers.rs`, RHI-11a), so it is ordered against
//! everything before and after it, in its list and in earlier and later submits on its queue, as
//! `wgpu` orders it, whether or not the caller recorded barriers of its own; images are moved to
//! `TRANSFER_SRC_OPTIMAL` and `TRANSFER_DST_OPTIMAL` for it.

use std::sync::Arc;

use ash::vk;
use euc_rhi::staging_core::{check_texture_region, check_texture_upload, round_up};
use euc_rhi::{
    AccessScope, Buffer, BufferTextureLayout, BufferUsage, Format, QueueKind, RhiError,
    RhiValidationError, StagingSlice, StagingTextureSlice, Texture, TextureAspect, TextureDesc,
    TextureDimension, TextureRegion, TextureUsage, ValidationKind,
};

use crate::barriers::{Area, ImageStates, Span, Use};
use crate::command::{CommandEncoder, CommandList};
use crate::device::Device;
use crate::readback::{PendingRead, Readback};
use crate::resources::{aspects, BufferInfo};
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

/// The staging ring's pending list as a command list for `kind`: a full barrier, the copies, with
/// a barrier between those that write the same bytes, and a full barrier after them. The submit
/// cannot know what else touches the resources, so the ends are whole.
pub(crate) fn record_pending(device: &Device, kind: QueueKind, pending: &[Pending]) -> CommandList {
    let mut encoder = device.encoder_labeled(kind, "euc_rhi.staging.uploads");
    encoder.full_barrier();
    let raw = &device.shared.raw;
    for p in pending {
        match p {
            Pending::Buffer {
                src,
                src_offset,
                dst,
                dst_offset,
                size,
                host,
            } => {
                let Some(cmd) = encoder.begin_copy(&[written(*dst, *dst_offset, *size)]) else {
                    continue;
                };
                encoder.host_read |= host;
                let region = [vk::BufferCopy {
                    src_offset: *src_offset,
                    dst_offset: *dst_offset,
                    size: *size,
                }];
                // SAFETY: the buffer is recording and only this encoder has it; `src` is a live
                // staging chunk with `TRANSFER_SRC` holding the range (the ring placed it, and
                // keeps the chunk until this submit completes); `dst` is live with
                // `TRANSFER_DST` (every buffer has it) and the range was checked by the upload
                // call; a destroyed destination outlives this submit (resources.rs waits one more
                // serial for pending destinations). VUID-vkCmdCopyBuffer-srcOffset-00113 and
                // -dstOffset-00114, -size-00115 and -00116.
                unsafe { raw.cmd_copy_buffer(cmd, *src, *dst, &region) };
            }
            Pending::Image { src, copy, dst } => {
                let Some(cmd) = encoder.begin_copy(&[image_side(dst, copy, true)]) else {
                    continue;
                };
                // SAFETY: as above for the chunk; `dst` is a live image with `TRANSFER_DST` (the
                // upload checked `COPY_DST`) in `TRANSFER_DST_OPTIMAL` (`begin_copy`), and the
                // copy's region was checked to lie in the mip and to be whole blocks
                // (`check_texture_upload`, `image_copy`), with a row length of whole blocks at an
                // offset aligned to 512.
                unsafe {
                    raw.cmd_copy_buffer_to_image(
                        cmd,
                        *src,
                        dst.image,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        &[*copy],
                    )
                };
            }
        }
    }
    encoder.full_barrier();
    encoder.finish()
}

/// The readback ring's pending list as a command list for `kind`: a full barrier, the copies, and
/// a full barrier that shows them to the host.
pub(crate) fn record_reads(
    device: &Device,
    kind: QueueKind,
    pending: &[PendingRead],
) -> CommandList {
    let mut encoder = device.encoder_labeled(kind, "euc_rhi.readback");
    encoder.full_barrier();
    let raw = &device.shared.raw;
    for read in pending {
        match read {
            PendingRead::Buffer { src, copy, dst } => {
                let uses = [
                    read_from(*src, copy.src_offset, copy.size),
                    written(*dst, copy.dst_offset, copy.size),
                ];
                let Some(cmd) = encoder.begin_copy(&uses) else {
                    continue;
                };
                // SAFETY: the buffer is recording and only this encoder has it; `src` is live with
                // `TRANSFER_SRC` (every buffer has it) and the range was checked by the read call;
                // a source destroyed since waits for the submit that carries this list
                // (resources.rs); `dst` is a readback chunk with `TRANSFER_DST` holding the slice,
                // kept until this submit completes and the read is taken
                // (VUID-vkCmdCopyBuffer-srcOffset-00113, -dstOffset-00114, -size-00115, -00116).
                unsafe { raw.cmd_copy_buffer(cmd, *src, *dst, &[*copy]) };
            }
            PendingRead::Image { src, copy, dst } => {
                // The slices of a chunk never overlap, so the buffer needs no barrier.
                let Some(cmd) = encoder.begin_copy(&[image_side(src, copy, false)]) else {
                    continue;
                };
                // SAFETY: as above for the chunk; `src` is a live, single-sampled image with
                // `TRANSFER_SRC` (`TextureRead::new` checked both) in `TRANSFER_SRC_OPTIMAL`
                // (`begin_copy`); the region is one whole mip and layer, its rows whole texels at
                // an offset aligned to 256
                // (VUID-vkCmdCopyImageToBuffer-srcImage-00186, -srcImage-00188, -imageOffset-00197).
                unsafe {
                    raw.cmd_copy_image_to_buffer(
                        cmd,
                        src.image,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        *dst,
                        &[*copy],
                    )
                };
            }
        }
        encoder.host_read = true;
    }
    encoder.full_barrier();
    encoder.finish()
}

/// A copy's read of `size` bytes of a buffer.
pub(crate) fn read_from(buffer: vk::Buffer, offset: u64, size: u64) -> Use {
    Use::Buffer {
        buffer,
        span: Span::bytes(offset, size),
        access: AccessScope::COPY_SRC,
    }
}

/// A copy's write of `size` bytes of a buffer.
pub(crate) fn written(buffer: vk::Buffer, offset: u64, size: u64) -> Use {
    Use::Buffer {
        buffer,
        span: Span::bytes(offset, size),
        access: AccessScope::COPY_DST,
    }
}

/// The image side of a copy between an image and a buffer.
fn image_side(states: &Arc<ImageStates>, copy: &vk::BufferImageCopy, write: bool) -> Use {
    Use::Image {
        states: Arc::clone(states),
        area: Area::of(&copy.image_subresource),
        span: Span::texels(copy.image_offset, copy.image_extent),
        access: if write {
            AccessScope::COPY_DST
        } else {
            AccessScope::COPY_SRC
        },
    }
}

/// The extent a texture copy writes in each layer: as deep as the copy in a volume, whether from
/// slices or from an array's layers; into an array, one slice a layer.
fn copied_into(copy: &vk::ImageCopy) -> vk::Extent3D {
    let one_layer = copy.dst_subresource.layer_count == 1;
    vk::Extent3D {
        depth: if one_layer { copy.extent.depth } else { 1 },
        ..copy.extent
    }
}

/// The buffer side of one: from the copy's offset to the buffer's end, as rows have padding.
fn buffer_side(buffer: vk::Buffer, size: u64, copy: &vk::BufferImageCopy, write: bool) -> Use {
    Use::Buffer {
        buffer,
        span: Span::bytes(copy.buffer_offset, size - copy.buffer_offset),
        access: if write {
            AccessScope::COPY_DST
        } else {
            AccessScope::COPY_SRC
        },
    }
}

/// What is wrong with the rows of `layout` for a copy of `region` of a `desc` texture to or from
/// a buffer of `size` bytes. The region was checked against the texture.
fn rows_problem(
    what: &str,
    desc: &TextureDesc,
    region: &TextureRegion,
    layout: &BufferTextureLayout,
    size: u64,
) -> Option<String> {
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
    if !layout.bytes_per_row.is_multiple_of(256) || layout.bytes_per_row < row {
        Some(format!(
            "{what}: {} bytes per row is not a multiple of 256 holding {row}",
            layout.bytes_per_row
        ))
    } else if !layout.offset.is_multiple_of(4) || !layout.offset.is_multiple_of(u64::from(block)) {
        Some(format!(
            "{what}: offset {} is not a multiple of 4 and {block}",
            layout.offset
        ))
    } else if layout.bytes_per_row > i32::MAX as u32 {
        Some(format!(
            "{what}: {} bytes per row are too many",
            layout.bytes_per_row
        ))
    } else if image_rows.checked_mul(bh).is_none() {
        Some(format!(
            "{what}: {image_rows} rows to an image are too many"
        ))
    } else if end.is_none_or(|end| end > size) {
        Some(format!("{what}: the rows overrun the {size}-byte buffer"))
    } else {
        None
    }
}

/// `format` without its sRGB transfer: two formats equal under it hold the same bytes.
fn linear(format: Format) -> Format {
    match format {
        Format::Rgba8UnormSrgb => Format::Rgba8Unorm,
        Format::Bgra8UnormSrgb => Format::Bgra8Unorm,
        Format::Bc1RgbaUnormSrgb => Format::Bc1RgbaUnorm,
        Format::Bc3RgbaUnormSrgb => Format::Bc3RgbaUnorm,
        Format::Bc7RgbaUnormSrgb => Format::Bc7RgbaUnorm,
        Format::Etc2Rgb8UnormSrgb => Format::Etc2Rgb8Unorm,
        Format::Etc2Rgba8UnormSrgb => Format::Etc2Rgba8Unorm,
        other => other,
    }
}

/// A `vkCmdCopyImage` region for `copy_texture`, or what is wrong with it. `dst` gives its mip and
/// origin only: the extent is `src`'s.
fn image_to_image(
    from: &TextureDesc,
    src: &TextureRegion,
    to: &TextureDesc,
    dst: &TextureRegion,
    same: bool,
) -> Result<vk::ImageCopy, String> {
    if linear(from.format) != linear(to.format) {
        return Err(format!(
            "copy_texture from {:?} to {:?}: the formats differ by more than sRGB",
            from.format, to.format
        ));
    }
    if from.samples.max(1) != to.samples.max(1) {
        return Err("copy_texture between different sample counts".into());
    }
    if (from.dimension == TextureDimension::D1) != (to.dimension == TextureDimension::D1) {
        return Err("copy_texture between a 1D texture and one that is not".into());
    }
    if !from.usage.contains(TextureUsage::COPY_SRC) {
        return Err(format!("copy_texture: {} lacks COPY_SRC", from.label));
    }
    if !to.usage.contains(TextureUsage::COPY_DST) {
        return Err(format!("copy_texture: {} lacks COPY_DST", to.label));
    }
    // One aspect of a depth-stencil pair cannot be copied alone, as on `wgpu`.
    let partial = |aspect| match aspect {
        TextureAspect::All => false,
        TextureAspect::DepthOnly => !from.format.is_depth() || from.format.has_stencil(),
        TextureAspect::StencilOnly => true,
    };
    if partial(src.aspect) || partial(dst.aspect) {
        return Err("copy_texture must copy every aspect of the format".into());
    }
    let dst = TextureRegion {
        extent: src.extent,
        ..*dst
    };
    check_texture_region(from, src, "copy_texture from").map_err(|err| err.to_string())?;
    check_texture_region(to, &dst, "copy_texture into").map_err(|err| err.to_string())?;
    let depth = src.extent[2].max(1);
    if same && src.mip == dst.mip {
        // A 3D mip is one subresource; an array's layers are one each. `z + depth` was checked.
        let (a, b) = (src.origin[2], dst.origin[2]);
        if from.dimension == TextureDimension::D3 || (a < b + depth && b < a + depth) {
            return Err("copy_texture within one mip and layer of a texture".into());
        }
    }
    // Whole blocks, except where a compressed mip ends inside one: Vulkan counts texels up to the
    // mip's edge there, which must be the edge of both
    // (VUID-vkCmdCopyImage-srcImage-01728, -dstImage-01732 and the height's).
    let (bw, bh, _) = from.format.block_size();
    let (from_mip, to_mip) = (from.mip_extent(src.mip), to.mip_extent(dst.mip));
    let side = |axis: usize, block: u32| {
        let blocks = src.extent[axis].next_multiple_of(block);
        let left = from_mip[axis].saturating_sub(src.origin[axis]).min(blocks);
        let right = to_mip[axis].saturating_sub(dst.origin[axis]).min(blocks);
        (left == right).then_some(left)
    };
    let (Some(width), Some(height)) = (side(0, bw), side(1, bh)) else {
        return Err("copy_texture: a compressed mip's edge block copied to whole blocks".into());
    };
    let volume = |desc: &TextureDesc| desc.dimension == TextureDimension::D3;
    let end = |desc: &TextureDesc, region: &TextureRegion| {
        let (z, layer, layers) = if volume(desc) {
            (region.origin[2], 0, 1)
        } else {
            (0, region.origin[2], depth)
        };
        (
            vk::ImageSubresourceLayers {
                aspect_mask: aspects(desc.format),
                mip_level: region.mip,
                base_array_layer: layer,
                layer_count: layers,
            },
            vk::Offset3D {
                x: region.origin[0] as i32,
                y: region.origin[1] as i32,
                z: z as i32,
            },
        )
    };
    let (src_subresource, src_offset) = end(from, src);
    let (dst_subresource, dst_offset) = end(to, &dst);
    Ok(vk::ImageCopy {
        src_subresource,
        src_offset,
        dst_subresource,
        dst_offset,
        extent: vk::Extent3D {
            width,
            height,
            // Slices of a volume copy to and from as many layers of an array.
            depth: if volume(from) || volume(to) { depth } else { 1 },
        },
    })
}

impl CommandEncoder {
    /// Whether a command may write `buffer` now. Readback memory is refused, and logged, while it
    /// is read in place; otherwise the list notes the write, for its submit to ask again, and that
    /// the bytes must reach the host.
    fn writable(&mut self, buffer: Buffer, info: &BufferInfo, what: &str) -> bool {
        if !info.readback {
            return true;
        }
        let handle = buffer.raw();
        if self.device.shared.readback.reading_in_place(handle) {
            self.report(
                ValidationKind::EncoderState,
                format!(
                    "{what} writes a buffer with an in-place read outstanding; take or drop the \
                     read first"
                ),
            );
            return false;
        }
        if !self.host_writes.contains(&handle) {
            self.host_writes.push(handle);
        }
        true
    }

    /// Reports a refused read and returns it.
    pub(crate) fn refuse_read(&mut self, message: String) -> RhiError {
        self.report(ValidationKind::EncoderState, message.clone());
        RhiError::Validation(RhiValidationError::new(
            ValidationKind::EncoderState,
            message,
        ))
    }

    /// Copies `size` bytes of `buffer` from `offset` to the CPU at this point in the stream: the
    /// read sees every command recorded before it in this encoder, and every earlier submit, and
    /// nothing recorded after it. It adds no submit: the copy rides in this list, and the bytes
    /// land once the list's submit has finished (take them with [`Readback::try_take`], calling
    /// [`Device::poll`] between tries, or await the read). [`Readback::serial`] is 0 until the
    /// list is submitted; a read whose list is dropped or refused gives `RhiError::Readback`.
    /// `buffer` needs `COPY_SRC`; offset and size must be multiples of 4 inside it.
    pub fn read_buffer(
        &mut self,
        buffer: Buffer,
        offset: u64,
        size: u64,
    ) -> Result<Readback, RhiError> {
        self.device.alive()?;
        if self.in_pass() {
            return Err(
                self.refuse_read("read_buffer inside a pass; end the pass first".to_string())
            );
        }
        self.use_buffer(buffer);
        let Some(info) = self.device.buffer_info(buffer) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("read_buffer on destroyed buffer {buffer:?}"),
            );
            return Err(RhiError::InvalidHandle(buffer.raw()));
        };
        let problem = if size == 0 {
            Some("read_buffer of 0 bytes".to_string())
        } else {
            Self::range_problem(
                "read_buffer",
                info.size,
                info.usage,
                offset,
                size,
                BufferUsage::COPY_SRC,
            )
        };
        if let Some(message) = problem {
            return Err(self.refuse_read(message));
        }
        if self.entry.is_none() {
            return Err(RhiError::Device(
                "read_buffer in an encoder with no command buffer".into(),
            ));
        }
        let shared = std::sync::Arc::clone(&self.device.shared);
        let slice = shared.readback.alloc_in_stream(&shared, size)?;
        let (read, owed) = self.device.in_stream_readback(slice, size);
        // On the list before the copy is recorded, so an early return abandons it.
        self.reads.push(owed);
        let uses = [
            read_from(info.raw, offset, size),
            written(slice.buffer, slice.offset, size),
        ];
        let Some(cmd) = self.begin_copy(&uses) else {
            return Ok(read);
        };
        self.host_read = true;
        let region = [vk::BufferCopy {
            src_offset: offset,
            dst_offset: slice.offset,
            size,
        }];
        // SAFETY: the buffer is recording and only this encoder has it; the source is live and
        // pinned by this list, with `TRANSFER_SRC`, and the range lies inside it (checked above);
        // the slice lies inside its chunk, which has `TRANSFER_DST` and is kept while the list
        // owes this copy, and until the submit completes and the read is taken
        // (VUID-vkCmdCopyBuffer-srcOffset-00113, -dstOffset-00114, -size-00115, -00116).
        unsafe {
            shared
                .raw
                .cmd_copy_buffer(cmd, info.raw, slice.buffer, &region)
        };
        Ok(read)
    }

    /// Copies a region between textures of one format (sRGB or not) and sample count. The extent
    /// is `src_region`'s, both regions must lie in their mips in whole blocks, and a texture's mip
    /// and layer is not copied onto itself; a bad copy is logged and skipped.
    pub fn copy_texture(
        &mut self,
        src: Texture,
        src_region: &TextureRegion,
        dst: Texture,
        dst_region: &TextureRegion,
    ) {
        if !self.require_no_pass("copy_texture") {
            return;
        }
        if !self.may_use_textures("copy_texture") {
            return;
        }
        self.use_texture(src);
        self.use_texture(dst);
        let (Some((from, from_desc)), Some((to, to_desc))) =
            (self.device.texture_info(src), self.device.texture_info(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_texture on a destroyed texture".into(),
            );
            return;
        };
        let copy = match image_to_image(&from_desc, src_region, &to_desc, dst_region, src == dst) {
            Ok(copy) => copy,
            Err(message) => {
                self.report(ValidationKind::EncoderState, message);
                return;
            }
        };
        let uses = [
            Use::Image {
                states: Arc::clone(&from),
                area: Area::of(&copy.src_subresource),
                span: Span::texels(copy.src_offset, copy.extent),
                access: AccessScope::COPY_SRC,
            },
            Use::Image {
                states: Arc::clone(&to),
                area: Area::of(&copy.dst_subresource),
                span: Span::texels(copy.dst_offset, copied_into(&copy)),
                access: AccessScope::COPY_DST,
            },
        ];
        let Some(cmd) = self.begin_copy(&uses) else {
            return;
        };
        // SAFETY: the buffer is recording; both images are live and pinned by this list, have
        // `TRANSFER_SRC` and `TRANSFER_DST` (`COPY_SRC` and `COPY_DST` checked), are in the
        // layouts named (`begin_copy`), and are of size-compatible formats
        // (VUID-vkCmdCopyImage-srcImage-01548) and one sample count (-srcImage-00136);
        // both regions lie in their mips in whole blocks, and do not overlap
        // (`image_to_image`).
        unsafe {
            self.device.shared.raw.cmd_copy_image(
                cmd,
                from.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                to.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            )
        };
    }

    /// Copies a texture region into buffer rows, with `copy_buffer_to_texture`'s rules on
    /// `layout`: the bytes inside a `COPY_DST` buffer, the region inside a single-sampled
    /// `COPY_SRC` texture; a bad copy is logged and skipped.
    pub fn copy_texture_to_buffer(
        &mut self,
        src: Texture,
        region: &TextureRegion,
        dst: Buffer,
        layout: &BufferTextureLayout,
    ) {
        if !self.require_no_pass("copy_texture_to_buffer") {
            return;
        }
        if !self.may_use_textures("copy_texture_to_buffer") {
            return;
        }
        self.use_texture(src);
        self.use_buffer(dst);
        let (Some((states, desc)), Some(to)) =
            (self.device.texture_info(src), self.device.buffer_info(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_texture_to_buffer on a destroyed resource".into(),
            );
            return;
        };
        let what = "copy_texture_to_buffer";
        let problem = if desc.format.has_stencil() || region.aspect == TextureAspect::StencilOnly {
            Some(format!("{what} from {:?}", desc.format))
        } else if desc.samples > 1 {
            Some(format!("{what}: {} is multisampled", desc.label))
        } else if !desc.usage.contains(TextureUsage::COPY_SRC) {
            Some(format!("{what}: {} lacks COPY_SRC", desc.label))
        } else if !to.usage.contains(BufferUsage::COPY_DST) {
            Some(format!("{what}: the destination lacks COPY_DST"))
        } else if let Err(err) = check_texture_region(&desc, region, "copy_texture_to_buffer from")
        {
            Some(err.to_string())
        } else {
            rows_problem(what, &desc, region, layout, to.size)
        };
        if let Some(message) = problem {
            self.report(ValidationKind::EncoderState, message);
            return;
        }
        if !self.writable(dst, &to, what) {
            return;
        }
        let rows = region.extent[1].div_ceil(desc.format.block_size().1);
        let copy = image_copy(
            &desc,
            region,
            layout.offset,
            layout.bytes_per_row,
            layout.rows_per_image.max(rows),
        );
        let uses = [
            image_side(&states, &copy, false),
            buffer_side(to.raw, to.size, &copy, true),
        ];
        let Some(cmd) = self.begin_copy(&uses) else {
            return;
        };
        self.host_read |= to.readback;
        // SAFETY: the buffer is recording; the image is live and pinned by this list, has
        // `TRANSFER_SRC`, is single-sampled (VUID-vkCmdCopyImageToBuffer-srcImage-00188) and in
        // `TRANSFER_SRC_OPTIMAL` (`begin_copy`); the region lies in its mip in whole
        // blocks; the destination is live with `TRANSFER_DST` and holds every row written, at an
        // offset aligned to the block size, with a row length of whole blocks (all checked above:
        // VUID-vkCmdCopyImageToBuffer-pRegions-00183, -bufferOffset-01558).
        unsafe {
            self.device.shared.raw.cmd_copy_image_to_buffer(
                cmd,
                states.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                to.raw,
                &[copy],
            )
        };
    }

    pub(crate) fn on_graphics_family(&self) -> bool {
        let shared = &self.device.shared;
        shared.on_graphics_family(shared.plan.for_kind(self.queue()))
    }

    /// Whether this list may copy or move a texture (logged when not). RHI-11b is what hands
    /// images from one family to another, so until then only the graphics family uses them.
    pub(crate) fn may_use_textures(&mut self, what: &str) -> bool {
        if self.on_graphics_family() {
            return true;
        }
        let message = format!(
            "{what} on {:?}, whose queue family cannot use textures yet; use the graphics queue",
            self.queue()
        );
        self.report(ValidationKind::Unsupported, message);
        false
    }

    /// The command buffer for a copy, after the barrier `uses` need; `None` on a lost device.
    fn begin_copy(&mut self, uses: &[Use]) -> Option<vk::CommandBuffer> {
        let cmd = self.entry.as_ref()?.buffer;
        self.before_uses(uses);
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
        if !self.require_no_pass("copy_buffer") {
            return;
        }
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
        if !self.writable(dst, &to, "copy_buffer") {
            return;
        }
        let uses = [
            read_from(from.raw, src_offset, size),
            written(to.raw, dst_offset, size),
        ];
        let Some(cmd) = self.begin_copy(&uses) else {
            return;
        };
        self.host_read |= to.readback;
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
        if !self.require_no_pass("copy_buffer_to_texture") {
            return;
        }
        if !self.may_use_textures("copy_buffer_to_texture") {
            return;
        }
        self.use_buffer(src);
        self.use_texture(dst);
        let (Some(from), Some((states, desc))) =
            (self.device.buffer_info(src), self.device.texture_info(dst))
        else {
            self.report(
                ValidationKind::InvalidHandle,
                "copy_buffer_to_texture on a destroyed resource".into(),
            );
            return;
        };
        let what = "copy_buffer_to_texture";
        let problem = if let Err(err) = check_texture_upload(&desc, region) {
            Some(format!("{what}: {err}"))
        } else if !from.usage.contains(BufferUsage::COPY_SRC) {
            Some(format!("{what}: the source lacks COPY_SRC"))
        } else {
            rows_problem(what, &desc, region, layout, from.size)
        };
        if let Some(message) = problem {
            self.report(ValidationKind::EncoderState, message);
            return;
        }
        let rows = region.extent[1].div_ceil(desc.format.block_size().1);
        let copy = image_copy(
            &desc,
            region,
            layout.offset,
            layout.bytes_per_row,
            layout.rows_per_image.max(rows),
        );
        let uses = [
            buffer_side(from.raw, from.size, &copy, false),
            image_side(&states, &copy, true),
        ];
        let Some(cmd) = self.begin_copy(&uses) else {
            return;
        };
        // SAFETY: the buffer is recording; the source is live with `TRANSFER_SRC` and holds
        // every row read (checked above); the image is live, has `TRANSFER_DST` (`COPY_DST`
        // checked), is single-sampled and in `TRANSFER_DST_OPTIMAL` (`begin_copy`), and the region
        // lies in its mip in whole blocks (`check_texture_upload`), with a row length of whole blocks
        // and an offset aligned to the block size
        // (VUID-vkCmdCopyBufferToImage-bufferOffset-01558, -pRegions-06218 and -06219).
        unsafe {
            self.device.shared.raw.cmd_copy_buffer_to_image(
                cmd,
                from.raw,
                states.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            )
        };
    }

    /// Zeroes `size` bytes (to the end with `None`). Offset and size must be multiples of 4 and
    /// inside a `COPY_DST` buffer; a bad clear is logged as `EncoderState` and skipped.
    pub fn clear_buffer(&mut self, buffer: Buffer, offset: u64, size: Option<u64>) {
        if !self.require_no_pass("clear_buffer") {
            return;
        }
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
        if length == 0 || !self.writable(buffer, &info, "clear_buffer") {
            return;
        }
        let Some(cmd) = self.begin_copy(&[written(info.raw, offset, length)]) else {
            return;
        };
        self.host_read |= info.readback;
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
        if !self.require_no_pass("update_buffer") {
            return;
        }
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

    /// The chunk behind a slice of this frame, pinned by the list, or an error recorded.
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
        let Some((buffer, pin)) = self.device.staging().slice_buffer(slice) else {
            self.report(ValidationKind::InvalidHandle, "stale staging slice".into());
            return None;
        };
        self.keep_chunk(pin);
        Some(buffer)
    }

    /// Copies `src` (its size rounded up to 4) to `dst` at `dst_offset` here in the stream.
    pub fn copy_from_staging(&mut self, src: &StagingSlice, dst: Buffer, dst_offset: u64) {
        if !self.require_no_pass("copy_from_staging") {
            return;
        }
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
        if !self.writable(dst, &to, "copy_from_staging") {
            return;
        }
        self.staging_frame.get_or_insert(src.frame());
        let Some(cmd) = self.begin_copy(&[written(to.raw, dst_offset, size)]) else {
            return;
        };
        self.host_read |= to.readback;
        let region = [vk::BufferCopy {
            src_offset: src.offset(),
            dst_offset,
            size,
        }];
        // SAFETY: the buffer is recording; the chunk holds the slice's padded bytes (the ring
        // placed them) and lives as long as this encoder and its list, which pin it
        // (`keep_chunk`), then as long as the submit, whose serial or the frame's end tags it; a
        // list from another frame is refused at submit. The destination is live with
        // `TRANSFER_DST` and the range inside it (checked above).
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
        if !self.require_no_pass("copy_staging_to_texture") {
            return;
        }
        if !self.may_use_textures("copy_staging_to_texture") {
            return;
        }
        self.use_texture(dst);
        let Some(chunk) = self.staging_source(&src.slice()) else {
            return;
        };
        let Some((states, desc)) = self.device.texture_info(dst) else {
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
        let Some(cmd) = self.begin_copy(&[image_side(&states, &copy, true)]) else {
            return;
        };
        // SAFETY: as `copy_buffer_to_texture`, with the chunk holding the slice's rows at a
        // 256-byte pitch from an offset aligned to 512 (the ring's texture slices), and
        // pinned as in `copy_from_staging`.
        unsafe {
            self.device.shared.raw.cmd_copy_buffer_to_image(
                cmd,
                chunk,
                states.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            )
        };
    }
}
