//! The `Upscaler` trait (POST-06): one interface for every way of rebuilding the output image
//! from a lower render size. Post's own TAAU is built in and always available ([`TAAU`]);
//! plugins add the others ([`crate::FsrUpscaler`], and vendor SDKs once a person approves
//! their licences). Every plugin gets the same [`UpscaleInputs`], so nothing that uses post
//! depends on a vendor.
//!
//! A plugin is either **spatial** (`caps.temporal` false): post anti-aliases at the render size
//! with its own TAA first and hands the plugin that image, as FSR 1 needs; or **temporal**: post
//! skips its TAA and the plugin gets the jittered colour with depth, motion and the reactive
//! mask, and keeps its own history.
//!
//! Two more are built in for a deliberate low-resolution look, [`NEAREST`] and [`BILINEAR`]
//! (POST-35): they only enlarge. No TAA, camera jitter or sharpening runs with them, at any
//! scale, so a frame is exactly what the scene drew.

use euc_renderer::{PrepareContext, RenderError, RenderGraph, ViewId};
use euc_rhi::{Buffer, Device};

/// The built-in temporal upscaler's name: post's TAAU (`r.post.upscaler = "taau"`).
pub const TAAU: &str = "taau";
/// `r.post.upscaler`'s value that picks the best available upscaler: TAAU.
pub const AUTO: &str = "auto";

/// The built-in upscaler that repeats each render pixel as a block (POST-35).
pub const NEAREST: &str = "nearest";
/// The built-in upscaler that blends between render pixels, as an old display did (POST-35).
pub const BILINEAR: &str = "bilinear";

/// What an upscaler can do on a device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpscaleCaps {
    /// The render scale range per axis it is made for; post keeps the scale inside it.
    pub min_scale: f32,
    pub max_scale: f32,
    /// It keeps its own history and wants the jittered, un-anti-aliased colour.
    pub temporal: bool,
    /// It sharpens its output, so post's own sharpening steps back and `r.post.sharpen` is
    /// handed to it as [`UpscaleInputs::sharpness`].
    pub sharpens: bool,
    /// It reads the exposure ([`UpscaleInputs::exposure`]).
    pub needs_exposure: bool,
    /// Latency it adds beyond the render (frame generation would; upscalers so far add none).
    pub added_latency_ms: f32,
}

/// Post's TAAU's caps: 33% to 100%, temporal, no sharpening of its own.
pub const TAAU_CAPS: UpscaleCaps = UpscaleCaps {
    min_scale: 0.33,
    max_scale: 1.0,
    temporal: true,
    sharpens: false,
    needs_exposure: true,
    added_latency_ms: 0.0,
};

/// [`NEAREST`]'s and [`BILINEAR`]'s caps. They take a lower scale than the others, so a game
/// can force a small fixed picture height on a large display
/// ([`crate::PostHandle::force_render_scale`]).
pub const PLAIN_CAPS: UpscaleCaps = UpscaleCaps {
    min_scale: 0.05,
    max_scale: 1.0,
    temporal: false,
    sharpens: false,
    needs_exposure: false,
    added_latency_ms: 0.0,
};

/// What every upscaler is handed for one view. Textures are named graph resources at the render
/// size; the upscaler declares its reads on them.
#[derive(Clone, Debug)]
pub struct UpscaleInputs {
    pub view: ViewId,
    /// HDR colour at the render size: anti-aliased by post's TAA for a spatial upscaler, the
    /// jittered scene for a temporal one.
    pub color: String,
    /// Reverse-Z depth and screen-UV motion since the last frame (`GBUFFER_DEPTH`,
    /// `GBUFFER_MOTION`), when the view has them.
    pub depth: Option<String>,
    pub motion: Option<String>,
    /// Where history should count less (particles, animated textures), when bound.
    pub reactive: Option<String>,
    /// Post's exposure state: the second `f32` is the multiplier that maps scene radiance to
    /// the exposed image, for this frame, computed from the render-size image. Read it as a
    /// storage buffer; [`Self::exposure_name`] is the graph buffer to declare the read on.
    pub exposure: Buffer,
    pub exposure_name: &'static str,
    /// This frame's sub-pixel jitter, in render pixels (+x right, +y down).
    pub jitter_px: [f32; 2],
    /// History must not be used this frame (a cut, a teleport, a resize).
    pub camera_cut: bool,
    pub render_size: [u32; 2],
    pub output_size: [u32; 2],
    /// `r.post.sharpen`, 0 to 1, for an upscaler that sharpens.
    pub sharpness: f32,
}

