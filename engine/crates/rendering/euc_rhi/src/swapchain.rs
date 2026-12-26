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
    /// `None` picks an sRGB format, or a plain one with [`Self::plain`].
    pub format: Option<Format>,
    /// With no `format`, pick an 8-bit format that stores the values written as they are,
    /// instead of an sRGB one that encodes them. What is drawn must then be encoded already, and
    /// blending mixes the encoded values, as design tools do. A surface without one gets what
    /// `false` gets; [`Swapchain::format`] says which.
    pub plain: bool,
    pub present_mode: PresentMode,
    /// Frames queued for present, 1 to 3.
    pub max_frame_latency: u8,
    /// Whether its images can be copied from, so a frame can be read back before it is shown
    /// ([`Device::read_texture_async`](crate::Device::read_texture_async), VER-40). Only when
    /// the surface allows it (a browser's WebGPU canvas does, WebGL2's does not):
    /// [`Swapchain::readable`] says whether it did.
    pub readable: bool,
}

impl SwapchainDesc {
    pub fn new(extent: [u32; 2]) -> Self {
        Self {
            extent,
            format: None,
            plain: false,
            present_mode: PresentMode::default(),
            max_frame_latency: 2,
            readable: false,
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

/// The first 8-bit format of `formats` that stores what is written as it is.
fn plain_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat as F;
    formats
        .iter()
        .copied()
        .find(|f| matches!(f, F::Bgra8Unorm | F::Rgba8Unorm) && Format::from_wgpu(*f).is_some())
}

/// The sRGB view format to draw `raw` through, when `wants_srgb`, `raw` is linear and no sRGB
/// format is among the surface's `formats` (a browser's WebGPU canvas offers only linear ones,
/// and takes their sRGB forms as view formats).
fn srgb_view(
    raw: wgpu::TextureFormat,
    wants_srgb: bool,
    formats: &[wgpu::TextureFormat],
) -> Option<wgpu::TextureFormat> {
    let srgb = raw.add_srgb_suffix();
    (wants_srgb
        && !raw.has_srgb_suffix()
        && srgb != raw
        && !formats.iter().any(|f| f.has_srgb_suffix())
        && Format::from_wgpu(srgb).is_some())
    .then_some(srgb)
}

/// Whether a surface's images can be copied from. A browser's WebGPU canvas can be configured
/// with `COPY_SRC` (the WebGPU spec's `GPUCanvasConfiguration.usage`), though `wgpu` reports
/// only `RENDER_ATTACHMENT` for it; `wgpu`'s GL surfaces, WebGL2's among them, cannot (VER-40).
fn can_copy_from(caps: &wgpu::SurfaceCapabilities, backend: crate::BackendKind) -> bool {
    caps.usages.contains(wgpu::TextureUsages::COPY_SRC) || backend == crate::BackendKind::WebGpu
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
        let wanted = match desc.format {
            Some(format) => Some(format.to_wgpu()),
            None if desc.plain => plain_format(&caps.formats),
            None => None,
        };
        let raw_format = wanted
            .filter(|f| caps.formats.contains(f))
            .or_else(|| {
                caps.formats
                    .iter()
                    .copied()
                    .find(|f| f.has_srgb_suffix() && Format::from_wgpu(*f).is_some())
            })
            .or_else(|| {
                caps.formats
                    .iter()
                    .copied()
                    .find(|f| Format::from_wgpu(*f).is_some())
            })
            .unwrap_or(caps.formats[0]);
        // A surface with no sRGB format (a browser's WebGPU canvas) is drawn through an sRGB
        // view of its linear one when no format was asked for, so it shows what an sRGB
        // surface shows (VER-40 found a WebGPU page drawn too dark).
        let view_format = srgb_view(raw_format, wanted.is_none(), &caps.formats);
        // Its views are made in this format, so a surface whose formats the RHI cannot name is
        // refused rather than labelled with one it does not have.
        let format = Format::from_wgpu(view_format.unwrap_or(raw_format)).ok_or_else(|| {
            RhiError::Surface(format!(
                "the surface offers no format the RHI can draw to ({:?})",
                caps.formats
            ))
        })?;
        let mut config = surface_config(
            &caps,
            raw_format,
            desc.present_mode.pick(&caps.present_modes),
            (desc.extent[0], desc.extent[1]),
            device.caps().max_texture_dimension_2d,
        );
        config.desired_maximum_frame_latency =
            frame_latency(desc.present_mode, desc.max_frame_latency);
        config.view_formats.extend(view_format);
        if desc.readable && can_copy_from(&caps, device.info().backend) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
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

    /// The swapchain's format as `wgpu` names it, for a `wgpu` painter's pipeline: the format
    /// of the views drawn into, which is [`Swapchain::format`].
    pub fn wgpu_format(&self) -> wgpu::TextureFormat {
        self.format.to_wgpu()
    }

    pub fn extent(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    /// Whether its images can be copied from (asked for with [`SwapchainDesc::readable`] and
    /// allowed by the surface).
    pub fn readable(&self) -> bool {
        self.config.usage.contains(wgpu::TextureUsages::COPY_SRC)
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
            if self.readable() {
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC
            } else {
                TextureUsage::COLOR_TARGET
            },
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
    fn a_surface_without_srgb_draws_through_an_srgb_view() {
        use wgpu::TextureFormat as F;
        // A WebGPU canvas: linear formats only, so the swapchain views its linear one as sRGB.
        let canvas = [F::Bgra8Unorm, F::Rgba8Unorm, F::Rgba16Float];
        assert_eq!(
            srgb_view(F::Bgra8Unorm, true, &canvas),
            Some(F::Bgra8UnormSrgb)
        );
        // A format asked for is kept, and a surface with an sRGB format uses it directly.
        assert_eq!(srgb_view(F::Bgra8Unorm, false, &canvas), None);
        assert_eq!(
            srgb_view(F::Bgra8Unorm, true, &[F::Bgra8Unorm, F::Bgra8UnormSrgb]),
            None
        );
        assert_eq!(srgb_view(F::Rgba16Float, true, &[F::Rgba16Float]), None);
    }

    #[test]
    fn a_plain_swapchain_skips_the_srgb_formats() {
        use wgpu::TextureFormat as F;
        let desktop = [F::Bgra8UnormSrgb, F::Bgra8Unorm, F::Rgba16Float];
        assert_eq!(plain_format(&desktop), Some(F::Bgra8Unorm));
        assert_eq!(plain_format(&[F::Rgba8UnormSrgb, F::Rgba16Float]), None);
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
