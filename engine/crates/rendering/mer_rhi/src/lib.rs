//! Milestone 1 slice of `mer_rhi`: a `wgpu` device, a swapchain clear, and the editor overlay.
//!
//! `wgpu` is a direct dependency of this crate only. The studio builds `egui` shapes and this
//! crate draws them after the clear.

#![forbid(unsafe_code)]

use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use thiserror::Error;

mod resources;
mod sprites;

pub use resources::{GpuBuffer, GpuPipeline, GpuResources, GpuTexture};
pub use sprites::{render_offscreen as render_sprites_offscreen, SpriteDraw, SpriteVertex};

use sprites::SpriteGpu;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClearColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl ClearColor {
    /// Night fill behind the studio panels.
    pub const STUDIO_NIGHT: Self = Self {
        r: 0.047,
        g: 0.055,
        b: 0.071,
        a: 1.0,
    };

    pub fn to_wgpu(self) -> wgpu::Color {
        wgpu::Color {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

#[derive(Debug, Error)]
pub enum RhiError {
    #[error("no GPU adapter for the window")]
    NoAdapter,
    #[error("surface: {0}")]
    Surface(String),
    #[error("device: {0}")]
    Device(String),
}

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: egui_wgpu::Renderer,
    sprite_gpu: Option<SpriteGpu>,
    sprites: Option<SpriteDraw>,
}

impl Gpu {
    pub fn new<W>(window: Arc<W>, size: (u32, u32)) -> Result<Self, RhiError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window)
            .map_err(|err| RhiError::Surface(err.to_string()))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .or_else(|_| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                force_fallback_adapter: true,
                apply_limit_buckets: false,
            }))
        })
        .map_err(|_| RhiError::NoAdapter)?;

        let (device, queue) = request_device(&adapter, "mer_rhi")?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|format| format.is_srgb())
            .unwrap_or(caps.formats[0]);
        let present = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };
        let config = surface_config(
            &caps,
            format,
            present,
            size,
            device.limits().max_texture_dimension_2d,
        );
        surface.configure(&device, &config);
        let renderer = egui_wgpu::Renderer::new(
            &device,
            format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: false,
                predictable_texture_filtering: true,
            },
        );
        Ok(Self {
            surface,
            device,
            queue,
            config,
            renderer,
            sprite_gpu: None,
            sprites: None,
        })
    }

    /// Optional sprite list drawn after the clear and before the studio overlay.
    /// `None` leaves the frame as a clear plus egui, which is what the studio uses.
    pub fn set_sprites(&mut self, draw: Option<SpriteDraw>) {
        self.sprites = draw;
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        let (width, height) =
            clamp_surface_extent(size, self.device.limits().max_texture_dimension_2d);
        if width == self.config.width && height == self.config.height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Clear the swapchain, then draw an egui frame into the same target.
    pub fn render(
        &mut self,
        clear: ClearColor,
        ctx: &egui::Context,
        mut full_output: egui::FullOutput,
    ) -> Result<(), RhiError> {
        let pixels_per_point = full_output.pixels_per_point;
        let set: Vec<_> = full_output.textures_delta.set.drain().collect();
        let free: Vec<_> = full_output.textures_delta.free.drain().collect();
        for (id, images) in &set {
            for image in images {
                self.renderer
                    .update_texture(&self.device, &self.queue, *id, image);
            }
        }
        let primitives = ctx.tessellate(std::mem::take(&mut full_output.shapes), pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point,
        };

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            // Minimised, hidden, or mid-resize: skip this frame. Textures are already uploaded.
            skipped @ (wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Outdated) => {
                if matches!(skipped, wgpu::CurrentSurfaceTexture::Outdated) {
                    self.surface.configure(&self.device, &self.config);
                }
                for id in &free {
                    self.renderer.free_texture(id);
                }
                return Ok(());
            }
            other => return Err(RhiError::Surface(format!("swapchain: {other:?}"))),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mer_rhi.frame"),
            });
        if self.sprites.is_some() {
            let format = self.config.format;
            if self
                .sprite_gpu
                .as_ref()
                .is_none_or(|gpu| gpu.format() != format)
            {
                self.sprite_gpu = Some(SpriteGpu::new(&self.device, format));
            }
        }
        let sprite_gpu = self.sprite_gpu.clone();
        let sprites = self.sprites.clone();
        let extra = self.renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &primitives,
            &screen,
        );

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mer_rhi.clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear.to_wgpu()),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let (Some(gpu), Some(draw)) = (&sprite_gpu, &sprites) {
                gpu.draw(&self.device, &self.queue, &mut pass, draw);
            }
            self.renderer
                .render(&mut pass.forget_lifetime(), &primitives, &screen);
        }

        self.queue
            .submit(std::iter::once(encoder.finish()).chain(extra));
        self.queue.present(frame);

        for id in &free {
            self.renderer.free_texture(id);
        }
        Ok(())
    }
}

