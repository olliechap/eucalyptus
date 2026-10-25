//! Window surfaces, swapchains and present modes.

use crate::types::{Format, TextureDesc, TextureUsage};
use crate::validation::ValidationKind;
use crate::{Device, RhiError, Texture};

/// A window surface from [`crate::Instance::create_surface`].
pub struct Surface {
    raw: wgpu::Surface<'static>,
}

impl Surface {
    pub(crate) fn new(raw: wgpu::Surface<'static>) -> Self {
        Self { raw }
    }

    pub(crate) fn raw(&self) -> &wgpu::Surface<'static> {
        &self.raw
    }
}

/// How frames reach the screen. The names follow `rhi.present_mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PresentMode {
    /// Vsync, never tears.
    Fifo,
    /// Newest frame wins at vblank, never tears.
    Mailbox,
    /// Shows at once and may tear.
    Immediate,
    /// Variable refresh. On `wgpu` this is `Mailbox` when the surface has it, else `Fifo`;
    /// the display's VRR does the rest.
    #[default]
    Vrr,
    /// Least queueing: `Mailbox` or `Fifo` with one frame of latency. Vendor providers
    /// (Reflex, Anti-Lag) wait for native backends.
    LowLatency,
}

impl PresentMode {
    /// The `rhi.present_mode` choice name.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "fifo" => PresentMode::Fifo,
            "mailbox" => PresentMode::Mailbox,
            "immediate" => PresentMode::Immediate,
            "vrr" => PresentMode::Vrr,
            "low_latency" => PresentMode::LowLatency,
            _ => return None,
        })
    }

    /// The `wgpu` mode to use given what the surface supports.
    fn pick(self, supported: &[wgpu::PresentMode]) -> wgpu::PresentMode {
        let has = |mode| supported.contains(&mode);
        let order: &[wgpu::PresentMode] = match self {
            PresentMode::Fifo => &[wgpu::PresentMode::Fifo],
            PresentMode::Mailbox | PresentMode::Vrr | PresentMode::LowLatency => {
                &[wgpu::PresentMode::Mailbox, wgpu::PresentMode::Fifo]
            }
            PresentMode::Immediate => &[
                wgpu::PresentMode::Immediate,
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Fifo,
            ],
        };
        order
            .iter()
            .copied()
            .find(|mode| has(*mode))
            .or_else(|| supported.first().copied())
            .unwrap_or(wgpu::PresentMode::Fifo)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapchainDesc {
    pub extent: [u32; 2],
    /// `None` picks an sRGB format.
    pub format: Option<Format>,
    pub present_mode: PresentMode,
    /// Frames queued for present, 1 to 3.
    pub max_frame_latency: u8,
}

impl SwapchainDesc {
    pub fn new(extent: [u32; 2]) -> Self {
        Self {
            extent,
            format: None,
            present_mode: PresentMode::default(),
            max_frame_latency: 2,
        }
    }
}

/// An acquired swapchain image. Render into [`SwapchainImage::texture`], then present it.
pub struct SwapchainImage {
    texture: Texture,
    frame: wgpu::SurfaceTexture,
}

impl SwapchainImage {
    pub fn texture(&self) -> Texture {
        self.texture
    }
}

/// Fit a swapchain size to the device limit. Each side is at least 1 and at
/// most `max_texture_dimension_2d`.
pub(crate) fn clamp_surface_extent(size: (u32, u32), max_texture_dimension_2d: u32) -> (u32, u32) {
    let max_dim = max_texture_dimension_2d.max(1);
    (size.0.clamp(1, max_dim), size.1.clamp(1, max_dim))
}

pub(crate) fn surface_config(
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

/// Images a window shows, acquired and presented one per frame.
pub struct Swapchain {
    device: Device,
    surface: Surface,
    caps: wgpu::SurfaceCapabilities,
    config: wgpu::SurfaceConfiguration,
    format: Format,
    mode: PresentMode,
    /// The frame latency asked for; low latency uses 1 whatever this is.
    latency: u8,
}

/// Frames queued for present under `mode`, given the latency asked for.
fn frame_latency(mode: PresentMode, requested: u8) -> u32 {
    u32::from(match mode {
        PresentMode::LowLatency => 1,
        _ => requested.clamp(1, 3),
    })
}

impl Swapchain {
    pub(crate) fn new(
        device: &Device,
        surface: Surface,
        desc: &SwapchainDesc,
    ) -> Result<Self, RhiError> {
        let caps = surface.raw.get_capabilities(device.raw_adapter());
        if caps.formats.is_empty() {
            return Err(RhiError::Surface(
                "the adapter cannot present to this surface".into(),
            ));
        }
        let wanted = desc.format.map(Format::to_wgpu);
        let raw_format = wanted
            .filter(|f| caps.formats.contains(f))
            .or_else(|| {
                caps.formats
                    .iter()
                    .copied()
                    .find(|f| f.is_srgb() && Format::from_wgpu(*f).is_some())
            })
            .or_else(|| {
                caps.formats
                    .iter()
                    .copied()
                    .find(|f| Format::from_wgpu(*f).is_some())
            })
            .unwrap_or(caps.formats[0]);
        let format = Format::from_wgpu(raw_format).unwrap_or(Format::Bgra8UnormSrgb);
        let mut config = surface_config(
            &caps,
            raw_format,
            desc.present_mode.pick(&caps.present_modes),
            (desc.extent[0], desc.extent[1]),
            device.caps().max_texture_dimension_2d,
        );
        config.desired_maximum_frame_latency =
            frame_latency(desc.present_mode, desc.max_frame_latency);
        surface.raw.configure(device.raw(), &config);
        Ok(Self {
            device: device.clone(),
            surface,
            caps,
            config,
            format,
            mode: desc.present_mode,
            latency: desc.max_frame_latency.clamp(1, 3),
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// The swapchain's format as `wgpu` names it, for a `wgpu` painter's pipeline.
    pub fn wgpu_format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn extent(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    pub fn present_mode(&self) -> PresentMode {
        self.mode
    }

    /// The `wgpu` mode in use after fallbacks, for reports.
    pub fn backend_present_mode(&self) -> String {
        format!("{:?}", self.config.present_mode)
    }

    /// The next image, or `None` when this frame should be skipped (minimised, hidden, timed
    /// out, or mid-resize; an outdated surface is reconfigured).
    pub fn acquire(&mut self) -> Result<Option<SwapchainImage>, RhiError> {
        self.device.alive()?;
        let frame = match self.surface.raw.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.reconfigure();
                return Ok(None);
            }
            other => return Err(RhiError::Surface(format!("swapchain: {other:?}"))),
        };
        let desc = TextureDesc::d2(
            "swapchain",
            self.config.width,
            self.config.height,
            self.format,
            TextureUsage::COLOR_TARGET,
        );
        let texture = self.device.register_external(frame.texture.clone(), desc);
        Ok(Some(SwapchainImage { texture, frame }))
    }

    /// Shows an acquired image. Submit the work that draws it first.
    pub fn present(&mut self, image: SwapchainImage) {
        self.device.forget_external(image.texture);
        self.device.raw_queue().present(image.frame);
    }

    pub fn resize(&mut self, extent: [u32; 2]) -> Result<(), RhiError> {
        let (width, height) = clamp_surface_extent(
            (extent[0], extent[1]),
            self.device.caps().max_texture_dimension_2d,
        );
        if width == self.config.width && height == self.config.height {
            return Ok(());
        }
        self.config.width = width;
        self.config.height = height;
        self.reconfigure();
        Ok(())
    }

    /// Switches mode, falling back to what the surface supports; never fails for a mode the
    /// surface lacks. Low latency also queues one frame, and leaving it restores the latency
    /// asked for.
    pub fn set_present_mode(&mut self, mode: PresentMode) -> Result<(), RhiError> {
        let picked = mode.pick(&self.caps.present_modes);
        let latency = frame_latency(mode, self.latency);
        self.mode = mode;
        if picked != self.config.present_mode
            || latency != self.config.desired_maximum_frame_latency
        {
            self.config.present_mode = picked;
            self.config.desired_maximum_frame_latency = latency;
            self.reconfigure();
        }
        Ok(())
    }

    pub fn max_frame_latency(&self) -> u8 {
        self.config.desired_maximum_frame_latency as u8
    }

    pub fn set_max_frame_latency(&mut self, frames: u8) -> Result<(), RhiError> {
        if !(1..=3).contains(&frames) {
            return Err(RhiError::Validation(crate::RhiValidationError::new(
                ValidationKind::Unsupported,
                format!("frame latency {frames}; allowed 1 to 3"),
            )));
        }
        self.latency = frames;
        self.config.desired_maximum_frame_latency = frame_latency(self.mode, frames);
        self.reconfigure();
        Ok(())
    }

    fn reconfigure(&mut self) {
        self.surface.raw.configure(self.device.raw(), &self.config);
    }
}

impl Device {
    pub fn create_swapchain(
        &self,
        surface: Surface,
        desc: &SwapchainDesc,
    ) -> Result<Swapchain, RhiError> {
        Swapchain::new(self, surface, desc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn present_modes_fall_back_to_what_the_surface_has() {
        let fifo_only = [wgpu::PresentMode::Fifo];
        assert_eq!(PresentMode::Vrr.pick(&fifo_only), wgpu::PresentMode::Fifo);
        assert_eq!(
            PresentMode::Immediate.pick(&fifo_only),
            wgpu::PresentMode::Fifo
        );
        let all = [
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
        ];
        assert_eq!(
            PresentMode::Immediate.pick(&all),
            wgpu::PresentMode::Immediate
        );
        assert_eq!(
            PresentMode::LowLatency.pick(&all),
            wgpu::PresentMode::Mailbox
        );
        assert_eq!(PresentMode::parse("vrr"), Some(PresentMode::Vrr));
        assert_eq!(PresentMode::parse("bogus"), None);
    }

    #[test]
    fn present_mode_falls_back_when_unsupported() {
        use wgpu::PresentMode as Raw;
        let all = [Raw::Fifo, Raw::Mailbox, Raw::Immediate];
        assert_eq!(PresentMode::Immediate.pick(&all), Raw::Immediate);
        assert_eq!(PresentMode::LowLatency.pick(&all), Raw::Mailbox);
        assert_eq!(PresentMode::Vrr.pick(&all), Raw::Mailbox);
        assert_eq!(PresentMode::Fifo.pick(&all), Raw::Fifo);
        // A surface with vsync only.
        let fifo = [Raw::Fifo];
        for mode in [
            PresentMode::Mailbox,
            PresentMode::Immediate,
            PresentMode::Vrr,
            PresentMode::LowLatency,
        ] {
            assert_eq!(mode.pick(&fifo), Raw::Fifo, "{mode:?}");
        }
        // Immediate prefers mailbox over vsync when it cannot tear.
        assert_eq!(
            PresentMode::Immediate.pick(&[Raw::Fifo, Raw::Mailbox]),
            Raw::Mailbox
        );
        // A surface that lists only a mode the table never names still gets that mode.
        assert_eq!(
            PresentMode::Fifo.pick(&[Raw::FifoRelaxed]),
            Raw::FifoRelaxed
        );
        assert_eq!(PresentMode::Fifo.pick(&[]), Raw::Fifo);
        assert_eq!(frame_latency(PresentMode::LowLatency, 3), 1);
        assert_eq!(frame_latency(PresentMode::Vrr, 3), 3);
        assert_eq!(frame_latency(PresentMode::Fifo, 9), 3);
    }
}
