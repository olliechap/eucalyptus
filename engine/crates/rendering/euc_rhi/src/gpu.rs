//! The studio's window path: a swapchain clear, optional sprites, and the `egui` overlay.

use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::command::{ColorAttachment, RenderPassDesc};
use crate::sprites::{SpriteDraw, SpriteRenderer};
use crate::swapchain::{PresentMode, Swapchain, SwapchainDesc};
use crate::{ClearColor, Device, DeviceDesc, Instance, InstanceDesc, QueueKind, RhiError};

pub struct Gpu {
    device: Device,
    swapchain: Swapchain,
    renderer: egui_wgpu::Renderer,
    sprite_renderer: Option<SpriteRenderer>,
    sprites: Option<SpriteDraw>,
    frame: u64,
}

impl Gpu {
    pub fn new<W>(window: Arc<W>, size: (u32, u32)) -> Result<Self, RhiError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = Instance::new(&InstanceDesc::default())?;
        let surface = instance.create_surface(window)?;
        let adapter = instance
            .adapter_for_surface(&surface)
            .ok_or(RhiError::NoAdapter)?;
        let device = instance.create_device(
            adapter,
            &DeviceDesc {
                label: "euc_rhi.studio".into(),
                max_frames_in_flight: 2,
                ..DeviceDesc::default()
            },
        )?;
        let mut desc = SwapchainDesc::new([size.0, size.1]);
        desc.present_mode = PresentMode::Mailbox;
        let swapchain = device.create_swapchain(surface, &desc)?;
        let renderer = egui_wgpu::Renderer::new(
            device.raw(),
            swapchain.raw_format(),
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: false,
                predictable_texture_filtering: true,
            },
        );
        Ok(Self {
            device,
            swapchain,
            renderer,
            sprite_renderer: None,
            sprites: None,
            frame: 0,
        })
    }

    /// The device behind the window, for renderer features that draw into the studio.
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Optional sprite list drawn after the clear and before the studio overlay.
    /// `None` leaves the frame as a clear plus egui, which is what the studio uses.
    pub fn set_sprites(&mut self, draw: Option<SpriteDraw>) {
        self.sprites = draw;
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        if let Err(err) = self.swapchain.resize([size.0, size.1]) {
            eprintln!("euc_rhi: resize: {err}");
        }
    }

    pub fn size(&self) -> (u32, u32) {
        let [width, height] = self.swapchain.extent();
        (width, height)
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
                self.renderer.update_texture(
                    self.device.raw(),
                    self.device.raw_queue(),
                    *id,
                    image,
                );
            }
        }
        let primitives = ctx.tessellate(std::mem::take(&mut full_output.shapes), pixels_per_point);
        let [width, height] = self.swapchain.extent();
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point,
        };

        // Minimised, hidden, or mid-resize: skip this frame. Textures are already uploaded.
        let Some(image) = self.swapchain.acquire()? else {
            for id in &free {
                self.renderer.free_texture(id);
            }
            return Ok(());
        };
        if self.sprites.is_some()
            && self
                .sprite_renderer
                .as_ref()
                .is_none_or(|sprites| sprites.format() != self.swapchain.format())
        {
            self.sprite_renderer =
                Some(SpriteRenderer::new(&self.device, self.swapchain.format())?);
        }

        let mut encoder = self
            .device
            .encoder_labeled(QueueKind::Graphics, "euc_rhi.frame");
        let extra = self.renderer.update_buffers(
            self.device.raw(),
            self.device.raw_queue(),
            encoder.raw_mut(),
            &primitives,
            &screen,
        );
        encoder.begin_render_pass(&RenderPassDesc {
            label: "euc_rhi.clear".into(),
            color: vec![ColorAttachment::clear(image.texture(), clear.to_array())],
            ..RenderPassDesc::default()
        });
        if let (Some(sprites), Some(draw)) = (&self.sprite_renderer, &self.sprites) {
            sprites.record(&mut encoder, draw)?;
        }
        let renderer = &self.renderer;
        encoder.with_raw_render_pass(|pass| renderer.render(pass, &primitives, &screen));
        encoder.end_render_pass();
        let list = encoder.finish();
        let mut buffers = vec![list.raw];
        buffers.extend(extra);
        self.device.shared_timeline().submit_raw(buffers);
        self.swapchain.present(image);
        self.frame += 1;
        self.device.end_frame(self.frame);

        for id in &free {
            self.renderer.free_texture(id);
        }
        for error in self.device.take_validation_errors() {
            eprintln!("euc_rhi: {error}");
        }
        Ok(())
    }
}