/// An upscaler plugin. Post asks [`Upscaler::caps`] once when it is registered on a device,
/// then calls [`Upscaler::add_passes`] for each view it upscales.
pub trait Upscaler: Send {
    /// Unique, lower case; the value of `r.post.upscaler` that selects it.
    fn name(&self) -> &'static str;
    /// What it can do on `device`, or `None` when it cannot run there.
    fn caps(&self, device: &Device) -> Option<UpscaleCaps>;
    /// Jitter phases at a render ratio (render over output per axis) for a temporal upscaler;
    /// `base` is post's phase count at native resolution. A spatial upscaler leaves it.
    fn jitter_phases(&self, base: u32, _ratio: f32) -> u32 {
        base
    }
    /// Once, when post is added to a renderer: pipelines and lasting resources.
    fn register(&mut self, _ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        Ok(())
    }
    /// Adds the passes that write `output`, a graph texture post created at the output size
    /// (`Rgba16Float`, linear HDR at scene radiance).
    fn add_passes(
        &mut self,
        device: &Device,
        graph: &mut RenderGraph,
        inputs: &UpscaleInputs,
        output: &str,
    );
    /// Drops any history, for every view or one.
    fn reset_history(&mut self, _view: Option<ViewId>) {}
    /// Destroys what it keeps for a view the renderer no longer draws
    /// ([`euc_renderer::RenderFeature::forget_view`], REND-46).
    fn forget_view(&mut self, _device: &Device, _view: ViewId) {}
    /// Destroys everything it made: the renderer is being dropped
    /// ([`euc_renderer::RenderFeature::destroy`], REND-55). Called after
    /// [`Self::forget_view`] for each view post still knew.
    fn destroy(&mut self, _device: &Device) {}
}

/// One upscaler as post lists it (`post.list_upscalers`).
#[derive(Clone, Debug, PartialEq)]
pub struct UpscalerInfo {
    pub name: &'static str,
    /// Registered and able to run on this device.
    pub available: bool,
    pub caps: Option<UpscaleCaps>,
}

/// Which upscaler `wanted` (a value of `r.post.upscaler`) gives among `available` plugins:
/// `None` for a built-in one ([`plain`]'s, or post's TAAU: `auto`, `taau`, or a name that is
/// not registered or cannot run here, which falls back), else the plugin's index.
pub fn select(wanted: &str, available: &[(&'static str, Option<UpscaleCaps>)]) -> Option<usize> {
    if wanted == AUTO || wanted == TAAU || plain(wanted).is_some() {
        return None;
    }
    available
        .iter()
        .position(|(name, caps)| *name == wanted && caps.is_some())
}

/// The built-in upscaler that only enlarges that `wanted` names, if it names one. The names
/// are post's own, whatever plugins are registered.
pub fn plain(wanted: &str) -> Option<&'static str> {
    [NEAREST, BILINEAR].into_iter().find(|name| *name == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FSR_CAPS: UpscaleCaps = UpscaleCaps {
        min_scale: 0.5,
        max_scale: 1.0,
        temporal: false,
        sharpens: true,
        needs_exposure: true,
        added_latency_ms: 0.0,
    };

    #[test]
    fn selection_falls_back_to_taau() {
        let plugins = [("fsr", Some(FSR_CAPS)), ("dlss", None)];
        assert_eq!(select("fsr", &plugins), Some(0));
        assert_eq!(select("auto", &plugins), None, "auto is TAAU");
        assert_eq!(select("taau", &plugins), None);
        assert_eq!(
            select("dlss", &plugins),
            None,
            "registered but not on this device"
        );
        assert_eq!(select("xess", &plugins), None, "not registered");
        assert_eq!(select("FSR", &plugins), None, "names are exact");
    }

    #[test]
    fn the_plain_upscalers_are_built_in() {
        assert_eq!(plain("nearest"), Some(NEAREST));
        assert_eq!(plain("bilinear"), Some(BILINEAR));
        for other in [AUTO, TAAU, "fsr", "Nearest", ""] {
            assert_eq!(plain(other), None, "{other}");
        }
        // A plugin cannot take a built-in name.
        assert_eq!(select("nearest", &[("nearest", Some(FSR_CAPS))]), None);
    }
}
