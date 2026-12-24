//! Uploads from the CPU on Vulkan (RHI-10c), with `euc_rhi`'s calls and checks:
//! `write_buffer`, `write_buffer_with`, `write_texture`, `create_buffer_init`,
//! `create_texture_with_levels` and `flush_uploads`. Every upload goes through the staging ring,
//! except a `MemoryLocation::DeviceUpload` buffer in mapped, coherent memory (ReBAR, or unified
//! memory), which `write_buffer` writes in place when no submit still in flight uses it and no
//! staged upload into it waits for a submit; such writes count in
//! [`euc_rhi::StagingStats::direct_writes`]. Either way the bytes land before the next submit,
//! and two writes to one range land in the order they were made.

use euc_rhi::staging_core::{
    check_texture_upload, return_scratch, round_up, take_scratch, FillGuard, TexelLayout,
};
use euc_rhi::{
    Buffer, BufferDesc, RhiError, RhiValidationError, Texture, TextureAspect, TextureDesc,
    TextureDimension, TextureRegion, TextureUsage, ValidationKind,
};

use crate::copy::image_copy;
use crate::device::Device;
use crate::readback::StagedWrite;
use crate::resources::BufferInfo;
use crate::staging::StagingRing;

fn validation(message: String) -> RhiError {
    RhiError::Validation(RhiValidationError::new(
        ValidationKind::EncoderState,
        message,
    ))
}

impl Device {
    /// The upload staging ring every upload goes through.
    pub fn staging(&self) -> &StagingRing {
        &self.shared.staging
    }

    /// Submits the pending uploads alone, on the graphics queue. Returns the serial, or 0 when
    /// nothing was pending.
    pub fn flush_uploads(&self) -> u64 {
        if self.shared.staging.has_pending() {
            self.submit_with("euc_rhi.flush_uploads", |_| {})
        } else {
            0
        }
    }

    /// A buffer filled with `data`.
    pub fn create_buffer_init(&self, desc: &BufferDesc, data: &[u8]) -> Result<Buffer, RhiError> {
        let mut desc = desc.clone();
        desc.size = desc.size.max(data.len() as u64);
        let buffer = self.create_buffer(&desc)?;
        self.write_buffer(buffer, 0, data)?;
        Ok(buffer)
    }

    /// Queues an upload that lands before the next submit. Short writes are padded to 4 bytes
    /// when the buffer has room. A `DeviceUpload` buffer the CPU can write is written in place
    /// when nothing in flight uses it; otherwise the bytes go through the staging ring. If the
    /// submit that carries them is refused, on whichever thread, they are lost: that submit gives
    /// the error, the validation log says uploads were dropped, and a later read of the buffer
    /// gives its old bytes.
    pub fn write_buffer(&self, buffer: Buffer, offset: u64, data: &[u8]) -> Result<(), RhiError> {
        self.alive()?;
        if data.is_empty() {
            return Ok(());
        }
        let (info, _write) = self.checked_write(buffer, offset, data.len() as u64)?;
        if self.write_direct(buffer, &info, offset, data) {
            return Ok(());
        }
        self.shared.staging.upload_buffer::<fn(&mut [u8])>(
            (info.raw, buffer.raw(), info.readback),
            offset,
            data.len() as u64,
            Some(data),
            None,
        )
    }

