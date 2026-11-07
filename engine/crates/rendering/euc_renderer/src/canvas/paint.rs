//! Painted canvas textures: canvas textures a peer fills on the GPU each frame (ISO-07c).
//!
//! A painted texture is an ordinary canvas texture to the quads, ink stamps and emissive
//! masks that use it, but nothing uploads it from the CPU. Each frame the canvas draws, its
//! first pass ([`Canvas2dFeature::PAINT`]) hands every painter the frame's command encoder and
//! its texture, before the ink, light and quad passes, so what a painter records there is what
//! this frame's quads sample. The renderer knows nothing of what a painter draws.

use std::sync::{Arc, Mutex};

use euc_rhi::{CommandEncoder, Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};

use super::gpu::Gpu;
use super::{lock_canvas, Canvas2d, Canvas2dFeature, CanvasTexture, RenderError};

/// The format of a painted texture: RGBA8 with sRGB colours, as every canvas texture is. A
/// copy may come from a plain [`Format::Rgba8Unorm`] texture, which keeps the bytes.
pub const PAINTED_FORMAT: Format = Format::Rgba8UnormSrgb;

/// What a painter records with, once a frame.
pub struct CanvasPaint<'a> {
    /// The frame's encoder, outside any render pass. Work recorded here runs before the
    /// canvas's quads in the same submit.
    pub encoder: &'a mut CommandEncoder,
    /// The device the canvas draws on.
    pub device: &'a Device,
    /// The painted texture ([`PAINTED_FORMAT`]), usable as a copy destination, a colour
    /// target and, by the canvas, sampled. It keeps what the last paint left in it.
    pub target: Texture,
    pub width: u32,
    pub height: u32,
}

