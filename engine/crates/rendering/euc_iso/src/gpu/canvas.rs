//! GPU frames in the canvas pass (ISO-07c): an [`IsoGpuFrame`] fills a painted canvas texture
//! each frame, so the canvas's lights, grade, ink layers and HUD text draw over it unchanged,
//! with no CPU upload.
//!
//! [`IsoGpuCanvas::draw`] draws the frame's targets on the GPU, and the canvas's paint pass
//! ([`Canvas2d::create_painted_texture`]) copies the colour target into the canvas texture in
//! the frame's own encoder, before the quads. The copy keeps the bytes: the colour target is
//! [`COLOR_FORMAT`](super::COLOR_FORMAT) and the canvas texture its sRGB twin, so the picture is what
//! [`IsoFrame::upload`](crate::IsoFrame::upload) would have streamed.

use std::sync::{Arc, Mutex};

use euc_renderer::{Canvas2d, CanvasPaint, CanvasTexture};
use euc_rhi::{RhiError, TextureRegion};

use super::{IsoGpu, IsoGpuFrame, IsoGpuReport};
use crate::frame::{Draw, Texel};
use crate::projection::IsoProjection;

struct Shared {
    gpu: Arc<IsoGpu>,
    /// `None` once removed: a paint pass already built may still run once.
    frame: Option<IsoGpuFrame>,
}

/// A canvas texture that an [`IsoGpu`] frame fills each frame, of the frame's size.
pub struct IsoGpuCanvas {
    shared: Arc<Mutex<Shared>>,
    texture: CanvasTexture,
}

impl IsoGpuCanvas {
    /// Makes a `width` by `height` frame on `gpu` and a painted texture on `canvas` that shows
    /// it. Draw it with a [`CanvasQuad`](euc_renderer::CanvasQuad) of
    /// [`IsoGpuCanvas::texture`] like any canvas texture. It is transparent until the first
    /// [`IsoGpuCanvas::draw`].
    pub fn new(
        gpu: Arc<IsoGpu>,
        canvas: &Canvas2d,
        width: u32,
        height: u32,
    ) -> Result<Self, RhiError> {
        let frame = gpu.frame(width, height)?;
        let shared = Arc::new(Mutex::new(Shared {
            gpu,
            frame: Some(frame),
        }));
        let painter = shared.clone();
        match canvas.create_painted_texture(width, height, move |p| paint(&painter, p)) {
            Ok(texture) => Ok(Self { shared, texture }),
            Err(e) => {
                if let Ok(mut s) = shared.lock()
                    && let Some(frame) = s.frame.take()
                {
                    s.gpu.destroy_frame(frame);
                }
                Err(super::invalid(&e))
            }
        }
    }

    /// The canvas texture the frame fills.
    pub fn texture(&self) -> CanvasTexture {
        self.texture
    }

    pub fn width(&self) -> u32 {
        self.size()[0]
    }

    pub fn height(&self) -> u32 {
        self.size()[1]
    }

    fn size(&self) -> [u32; 2] {
        self.shared
            .lock()
            .ok()
            .and_then(|s| s.frame.as_ref().map(|f| [f.width(), f.height()]))
            .unwrap_or([0; 2])
    }

    /// Clears the frame and draws `draws` into it on the GPU ([`IsoGpu::draw`]). The canvas
    /// shows it from the next frame it renders, until the next draw.
    pub fn draw(&self, proj: &IsoProjection, draws: &[Draw<'_>]) -> Result<IsoGpuReport, RhiError> {
        let mut s = self.lock()?;
        let Shared { gpu, frame } = &mut *s;
        match frame {
            Some(frame) => gpu.draw(frame, proj, draws),
            None => Err(super::invalid("the iso canvas was removed")),
        }
    }

    /// The frame's texels, as [`IsoGpu::read_texels`] reads them. Blocks until the GPU is done.
    pub fn read_texels(&self) -> Result<Vec<Texel>, RhiError> {
        let s = self.lock()?;
        match &s.frame {
            Some(frame) => s.gpu.read_texels(frame),
            None => Err(super::invalid("the iso canvas was removed")),
        }
    }

    /// Frees the canvas texture and the frame's targets.
    pub fn remove(self, canvas: &Canvas2d) {
        canvas.remove_texture(self.texture);
        if let Ok(mut s) = self.shared.lock()
            && let Some(frame) = s.frame.take()
        {
            s.gpu.destroy_frame(frame);
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Shared>, RhiError> {
        self.shared
            .lock()
            .map_err(|_| RhiError::Unsupported("iso canvas lock poisoned"))
    }
}

/// The painter: the colour target copied into the canvas texture, in the canvas's encoder.
fn paint(shared: &Mutex<Shared>, p: &mut CanvasPaint<'_>) {
    let Ok(s) = shared.lock() else {
        return;
    };
    let Some(frame) = &s.frame else {
        return;
    };
    // A frame from a lost device is not copied onto the new one; the texture stays as the
    // canvas made it (transparent) until the game makes its iso canvas again.
    if s.gpu.device.is_lost() || (frame.width(), frame.height()) != (p.width, p.height) {
        return;
    }
    let region = TextureRegion::full(p.width, p.height);
    p.encoder
        .copy_texture(frame.color, &region, p.target, &region);
}

#[cfg(test)]
#[path = "canvas_tests.rs"]
mod tests;