pub(crate) fn request_device(
    adapter: &wgpu::Adapter,
    label: &str,
) -> Result<(wgpu::Device, wgpu::Queue), RhiError> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some(label),
        required_features: wgpu::Features::empty(),
        required_limits: device_limits(&adapter.limits()),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .map_err(|err| RhiError::Device(err.to_string()))
}

/// Limits for a new device.
///
/// `Limits::downlevel_webgl2_defaults` caps `max_texture_dimension_2d` at 2048.
/// A 2560×1600 window then panics in `Surface::configure`. When the adapter
/// supports [`wgpu::Limits::default`], request those or the adapter's higher
/// values. Otherwise request the adapter's own limits.
fn device_limits(supported: &wgpu::Limits) -> wgpu::Limits {
    let defaults = wgpu::Limits::default();
    if defaults.check_limits(supported) {
        defaults.or_better_values_from(supported)
    } else {
        supported.clone()
    }
}

/// Fit a swapchain size to the device limit. Each side is at least 1 and at
/// most `max_texture_dimension_2d`.
fn clamp_surface_extent(size: (u32, u32), max_texture_dimension_2d: u32) -> (u32, u32) {
    let max_dim = max_texture_dimension_2d.max(1);
    (size.0.clamp(1, max_dim), size.1.clamp(1, max_dim))
}

fn surface_config(
    caps: &wgpu::SurfaceCapabilities,
    format: wgpu::TextureFormat,
    present: wgpu::PresentMode,
    size: (u32, u32),
    max_texture_dimension_2d: u32,
) -> wgpu::SurfaceConfiguration {
    let (width, height) = clamp_surface_extent(size, max_texture_dimension_2d);
    wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
        width,
        height,
        present_mode: present,
        alpha_mode: caps.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_clear_is_dark() {
        let color = ClearColor::STUDIO_NIGHT;
        assert!(color.r < 0.1 && color.g < 0.1 && color.b < 0.12);
        assert_eq!(color.a, 1.0);
        let wgpu_color = color.to_wgpu();
        assert_eq!(wgpu_color.a, 1.0);
    }

    #[test]
    fn surface_extent_clamps_to_the_texture_limit() {
        // The Windows studio asked for 2560×1600. Downlevel limits allow 2048.
        assert_eq!(clamp_surface_extent((2560, 1600), 2048), (2048, 1600));
        assert_eq!(clamp_surface_extent((4096, 4096), 2048), (2048, 2048));
        assert_eq!(clamp_surface_extent((2560, 1600), 8192), (2560, 1600));
        assert_eq!(clamp_surface_extent((0, 0), 2048), (1, 1));
        assert_eq!(clamp_surface_extent((3000, 0), 0), (1, 1));
    }

    #[test]
    fn device_limits_use_the_adapter_when_it_allows_the_defaults() {
        let defaults = wgpu::Limits::default();
        let chosen = device_limits(&defaults);
        assert!(chosen.check_limits(&defaults));
        assert!(chosen.max_texture_dimension_2d >= defaults.max_texture_dimension_2d);
        assert!(chosen.max_texture_dimension_2d >= 8192);
        let (width, height) = clamp_surface_extent((2560, 1600), chosen.max_texture_dimension_2d);
        assert_eq!((width, height), (2560, 1600));

        let downlevel = wgpu::Limits::downlevel_webgl2_defaults();
        assert!(!defaults.check_limits(&downlevel));
        let chosen = device_limits(&downlevel);
        assert_eq!(
            chosen.max_texture_dimension_2d,
            downlevel.max_texture_dimension_2d
        );
        assert!(chosen.check_limits(&downlevel));
        assert_eq!(
            clamp_surface_extent((2560, 1600), chosen.max_texture_dimension_2d),
            (2048, 1600)
        );
    }
}