type Painter = Arc<Mutex<Box<dyn FnMut(&mut CanvasPaint<'_>) + Send>>>;

/// A painted texture's CPU side.
pub(super) struct Painted {
    width: u32,
    height: u32,
    painter: Painter,
}

impl Canvas2d {
    /// Adds a `width` by `height` texture that `paint` fills on the GPU each frame the canvas
    /// draws, before its quads. It starts transparent and has no CPU copy: after a device loss
    /// it is made again, transparent, and the same painter fills it.
    pub fn create_painted_texture(
        &self,
        width: u32,
        height: u32,
        paint: impl FnMut(&mut CanvasPaint<'_>) + Send + 'static,
    ) -> Result<CanvasTexture, String> {
        if width == 0 || height == 0 {
            return Err("a canvas texture needs a size above 0".into());
        }
        let mut s = lock_canvas(self)?;
        let id = s.next;
        s.next += 1;
        s.sizes.insert(id, (width, height));
        s.painted.insert(
            id,
            Painted {
                width,
                height,
                painter: Arc::new(Mutex::new(Box::new(paint))),
            },
        );
        s.paint_creates.push(id);
        Ok(CanvasTexture(id))
    }

    /// Whether `texture` is painted on the GPU.
    pub fn is_painted(&self, texture: CanvasTexture) -> bool {
        self.0
            .lock()
            .is_ok_and(|s| s.painted.contains_key(&texture.0))
    }
}

/// Makes the painted textures that are not on the device yet. A texture the device refuses
/// stays queued for the next frame; the first error is returned.
pub(super) fn create(canvas: &Canvas2d, gpu: &Arc<Mutex<Gpu>>) -> Result<(), RenderError> {
    let Ok(mut s) = canvas.0.lock() else {
        return Ok(());
    };
    if s.paint_creates.is_empty() {
        return Ok(());
    }
    let Ok(mut gpu) = gpu.lock() else {
        return Ok(());
    };
    let shared = &mut *s;
    let painted = &shared.painted;
    let mut first_error = None;
    shared.paint_creates.retain(|id| {
        let Some(p) = painted.get(id) else {
            return false;
        };
        match make(&mut gpu, *id, p) {
            Ok(()) => false,
            Err(e) => {
                first_error.get_or_insert(e);
                true
            }
        }
    });
    first_error.map_or(Ok(()), Err)
}

fn make(gpu: &mut Gpu, id: u32, p: &Painted) -> Result<(), RenderError> {
    if let Some(old) = gpu.textures.remove(&id) {
        gpu.device.destroy_texture(old);
    }
    let texture = gpu.device.create_texture(&TextureDesc::d2(
        "renderer.canvas2d.painted",
        p.width,
        p.height,
        PAINTED_FORMAT,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COLOR_TARGET,
    ))?;
    let clear = vec![0; p.width as usize * p.height as usize * 4];
    if let Err(e) = gpu.device.write_texture(
        texture,
        &TextureRegion::full(p.width, p.height),
        &clear,
        None,
    ) {
        gpu.device.destroy_texture(texture);
        return Err(e.into());
    }
    gpu.textures.insert(id, texture);
    Ok(())
}

/// The painters, by texture id in id order, for this frame's paint pass.
pub(super) fn painters(canvas: &Canvas2d) -> Vec<(u32, u32, u32, Painter)> {
    let Ok(s) = canvas.0.lock() else {
        return Vec::new();
    };
    let mut out: Vec<_> = s
        .painted
        .iter()
        .map(|(&id, p)| (id, p.width, p.height, p.painter.clone()))
        .collect();
    out.sort_unstable_by_key(|p| p.0);
    out
}

/// Adds the paint pass: first among the canvas's passes, kept though nothing in the graph reads
/// what it writes (the canvas samples its own textures, not graph resources).
pub(super) fn add_pass(
    graph: &mut crate::graph::RenderGraph,
    gpu: Arc<Mutex<Gpu>>,
    painters: Vec<(u32, u32, u32, Painter)>,
) {
    graph.add_pass(
        Canvas2dFeature::PAINT,
        super::CANVAS_POINT,
        crate::graph::PassKind::Raster,
        move |pass| {
            pass.side_effect();
            Box::new(move |ctx| {
                // The handles first, so no painter runs under the canvas's GPU lock.
                let targets: Vec<Option<Texture>> = match gpu.lock() {
                    Ok(gpu) => painters
                        .iter()
                        .map(|(id, ..)| gpu.textures.get(id).copied())
                        .collect(),
                    Err(_) => return,
                };
                for ((_, width, height, painter), target) in painters.iter().zip(targets) {
                    let (Some(target), Ok(mut painter)) = (target, painter.lock()) else {
                        continue;
                    };
                    let mut paint = CanvasPaint {
                        encoder: &mut *ctx.encoder,
                        device: ctx.device,
                        target,
                        width: *width,
                        height: *height,
                    };
                    (*painter)(&mut paint);
                }
            })
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn painted_textures_are_tracked_and_refuse_cpu_writes() {
        let canvas = Canvas2d::default();
        let tex = canvas.create_painted_texture(4, 2, |_| {}).unwrap();
        assert_eq!(canvas.texture_size(tex), Some((4, 2)));
        assert!(canvas.is_painted(tex));
        assert!(canvas.create_painted_texture(0, 2, |_| {}).is_err());
        assert!(canvas.write_texture(tex, &[0; 32]).is_err());
        assert!(canvas.update_texture(tex, 4, 2, vec![0; 32]).is_err());
        {
            let s = canvas.0.lock().unwrap();
            assert_eq!(s.paint_creates, [tex.0]);
            assert!(s.uploads.is_empty() && s.copies.is_empty());
        }
        assert_eq!(painters(&canvas).len(), 1);
        // A new device makes it again; it is never uploaded from a copy.
        canvas.0.lock().unwrap().paint_creates.clear();
        canvas.reupload_all();
        {
            let s = canvas.0.lock().unwrap();
            assert_eq!(s.paint_creates, [tex.0]);
            assert!(s.uploads.is_empty());
        }
        canvas.remove_texture(tex);
        assert!(!canvas.is_painted(tex));
        assert!(painters(&canvas).is_empty());
        let s = canvas.0.lock().unwrap();
        assert!(s.paint_creates.is_empty());
        assert_eq!(s.removed, [tex.0]);
    }
}
