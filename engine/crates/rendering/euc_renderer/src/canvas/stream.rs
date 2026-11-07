//! Streaming canvas textures (REND-27), for games that draw a whole frame on the CPU.
//!
//! A streaming texture keeps one staging buffer of its full size, written in place by
//! [`Canvas2d::write_texture`] and [`Canvas2d::write_rect`]. Before each frame it uploads the
//! band of whole rows that the writes since the last frame touched. The buffer is reused, so a
//! steady stream of writes does not allocate. Unlike [`Canvas2d::add_texture`], the texture keeps no copy for a device loss:
//! a new device gets it transparent, and the next write draws into it again.

use std::sync::{Arc, Mutex};

use euc_rhi::{Format, TextureDesc, TextureRegion, TextureUsage};

use super::gpu::Gpu;
use super::{lock_canvas, Canvas2d, CanvasTexture, RenderError};

/// A streaming texture's CPU side.
pub(super) struct Stream {
    width: u32,
    height: u32,
    /// The texture's RGBA, written in place. It is what uploads read, not a device-loss copy:
    /// a new device clears it.
    staging: Vec<u8>,
    /// x, y, width and height of what the writes since the last upload cover.
    dirty: Option<[u32; 4]>,
}

impl Stream {
    /// A new device: the texture starts transparent, and nothing waits to upload.
    pub(super) fn forget(&mut self) {
        self.staging.fill(0);
        self.dirty = None;
    }
}

impl Canvas2d {
    /// Adds a `width` by `height` RGBA8 texture for writing every frame. It starts transparent
    /// and keeps no CPU copy for a device loss: after one it is transparent again until the
    /// next write.
    pub fn create_streaming_texture(
        &self,
        width: u32,
        height: u32,
    ) -> Result<CanvasTexture, String> {
        if width == 0 || height == 0 {
            return Err("a canvas texture needs a size above 0".into());
        }
        let bytes = width as usize * height as usize * 4;
        let mut s = lock_canvas(self)?;
        let id = s.next;
        s.next += 1;
        s.sizes.insert(id, (width, height));
        s.streams.insert(
            id,
            Stream {
                width,
                height,
                staging: vec![0; bytes],
                dirty: None,
            },
        );
        s.stream_creates.push(id);
        Ok(CanvasTexture(id))
    }

    /// Replaces a streaming texture's texels: `rgba` is its full size, row by row.
    pub fn write_texture(&self, texture: CanvasTexture, rgba: &[u8]) -> Result<(), String> {
        let (w, h) = self
            .texture_size(texture)
            .ok_or_else(|| format!("canvas texture {} does not exist", texture.0))?;
        self.write_rect(texture, [0, 0, w, h], rgba)
    }

    /// Writes `rgba` (`rect`'s width by height texels, row by row) into a streaming texture at
    /// `rect` (x, y, width and height in texels), leaving the rest as it was.
    pub fn write_rect(
        &self,
        texture: CanvasTexture,
        rect: [u32; 4],
        rgba: &[u8],
    ) -> Result<(), String> {
        let [x, y, w, h] = rect;
        let mut s = lock_canvas(self)?;
        let stream = s.streams.get_mut(&texture.0).ok_or_else(|| {
            format!(
                "canvas texture {} is not a streaming texture; use update_texture",
                texture.0
            )
        })?;
        let inside = x.checked_add(w).is_some_and(|r| r <= stream.width)
            && y.checked_add(h).is_some_and(|b| b <= stream.height);
        if !inside {
            return Err(format!(
                "rect {rect:?} is outside the {}x{} streaming texture {}",
                stream.width, stream.height, texture.0
            ));
        }
        let row = w as usize * 4;
        if rgba.len() != row * h as usize {
            return Err(format!(
                "a {w}x{h} write takes {} RGBA bytes, got {}",
                row * h as usize,
                rgba.len()
            ));
        }
        if w == 0 || h == 0 {
            return Ok(());
        }
        let pitch = stream.width as usize * 4;
        for (r, src) in rgba.chunks_exact(row).enumerate() {
            let start = (y as usize + r) * pitch + x as usize * 4;
            stream.staging[start..start + row].copy_from_slice(src);
        }
        stream.dirty = Some(match stream.dirty {
            None => rect,
            Some([dx, dy, dw, dh]) => {
                let (x0, y0) = (dx.min(x), dy.min(y));
                let (x1, y1) = ((dx + dw).max(x + w), (dy + dh).max(y + h));
                [x0, y0, x1 - x0, y1 - y0]
            }
        });
        Ok(())
    }
}