    /// `write_buffer` whose bytes `fill` writes (exactly `size` long), following
    /// [`StagingRing::alloc`]'s rules.
    pub fn write_buffer_with(
        &self,
        buffer: Buffer,
        offset: u64,
        size: u64,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(), RhiError> {
        self.alive()?;
        if size == 0 {
            return Ok(());
        }
        let (info, _write) = self.checked_write(buffer, offset, size)?;
        if info.direct.is_some() {
            // The fill runs into scratch first, as the ring's do, so a fill that panics writes
            // nothing anywhere.
            let len = size as usize;
            let mut scratch = take_scratch(len);
            {
                let _guard = FillGuard::enter();
                fill(&mut scratch[..len]);
            }
            let written = self.write_direct(buffer, &info, offset, &scratch[..len]);
            let result = if written {
                Ok(())
            } else {
                self.shared.staging.upload_buffer::<fn(&mut [u8])>(
                    (info.raw, buffer.raw(), info.readback),
                    offset,
                    size,
                    Some(&scratch[..len]),
                    None,
                )
            };
            return_scratch(scratch);
            return result;
        }
        self.shared.staging.upload_buffer(
            (info.raw, buffer.raw(), info.readback),
            offset,
            size,
            None,
            Some(fill),
        )
    }

    /// `euc_rhi`'s checks on a write: a live buffer, a 4-byte aligned offset, and the write
    /// (padded to 4) inside the buffer, which is not read in place. A write into readback memory
    /// is registered until the caller has queued its copy and drops what this returns, so no read
    /// in place starts between the two (RHI-38).
    fn checked_write(
        &self,
        buffer: Buffer,
        offset: u64,
        len: u64,
    ) -> Result<(BufferInfo, Option<StagedWrite<'_>>), RhiError> {
        let info = self
            .buffer_info(buffer)
            .ok_or(RhiError::InvalidHandle(buffer.raw()))?;
        if !offset.is_multiple_of(4) {
            return Err(validation(format!(
                "write_buffer offset {offset} is not a multiple of 4"
            )));
        }
        // Checked (RHI-28): sizes near `u64::MAX` are refused, not wrapped.
        let end = len
            .checked_next_multiple_of(4)
            .and_then(|padded| offset.checked_add(padded));
        if end.is_none_or(|end| end > info.size) {
            return Err(validation(format!(
                "write_buffer of {len} bytes at {offset} overruns a {}-byte buffer",
                info.size
            )));
        }
        let write = if info.readback {
            Some(self.shared.readback.begin_staged_write(buffer.raw())?)
        } else {
            None
        };
        Ok((info, write))
    }

    /// Writes `data` (padded with zeros to 4 bytes) straight into a `DeviceUpload` buffer's
    /// mapped memory, when no submit in flight uses the buffer and no staged upload into it
    /// waits; returns whether it did.
    fn write_direct(&self, buffer: Buffer, info: &BufferInfo, offset: u64, data: &[u8]) -> bool {
        let Some(base) = info.direct else {
            return false;
        };
        let shared = &self.shared;
        // Reads the GPU first, then holds the submit lock across the check and the write, so no
        // submit that uses the buffer can start in between.
        let completed = shared.completed();
        let _submits = shared.timeline.lock_submitted();
        let last_use = self.buffer_info(buffer).map_or(u64::MAX, |b| b.last_use);
        if last_use > completed.max(shared.timeline.completed_cached())
            || shared.staging.is_pending_dst(buffer.into())
            // The submit that lost the device may have started, and noted no uses.
            || shared.timeline.lost_error().is_some()
        {
            return false;
        }
        let padded = round_up(data.len() as u64, 4) as usize;
        // SAFETY: the buffer is live (its handle resolved under the table lock, and destruction
        // frees it only after a later collect), `base` is the mapped address of its first byte
        // (memory.rs maps host-visible memory for its life), and `offset..offset + padded` lies
        // inside it (`checked_write`). No submit that has not completed uses the buffer, and none
        // can start while the submit lock is held, so the GPU reads none of these bytes while
        // they are written; the memory is host-coherent, so the next submit sees them with no
        // flush (host writes before `vkQueueSubmit2` are visible to it).
        let dst =
            unsafe { std::slice::from_raw_parts_mut(base.as_ptr().add(offset as usize), padded) };
        crate::staging::copy_in(dst, data);
        dst[data.len()..].fill(0);
        shared.staging.count_direct_write();
        true
    }

    /// Creates a texture and fills every mip from `levels`, largest first: one tightly packed
    /// slice per mip, each covering every layer (or depth slice) in order. Every size is checked
    /// before the texture is made or anything is copied; `COPY_DST` is added to the usage.
    pub fn create_texture_with_levels(
        &self,
        desc: &TextureDesc,
        levels: &[&[u8]],
    ) -> Result<Texture, RhiError> {
        let mips = u32::from(desc.mip_levels.max(1));
        if levels.len() != mips as usize {
            return Err(validation(format!(
                "texture {} has {mips} mips but {} levels were given",
                desc.label,
                levels.len()
            )));
        }
        let (bw, bh, block) = desc.format.block_size();
        let [w, h, d] = desc.extent;
        if desc.format.is_compressed() && (!w.is_multiple_of(bw) || !h.is_multiple_of(bh)) {
            return Err(validation(format!(
                "texture {} is {w}x{h}; {:?} needs a multiple of {bw}x{bh}",
                desc.label, desc.format
            )));
        }
        let slices = match desc.dimension {
            TextureDimension::D3 => None,
            TextureDimension::Cube => Some(u32::from(desc.array_layers.max(6))),
            _ => Some(u32::from(desc.array_layers.max(1))),
        };
        let mut copies = Vec::with_capacity(levels.len());
        for (mip, data) in levels.iter().enumerate() {
            let mip = mip as u32;
            let blocks_w = (w >> mip).max(1).div_ceil(bw);
            let blocks_h = (h >> mip).max(1).div_ceil(bh);
            let depth = slices.unwrap_or_else(|| (d >> mip).max(1));
            let row = blocks_w * block;
            let needed = u64::from(row) * u64::from(blocks_h) * u64::from(depth);
            if data.len() as u64 != needed {
                return Err(validation(format!(
                    "texture {} mip {mip} needs {needed} bytes ({blocks_w}x{blocks_h} blocks of \
                     {block} bytes, {depth} deep), got {}",
                    desc.label,
                    data.len()
                )));
            }
            copies.push((mip, row, blocks_w * bw, blocks_h * bh, depth));
        }
        let mut desc = desc.clone();
        desc.usage |= TextureUsage::COPY_DST;
        let texture = self.create_texture(&desc)?;
        let mut written = Ok(());
        for ((mip, row, width, height, depth), data) in copies.into_iter().zip(levels) {
            let region = TextureRegion {
                mip,
                origin: [0; 3],
                extent: [width, height, depth],
                aspect: TextureAspect::All,
            };
            written = self.upload_region(texture, &desc, &region, data, Some(row));
            if written.is_err() {
                break;
            }
        }
        match written {
            Ok(()) => Ok(texture),
            Err(err) => {
                self.destroy_texture(texture);
                Err(err)
            }
        }
    }

    /// Uploads texels into one mip region; lands before the next submit. `data` rows are tightly
    /// packed unless `bytes_per_row` says otherwise. Every check is made before anything is
    /// staged.
    pub fn write_texture(
        &self,
        texture: Texture,
        region: &TextureRegion,
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<(), RhiError> {
        let (_, desc) = self
            .texture_info(texture)
            .ok_or(RhiError::InvalidHandle(texture.raw()))?;
        let (bw, bh, block) = desc.format.block_size();
        let row = bytes_per_row.unwrap_or(region.extent[0].div_ceil(bw).saturating_mul(block));
        let rows = region.extent[1].div_ceil(bh);
        // Saturating: a size past `u64` is more than any `data` holds.
        let needed =
            (u64::from(row) * u64::from(rows)).saturating_mul(u64::from(region.extent[2].max(1)));
        if (data.len() as u64) < needed {
            return Err(validation(format!(
                "write_texture into {} needs {needed} bytes, got {}",
                desc.label,
                data.len()
            )));
        }
        check_texture_upload(&desc, region)?;
        let mut region = *region;
        region.extent[2] = region.extent[2].max(1);
        self.upload_region(texture, &desc, &region, data, bytes_per_row)
    }

    fn upload_region(
        &self,
        texture: Texture,
        desc: &TextureDesc,
        region: &TextureRegion,
        data: &[u8],
        bytes_per_row: Option<u32>,
    ) -> Result<(), RhiError> {
        let (states, _) = self
            .texture_info(texture)
            .ok_or(RhiError::InvalidHandle(texture.raw()))?;
        let layout = TexelLayout::new(desc.format, region.extent, data, bytes_per_row)?;
        let copy = image_copy(desc, region, 0, layout.pitch, layout.rows);
        self.shared
            .staging
            .upload_texture(states, texture.raw(), &layout, data, copy)
    }
}