/// Creates the streaming textures a frame needs and uploads what was written since the last
/// one. Holds the canvas lock, then the device lock; nothing takes them the other way round.
///
/// A device call that fails leaves its work queued for the next frame: a texture that could not
/// be made stays in the create queue, and a band that could not be written stays dirty. The
/// rest of the frame's work still runs, and the first error is returned.
pub(super) fn upload(canvas: &Canvas2d, gpu: &Arc<Mutex<Gpu>>) -> Result<(), RenderError> {
    let Ok(mut s) = canvas.0.lock() else {
        return Ok(());
    };
    if s.stream_creates.is_empty() && s.streams.values().all(|t| t.dirty.is_none()) {
        return Ok(());
    }
    let Ok(mut gpu) = gpu.lock() else {
        return Ok(());
    };
    let gpu = &mut *gpu;
    let mut first_error = None;
    let shared = &mut *s;
    let streams = &shared.streams;
    shared.stream_creates.retain(|id| {
        let Some(stream) = streams.get(id) else {
            return false;
        };
        match create(gpu, *id, stream) {
            Ok(()) => false,
            Err(e) => {
                first_error.get_or_insert(e);
                true
            }
        }
    });
    for (id, stream) in shared.streams.iter_mut() {
        let Some(band) = stream.dirty else {
            continue;
        };
        let Some(&texture) = gpu.textures.get(id) else {
            // Not on the device yet (its create failed): the band waits with it.
            continue;
        };
        let [_, y, _, h] = band;
        // Whole rows of the dirty band: the staging rows are contiguous there, so the upload
        // reads one slice with no repacking.
        let pitch = stream.width * 4;
        let rows = (y * pitch) as usize..((y + h) * pitch) as usize;
        let region = TextureRegion {
            origin: [0, y, 0],
            extent: [stream.width, h, 1],
            ..TextureRegion::full(stream.width, h)
        };
        match gpu
            .device
            .write_texture(texture, &region, &stream.staging[rows], None)
        {
            Ok(()) => stream.dirty = None,
            Err(e) => {
                first_error.get_or_insert(e.into());
            }
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Makes stream `id`'s texture on the device, replacing any old one, and writes its staging
/// (transparent until a write, which uploads its own band after this).
fn create(gpu: &mut Gpu, id: u32, stream: &Stream) -> Result<(), RenderError> {
    if let Some(old) = gpu.textures.remove(&id) {
        gpu.device.destroy_texture(old);
    }
    let texture = gpu.device.create_texture(&TextureDesc::d2(
        "renderer.canvas2d.streaming",
        stream.width,
        stream.height,
        Format::Rgba8UnormSrgb,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    ))?;
    if let Err(e) = gpu.device.write_texture(
        texture,
        &TextureRegion::full(stream.width, stream.height),
        &stream.staging,
        None,
    ) {
        gpu.device.destroy_texture(texture);
        return Err(e.into());
    }
    gpu.textures.insert(id, texture);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_land_in_the_staging_and_grow_the_dirty_band() {
        let canvas = Canvas2d::default();
        let tex = canvas.create_streaming_texture(4, 3).unwrap();
        assert_eq!(canvas.texture_size(tex), Some((4, 3)));
        {
            let s = canvas.0.lock().unwrap();
            assert_eq!(s.stream_creates, [tex.0]);
            assert!(s.uploads.is_empty(), "no copy is uploaded");
            assert!(s.copies.is_empty());
        }
        canvas.write_rect(tex, [1, 0, 2, 1], &[9; 8]).unwrap();
        canvas.write_rect(tex, [0, 2, 1, 1], &[7; 4]).unwrap();
        let s = canvas.0.lock().unwrap();
        let stream = &s.streams[&tex.0];
        assert_eq!(stream.dirty, Some([0, 0, 3, 3]));
        let texel = |x: usize, y: usize| stream.staging[(y * 4 + x) * 4];
        assert_eq!(
            [texel(0, 0), texel(1, 0), texel(2, 0), texel(3, 0)],
            [0, 9, 9, 0]
        );
        assert_eq!([texel(0, 2), texel(1, 2), texel(0, 1)], [7, 0, 0]);
    }

    #[test]
    fn bad_writes_are_refused() {
        let canvas = Canvas2d::default();
        let tex = canvas.create_streaming_texture(4, 4).unwrap();
        assert!(
            canvas.write_rect(tex, [3, 0, 2, 1], &[0; 8]).is_err(),
            "past the right"
        );
        assert!(
            canvas
                .write_rect(tex, [0, u32::MAX, 1, 2], &[0; 8])
                .is_err(),
            "overflow"
        );
        assert!(
            canvas.write_rect(tex, [0, 0, 2, 2], &[0; 15]).is_err(),
            "short"
        );
        assert!(canvas.write_texture(tex, &[0; 4]).is_err());
        assert!(canvas.update_texture(tex, 4, 4, vec![0; 64]).is_err());
        let fixed = canvas.add_texture(1, 1, vec![0; 4]).unwrap();
        assert!(canvas.write_texture(fixed, &[0; 4]).is_err());
        assert!(canvas.create_streaming_texture(0, 4).is_err());
        assert_eq!(canvas.0.lock().unwrap().streams[&tex.0].dirty, None);
    }

    #[test]
    fn a_new_device_clears_streams_and_removal_forgets_them() {
        let canvas = Canvas2d::default();
        let a = canvas.create_streaming_texture(2, 2).unwrap();
        let b = canvas.create_streaming_texture(2, 2).unwrap();
        canvas.write_texture(a, &[5; 16]).unwrap();
        canvas.0.lock().unwrap().stream_creates.clear();
        canvas.reupload_all();
        {
            let s = canvas.0.lock().unwrap();
            assert_eq!(s.stream_creates, [a.0, b.0]);
            assert!(s.uploads.is_empty(), "streams are not uploaded from copies");
            assert!(s.streams[&a.0].staging.iter().all(|&v| v == 0));
            assert_eq!(s.streams[&a.0].dirty, None);
        }
        canvas.remove_texture(a);
        let s = canvas.0.lock().unwrap();
        assert_eq!(s.stream_creates, [b.0]);
        assert!(!s.streams.contains_key(&a.0));
        assert_eq!(s.removed, [a.0]);
    }
}
