//! The GPU post feature: auto exposure, TAA, bloom, and the baked grade-and-tonemap LUT, per view,
//! from the lit HDR (`scene.hdr`) to the view's output.
//!
//! Pass order per view, all at [`InsertionPoint::Post`]: `post.histogram` and `post.exposure`
//! (compute) meter the lit HDR and adapt the view's exposure; `post.taa` resolves the jittered
//! image against its history; `post.bloom.down*`, `post.bloom.up*` and `post.bloom.composite`
//! blur and blend; `post.tonemap` applies exposure and the LUT and writes [`OUTPUT`]. The
//! renderer's simple tonemap is culled because this feature's write supersedes it, so add the
//! feature after the deferred path and lighting.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};

use euc_materials::{
    post_frame_bytes, post_frame_layout_desc, post_inputs_layout_desc, PostDraw, SharedRuntime,
    POST_FRAME_BYTES,
};
use euc_math::WorldPos;
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FULLSCREEN_WGSL, SCENE_WGSL, USER_FLAGS_WGSL, VIEW_WGSL};
use euc_renderer::{
    BufferRead, BufferWrite, BuildContext, GraphBufferDesc, GraphTexture, GraphTextureDesc,
    InsertionPoint, PassBuilder, PassContext, PassKind, PrepareContext, QualityTier, RenderError,
    RenderFeature, RenderGraph, ResourceUse, TextureRead, TextureWrite, UseKind, View, ViewId,
    ViewKind, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, OUTPUT,
    SCENE_HDR,
};
use euc_rhi::{
    AccessScope, BindGroup, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, BlendMode, Buffer, BufferDesc, BufferUsage, ColorTarget,
    ComputePassDesc, ComputePipelineDesc, Device, DeviceCaps, Format, FormatClass,
    GraphicsPipelineDesc, LoadOp, PipelineDesc, PipelineHandle, SampleKind, Sampler, SamplerDesc,
    SamplerKind, ShaderStages, StorageAccess, StoreOp, Texture, TextureData, TextureDesc,
    TextureDimension, TextureRegion, TextureState, TextureUsage, ViewDimension,
};

use crate::access::{FLASH_MAX_RISE, FLASH_MIN_CHANGE};
use crate::color::{ColorGrade, ColorLimit, CubeLut, Lut3d};
use crate::drs::{DrsReport, DynamicResolution, FrameCostHint, GpuFrameSample};
use crate::effects::{default_lens_dirt, DofQuality};
use crate::exposure::{ExposureMode, HISTOGRAM_BINS, HISTOGRAM_MAX_EV, HISTOGRAM_MIN_EV};
use crate::fsr::FsrUpscaler;
use crate::output::OutputMode;
use crate::shaders::{
    BLOOM_WGSL, COMMON_WGSL, COMPACT_ROUND_WGSL, COMPOSITE_WGSL, DEPTH_WGSL, DOF_WGSL,
    EXPOSURE_WGSL, HDR_FINITE_WGSL, HISTOGRAM_WGSL, LENS_WGSL, LUT_BAKE_WGSL, MARKS_WGSL,
    MOTION_BLUR_WGSL, TAA_WGSL, TONEMAP_WGSL,
};
use crate::stack::{jitter, jitter_phases, PostDebug, PostStack, MAX_POST_MATERIALS, SETTINGS};
use crate::timing::GpuTimer;
use crate::upscaler::{
    plain, select, UpscaleCaps, UpscaleInputs, Upscaler, UpscalerInfo, BILINEAR, NEAREST,
    PLAIN_CAPS, TAAU, TAAU_CAPS,
};
use crate::volume::{blend_volumes, PostOverrides, PostVolume};
use crate::PostError;

/// Per-view exposure state (storage buffer, [`EXPOSURE_BYTES`]: EV100, exposure multiplier, time,
/// valid, target EV100, metered EV100, then the flash limiter's state). Other features may read
/// the exposure multiplier at offset 4.
pub const EXPOSURE: &str = "post.exposure";
/// The size of the per-view exposure state: `ExposureState` in the shaders.
pub const EXPOSURE_BYTES: u64 = 80;
/// The luminance histogram (256 `u32` bins of EV100 from -10 to +20).
pub const HISTOGRAM: &str = "post.histogram";
/// Per-view TAA colour history. Read `"post.taa.current"` for this frame's anti-aliased HDR.
/// [`TAA_COMPACT_FORMAT`] where the device can draw to it, rounded to nearest by the shader
/// (POST-23); `Rgba16Float` where it cannot, and while
/// the history-length debug view is on, with the packed history length of [`TAA_AUX`] in its
/// alpha as well.
pub const TAA_HISTORY: &str = "post.taa";
/// [`TAA_HISTORY`]'s format where the device can draw to it: 4 bytes a texel, half of
/// `Rgba16Float` (POST-23).
pub const TAA_COMPACT_FORMAT: Format = Format::Rg11b10Ufloat;
/// The longest TAA history a pixel may keep: `TaaSettings::max_history` is clamped to 1..=127
/// and rounded down to a whole number, so the packed history length stays exact in a half
/// float (POST-22).
pub const TAA_MAX_HISTORY: f32 = 127.0;
/// Per-view TAA history beside the colour (Rg16Float, POST-23). Red is the depth TAA saw, for
/// disocclusion: the closest depth of each pixel's 3x3 as a linear view distance in metres (0
/// for the sky, held to 1e-4 m and 65504 m; POST-22). Green is the history length `n` with the
/// thin-feature lock, packed as [`taa_history_alpha`]: `n + lock / 2`, so 16 times it is the
/// integer `16 n + 8 lock`, `n` a whole number from 1 to [`TAA_MAX_HISTORY`] and the lock a
/// multiple of 1/8. `n` counts parts of a frame, [`taa_history_step`] of them to a frame
/// (POST-39). Decode it with [`taa_history_decode`]. Before POST-23 the depth was
/// `post.taa_depth` (R16Float) and the packed value rode in the colour history's alpha.
pub const TAA_AUX: &str = "post.taa_aux";
/// Per-view history of the motion TAA's thin-feature locks were set with (Rg16Float), at native
/// resolution and under render scale. The lock itself is in [`TAA_AUX`] (POST-23). Under render
/// scale it is what each pixel's surface moved of its own, less the camera's part (POST-41).
pub const TAA_LOCK: &str = "post.taa_lock";

/// How many steps of the packed history length one frame is, when the longest history is `most`
/// frames (`TaaSettings::max_history`): 7 for the default 16, and 1 above 63. Under render scale a
/// frame counts for only part of a frame, so the length is kept as finely as 127 steps allow.
pub fn taa_history_step(most: f32) -> f32 {
    (TAA_MAX_HISTORY / most.max(1.0)).floor().max(1.0)
}

/// The packed history length and lock ([`TAA_AUX`]'s green) for a history length `n` in steps
/// (a whole number, 1 to [`TAA_MAX_HISTORY`]) and a thin-feature lock (0 to 1 in steps of 1/8):
/// `n + lock / 2`, as the TAA shader packs it.
pub fn taa_history_alpha(n: f32, lock: f32) -> f32 {
    n + 0.5 * lock
}

/// The history length in steps ([`taa_history_step`]) and the thin-feature lock of a packed value ([`TAA_AUX`]'s green), as
/// the TAA shader and the history-length debug view decode it.
pub fn taa_history_decode(alpha: f32) -> (f32, f32) {
    let code = (alpha.max(0.0) * 16.0).round();
    let n = (code / 16.0).floor();
    (n, (code - 16.0 * n) / 8.0)
}
/// HDR after bloom, before exposure and grading (Rgba16Float).
pub const POST_COLOR: &str = "post.color";
/// The scene HDR upscaled bilinearly to the output size, when the view renders below it and
/// TAA does not run.
pub const UPSCALED: &str = "post.upscaled";
/// Optional mask a translucent feature may write (red 0..1): raises the current frame's TAA
/// weight where history would ghost (particles, animated textures).
pub const REACTIVE_MASK: &str = "post.reactive_mask";

/// HDR after depth of field (Rgba16Float), when it runs.
pub const DOF_COLOR: &str = "post.dof";
/// HDR after motion blur (Rgba16Float), when it runs.
pub const MOTION_BLUR_COLOR: &str = "post.mblur";
/// HDR after the lens effects (Rgba16Float), when any runs.
pub const LENS_COLOR: &str = "post.lens";

/// The HDR after post material `i` (Rgba16Float), `post.material.<i>`, when it draws.
pub const MATERIAL_COLOR: &str = "post.material";
/// The stride of one post material's block in a view's block buffer: the uniform offset
/// alignment every backend accepts.
const MATERIAL_FRAME_STRIDE: u64 = 256;

/// The grading LUT (a 3D `Rgba16Float` texture, baked on the GPU when the grade changes).
pub const GRADE_LUT: &str = "post.grade_lut";

/// The light the last step reads, under one name whatever the settings turn on or off: HDR before
/// exposure and grading. It names the last of [`LENS_COLOR`], [`POST_COLOR`] and the others that
/// this view made, or [`SCENE_HDR`]. A feature that reads it declares [`UseKind::Read`] on it.
pub const POST_LIGHT: &str = "post.light";
/// The finished picture, for a feature that changes it before it reaches the screen (POST-42):
/// exposed, graded and tonemapped, at the output's size and in its format, so what is read can be
/// written back as it is. Made only while an enabled feature declares [`UseKind::Read`] on it.
/// That feature also declares [`UseKind::Write`] on [`OUTPUT`] at [`InsertionPoint::Post`] and
/// clears what it draws into; post's own write is then left out, and the UI draws over the
/// result. In a frame where the feature adds no pass, post writes the output as ever. A view that
/// post leaves alone has no `POST_GRADED`: the feature then adds no pass. On an HDR output the
/// values are encoded for that display, as the output's own are.
pub const POST_GRADED: &str = "post.graded";
/// The game's marks beside [`POST_GRADED`], held still (POST-48). Its red, green and blue say how
/// much of each pixel is covered by things with [`euc_renderer::FLAG_USER_0`], `FLAG_USER_1` and
/// `FLAG_USER_2`, 0 to 1 (alpha is post's own); compare it with 0.5, or mix by it for a soft edge.
///
/// Temporal anti-aliasing moves the camera by part of a pixel each frame and takes that out of the
/// picture, but not out of the ids, so an edge read from them flickers. This is resolved as the
/// picture is. It is at the output's size, and made only while an enabled feature declares
/// [`UseKind::Read`] on it. A view that post leaves alone, or that draws no ids, has none.
pub const POST_MARKS: &str = "post.marks";
/// [`POST_MARKS`]' format: the three shares, and how many frames they are the mean of.
const MARKS_FORMAT: Format = Format::Rgba8Unorm;

/// [`TAA_LOCK`]'s format: the two motion components a lock was set with (POST-22).
const TAA_LOCK_FORMAT: Format = Format::Rg16Float;
/// [`TAA_AUX`]'s format: a view distance and the packed history length and lock (POST-23).
const TAA_AUX_FORMAT: Format = Format::Rg16Float;

const PARAMS_BYTES: u64 = 448;
/// Balls TAA can drop its history in at once; past it the last one grows to hold the rest.
const MAX_DROPS: usize = 8;
/// `GradeParams` in the bake shader: seven `vec4`s.
const GRADE_PARAMS_BYTES: u64 = 112;
/// Pixels a side of a motion blur tile (`TILE` in the shader).
const MOTION_TILE: u32 = 16;
/// Texels a side of the built-in lens dirt mask.
const DIRT_SIZE: u32 = 128;

/// An intermediate image post can copy out for agents and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// The lit HDR post starts from.
    PreUpscale,
    /// After TAA.
    PostUpscale,
    /// After bloom, before exposure and grading.
    PreGrade,
    /// The view's output.
    Final,
}

/// The exposure state of a view, read back from the GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExposureReadout {
    pub ev100: f32,
    /// What HDR colour is multiplied by before grading.
    pub exposure: f32,
    pub target_ev100: f32,
    pub metered_ev100: f32,
    /// The flash limiter's gain this frame (1 when it let the frame through, or when it is off).
    pub flash_gain: f32,
    /// The mean displayed luminance the flash limiter allowed this frame.
    pub flash_mean: f32,
}

/// Counters for tests and overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostStats {
    /// Views whose TAA history was reset (camera cut, teleport).
    pub history_resets: u64,
    /// Times the grading LUT was baked.
    pub lut_bakes: u64,
    /// Bloom levels of the last view built.
    pub bloom_levels: u32,
}

/// How fast the GPU runs ([`PostHandle::gpu_pace`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuPace {
    /// The frame `frame_ms` is of.
    pub frame: u64,
    /// GPU milliseconds of the whole frame.
    pub frame_ms: f32,
    /// GPU milliseconds a megapixel of post's last step (`post.tonemap`, or
    /// `post.tonemap_graded` for a feature that reads [`POST_GRADED`]), whose work depends on the
    /// size of the view's output and hardly on the quality. When the same work takes longer, the
    /// chip runs slower.
    pub fixed_ms: f32,
    /// Which work that was: another number after the output's size or something the step itself
    /// does (sharpening, a colour filter, grain, the output's encoding) changed.
    pub work: u64,
}

#[derive(Default)]
struct Shared {
    stack: PostStack,
    reset_all: bool,
    /// Balls to drop the history in next frame ([`PostHandle::drop_history`]).
    drops: Vec<(WorldPos, f32)>,
    captures: Vec<Stage>,
    /// Each captured stage's copy, and the rectangle of it the last frame drew (a render-size
    /// stage under dynamic resolution draws only part of its texture, POST-18).
    captured: HashMap<(ViewId, Stage), (Texture, [u32; 2])>,
    /// The copies behind `captured`, one a format: a stage's source can change format from one
    /// frame to the next (TAA's compact colour history, or a spatial upscaler's output, after
    /// TAA under dynamic resolution; POST-23), and each keeps its copy.
    capture_copies: HashMap<(ViewId, Stage, Format), Texture>,
    exposure: HashMap<ViewId, Buffer>,
    /// A lens dirt mask to upload before the next frame: width, height and one byte a texel.
    dirt: Option<(u32, u32, Vec<u8>)>,
    /// The post volumes views blend in by their position.
    volumes: Vec<PostVolume>,
    /// Each camera's own overrides, applied after the volumes.
    view_overrides: HashMap<ViewId, PostOverrides>,
    /// The stack each view was drawn with last frame, after volumes, overrides and rules.
    view_stacks: HashMap<ViewId, PostStack>,
    stats: PostStats,
    timer: GpuTimer,
    /// Whether the fixed pass is timed, and its newest time ([`PostHandle::gpu_pace`]).
    time_pace: bool,
    pace: Option<GpuPace>,
    /// Dynamic resolution (POST-05): updated once a frame in `prepare` while the stack has it
    /// on, and read by the render-scale hook.
    drs: DynamicResolution,
    /// What the caller said about the next frame's cost, used by the next `prepare`.
    drs_hint: FrameCostHint,
    /// Each upscaler plugin's name and what it can do on this device, in registration order.
    upscalers: Vec<(&'static str, Option<UpscaleCaps>)>,
    /// The upscaler the last camera view drawn under render scale used.
    active_upscaler: &'static str,
    /// A render scale that wins over `r.post.scale` and dynamic resolution while set
    /// ([`PostHandle::force_render_scale`]).
    forced_scale: Option<f32>,
    /// An upscaler that wins over `r.post.upscaler` while set ([`PostHandle::force_upscaler`]).
    forced_upscaler: Option<String>,
    /// A colour limit that wins over the stack's while set ([`PostHandle::force_color_limit`]).
    forced_color_limit: Option<ColorLimit>,
    /// TAA's colour history kept at Rgba16Float where the device draws to the compact format
    /// ([`PostHandle::force_full_taa_history`]).
    full_taa_history: bool,
}

impl Shared {
    /// The upscaler's name: the forced one, else `r.post.upscaler`.
    fn upscaler(&self) -> &str {
        self.forced_upscaler
            .as_deref()
            .unwrap_or(&self.stack.upscale.upscaler)
    }

    /// The stack the next frame draws: the player's, with what the game forces over it.
    fn drawn_stack(&self) -> PostStack {
        let mut stack = self.stack.clone();
        if let Some(upscaler) = &self.forced_upscaler {
            stack.upscale.upscaler.clone_from(upscaler);
        }
        if let Some(limit) = self.forced_color_limit {
            stack.color_limit = limit;
        }
        stack
    }

    /// The plugin [`Self::upscaler`] selects and its caps, or `None` for post's TAAU.
    fn selected(&self) -> Option<(usize, UpscaleCaps)> {
        select(self.upscaler(), &self.upscalers)
            .and_then(|i| self.upscalers[i].1.map(|caps| (i, caps)))
    }

    /// The caps of the selected upscaler.
    fn selected_caps(&self) -> UpscaleCaps {
        let own = if self.plain().is_some() {
            PLAIN_CAPS
        } else {
            TAAU_CAPS
        };
        self.selected().map_or(own, |(_, caps)| caps)
    }

    /// The built-in upscaler that only enlarges, when [`Self::upscaler`] names one.
    fn plain(&self) -> Option<&'static str> {
        plain(self.upscaler())
    }

    /// The scale main and editor views draw at: the forced one, dynamic resolution's while it
    /// is on, else `r.post.scale`; within what the selected upscaler takes, and at most 1.
    fn scale(&self) -> f32 {
        let scale = match self.forced_scale {
            Some(forced) => forced,
            None if self.stack.drs.enabled => self.drs.scale(),
            None => self.stack.upscale.scale,
        };
        let caps = self.selected_caps();
        if self.forced_scale == Some(1.0) {
            return 1.0;
        }
        scale
            .clamp(caps.min_scale, caps.max_scale.max(caps.min_scale))
            .min(1.0)
    }

    /// Whether dynamic resolution steers the scale: on, and no scale forced.
    fn drs_steers(&self) -> bool {
        self.stack.drs.enabled && self.forced_scale.is_none()
    }
}

/// Shared access to a [`PostFeature`] after it was added to a renderer.
#[derive(Clone, Default)]
pub struct PostHandle(Arc<Mutex<Shared>>);

impl PostHandle {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn stack(&self) -> PostStack {
        self.lock().stack.clone()
    }

    /// Replaces the stack from the next frame.
    pub fn set_stack(&self, stack: PostStack) {
        self.lock().stack = stack;
    }

    /// Changes the stack in place.
    pub fn update(&self, change: impl FnOnce(&mut PostStack)) {
        change(&mut self.lock().stack);
    }

    /// Replaces the post volumes from the next frame. Main and editor views blend them over
    /// the stack by where the camera is ([`blend_volumes`]); other views use the stack as it is.
    pub fn set_volumes(&self, volumes: Vec<PostVolume>) {
        self.lock().volumes = volumes;
    }

    pub fn volumes(&self) -> Vec<PostVolume> {
        self.lock().volumes.clone()
    }

    /// Sets or clears one view's own overrides (a cinematic camera's lens and grade), applied
    /// at full weight after the volumes and before the profile's rules.
    pub fn set_view_overrides(&self, view: ViewId, overrides: Option<PostOverrides>) {
        let mut s = self.lock();
        match overrides {
            Some(overrides) => s.view_overrides.insert(view, overrides),
            None => s.view_overrides.remove(&view),
        };
    }

    /// The stack `view` was drawn with last frame: the base stack with the volumes that
    /// reached its camera, its own overrides and the profile's rules.
    pub fn view_stack(&self, view: ViewId) -> Option<PostStack> {
        self.lock().view_stacks.get(&view).cloned()
    }

    /// Replaces the lens dirt mask (`r.post.lens_dirt`) from the next frame: `width * height`
    /// values, 0 for clean glass to 255 for the heaviest smudge. The built-in mask is
    /// [`default_lens_dirt`].
    pub fn set_lens_dirt(&self, width: u32, height: u32, mask: Vec<u8>) -> Result<(), PostError> {
        if width == 0 || height == 0 || mask.len() as u64 != u64::from(width) * u64::from(height) {
            return Err(PostError::Capture(format!(
                "a lens dirt mask of {width}x{height} needs {} bytes, not {}",
                u64::from(width) * u64::from(height),
                mask.len()
            )));
        }
        self.lock().dirt = Some((width, height, mask));
        Ok(())
    }

    /// Draws main and editor views at `scale` (a share of the output on each axis, within what
    /// the selected upscaler takes), ignoring `r.post.scale` and dynamic resolution, until it
    /// is cleared with `None`. An offscreen client forces 1 so its screenshots are drawn at
    /// full resolution whatever the player's settings and the GPU's speed. A game with a fixed
    /// picture height forces `height / output height`, which a whole-number division (a half, a
    /// third, a quarter) turns into even blocks with the `nearest` upscaler.
    pub fn force_render_scale(&self, scale: Option<f32>) {
        self.lock().forced_scale = scale.filter(|s| s.is_finite() && *s > 0.0);
    }

    /// Upscales with `name` (a value of `r.post.upscaler`, such as [`NEAREST`]), ignoring
    /// `r.post.upscaler`, until it is cleared with `None`. The player's settings never undo it, so
    /// a game whose look is a low-resolution picture sets it once, at start. A change to the stack
    /// ([`Self::update`]) is instead replaced when the client next applies the player's settings,
    /// which it does after the game starts. [`Self::stack`] still gives the player's choice.
    /// A name with no such upscaler draws with TAAU, as it does in the setting.
    pub fn force_upscaler(&self, name: Option<&str>) {
        self.lock().forced_upscaler = name.map(str::to_owned);
    }

    /// Limits the picture's colours to `limit`, ignoring `r.post.color_levels` and
    /// `r.post.color_dither`, until it is cleared with `None`: as [`Self::force_upscaler`], the
    /// player's settings never undo it. The default limit forces every colour.
    pub fn force_color_limit(&self, limit: Option<ColorLimit>) {
        self.lock().forced_color_limit = limit;
    }

    /// Keeps TAA's colour history at Rgba16Float from the next frame where the device draws to
    /// [`TAA_COMPACT_FORMAT`], so a test can compare the two formats on one device (POST-24).
    /// Switching restarts the colour history once, as the history debug view does.
    pub fn force_full_taa_history(&self, full: bool) {
        self.lock().full_taa_history = full;
    }

    /// The scale main and editor views draw at from the next frame: the forced one, dynamic
    /// resolution's current one while it is on, else `r.post.scale`.
    pub fn render_scale(&self) -> f32 {
        self.lock().scale()
    }

    /// A camera cut: next frame every view drops its TAA history and snaps exposure, and
    /// dynamic resolution ignores timings of frames drawn before it.
    pub fn reset_history(&self) {
        self.lock().reset_all = true;
    }

    /// Drops TAA's history next frame for whatever is, or was last frame, within `radius_m` of
    /// `center` (POST-44): call it with the bounds of a thing that was swapped for another in its
    /// place, so that no trace of the old one stays. For a thing that jumped, call it for the old
    /// place and for the new one. See-through things write no depth, so theirs is not found. The rest of the picture
    /// keeps its history. What is in the ball shows one frame without anti-aliasing, so do not
    /// call it every frame. At most eight balls a frame are kept apart; the eighth grows to hold any
    /// more.
    pub fn drop_history(&self, center: WorldPos, radius_m: f32) {
        if !(radius_m.is_finite() && radius_m > 0.0) {
            return;
        }
        let mut s = self.lock();
        if s.drops.len() < MAX_DROPS {
            s.drops.push((center, radius_m));
        } else if let Some((at, radius)) = s.drops.last_mut() {
            let apart = center.relative_to(*at).length();
            *radius = radius.max(apart + radius_m);
        }
    }

    /// Tells dynamic resolution about the next frame: a heavy frame drops the scale ahead of
    /// it ([`FrameCostHint::HeavyAhead`]). The last hint before a frame wins; a camera cut
    /// from [`Self::reset_history`] wins over any hint.
    pub fn hint_frame_cost(&self, hint: FrameCostHint) {
        self.lock().drs_hint = hint;
    }

    /// Post's TAAU, `nearest` and `bilinear`, and every plugin, with whether it can run on this device
    /// (`post.list_upscalers`). Plugins are listed once the feature is added to a renderer.
    pub fn upscalers(&self) -> Vec<UpscalerInfo> {
        let s = self.lock();
        [
            (TAAU, TAAU_CAPS),
            (NEAREST, PLAIN_CAPS),
            (BILINEAR, PLAIN_CAPS),
        ]
        .into_iter()
        .map(|(name, caps)| UpscalerInfo {
            name,
            available: true,
            caps: Some(caps),
        })
        .chain(s.upscalers.iter().map(|(name, caps)| UpscalerInfo {
            name,
            available: caps.is_some(),
            caps: *caps,
        }))
        .collect()
    }

    /// The upscaler the last main or editor view drawn below its output size used; `taau`
    /// before any was, and when `r.post.upscaler` names one that cannot run.
    pub fn active_upscaler(&self) -> &'static str {
        let s = self.lock();
        if s.active_upscaler.is_empty() {
            TAAU
        } else {
            s.active_upscaler
        }
    }

    /// Dynamic resolution's recent scales and GPU times.
    /// Whether dynamic resolution is held at its lowest scale by GPU times
    /// ([`DynamicResolution::at_floor`]).
    pub fn drs_at_floor(&self) -> bool {
        let s = self.lock();
        s.drs_steers() && s.drs.at_floor()
    }

    pub fn drs_report(&self) -> DrsReport {
        self.lock().drs.report()
    }

    /// Copies these stages of every view each frame, for [`Self::read_capture`].
    pub fn request_capture(&self, stages: &[Stage]) {
        let mut s = self.lock();
        for stage in stages {
            if !s.captures.contains(stage) {
                s.captures.push(*stage);
            }
        }
    }

    /// The last frame's copy of `stage` for `view`. Waits for the GPU.
    pub fn read_capture(
        &self,
        device: &Device,
        view: ViewId,
        stage: Stage,
    ) -> Result<TextureData, PostError> {
        let (texture, [w, h]) = self
            .lock()
            .captured
            .get(&(view, stage))
            .copied()
            .ok_or_else(|| PostError::Capture(format!("{stage:?} was not captured")))?;
        let data = device
            .read_texture(texture, 0, 0)
            .map_err(|e| PostError::Capture(e.to_string()))?;
        Ok(crop(data, w, h))
    }

    /// The view's exposure after the last frame. Waits for the GPU.
    pub fn exposure(&self, device: &Device, view: ViewId) -> Result<ExposureReadout, PostError> {
        let buffer = self
            .lock()
            .exposure
            .get(&view)
            .copied()
            .ok_or_else(|| PostError::Capture("no exposure for that view".into()))?;
        let bytes = device
            .read_buffer(buffer, 0, 32)
            .map_err(|e| PostError::Capture(e.to_string()))?;
        let f = |i: usize| {
            bytes
                .get(i * 4..i * 4 + 4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0.0)
        };
        Ok(ExposureReadout {
            ev100: f(0),
            exposure: f(1),
            target_ev100: f(4),
            metered_ev100: f(5),
            flash_gain: f(6),
            flash_mean: f(7),
        })
    }

    pub fn stats(&self) -> PostStats {
        self.lock().stats
    }

    /// The lowest render scale the upscaler in use takes; a lower `r.post.scale` or
    /// `r.post.drs_min_scale` draws at this one.
    pub fn lowest_scale(&self) -> f32 {
        self.lock().selected_caps().min_scale
    }

    /// Times the whole frame and post's last step from the next frame on, for [`Self::gpu_pace`]
    /// (POST-43). Automatic quality turns it on.
    pub fn time_gpu_pace(&self, on: bool) {
        let mut s = self.lock();
        s.time_pace = on;
        if !on {
            s.pace = None;
        }
    }

    /// The newest GPU times that came back, some frames old, while [`Self::time_gpu_pace`] is on.
    /// `None` without encoder timestamps. Never blocks.
    pub fn gpu_pace(&self) -> Option<GpuPace> {
        self.lock().pace
    }

    /// GPU milliseconds per post pass of the last frame. Empty without encoder timestamps.
    pub fn pass_timings(&self, device: &Device) -> Vec<(String, f64)> {
        let timer = self.lock().timer.clone();
        timer.read(device)
    }
}

struct Gpu {
    histogram: PipelineHandle,
    histogram_layout: BindGroupLayout,
    exposure: PipelineHandle,
    exposure_layout: BindGroupLayout,
    /// TAA and TAAU (`fs_taa`), which also writes the thin-feature lock, into a compact colour
    /// history (POST-23), and into a `Rgba16Float` one.
    taa: PipelineHandle,
    taa_full: PipelineHandle,
    /// Native TAA without the lock (`fs_taa_nolock`, `r.post.taa_lock_native` off), compact
    /// and `Rgba16Float`.
    taa_nolock: PipelineHandle,
    taa_nolock_full: PipelineHandle,
    /// The device draws to [`TAA_COMPACT_FORMAT`].
    taa_compact: bool,
    taa_layout: BindGroupLayout,
    down_first: PipelineHandle,
    /// The light bloom's first level, composite and the blur between them (POST-36).
    bloom_light: [PipelineHandle; 3],
    down: PipelineHandle,
    up: PipelineHandle,
    upscale: PipelineHandle,
    upscale_nearest: PipelineHandle,
    bloom_layout: BindGroupLayout,
    composite: PipelineHandle,
    composite_layout: BindGroupLayout,
    tonemap: PipelineHandle,
    tonemap_layout: BindGroupLayout,
    dof_prefilter: PipelineHandle,
    dof_blur: PipelineHandle,
    dof_composite: PipelineHandle,
    dof_layout: BindGroupLayout,
    mblur_velocity: PipelineHandle,
    mblur_tiles: PipelineHandle,
    mblur_neighbors: PipelineHandle,
    mblur: PipelineHandle,
    mblur_layout: BindGroupLayout,
    lens: PipelineHandle,
    lens_layout: BindGroupLayout,
    /// The lens dirt mask and its size.
    dirt: (Texture, u32, u32),
    sampler: Sampler,
    dummy: Texture,
    encode_srgb: bool,
    /// The output's format, which decides the HDR modes it can carry.
    format: Format,
    bake: PipelineHandle,
    bake_layout: BindGroupLayout,
    /// Post materials' groups 1 and 2 and a depth to read where the view has none (MAT-17),
    /// when the feature draws them.
    materials: Option<MaterialGpu>,
    /// [`POST_MARKS`]' pipeline, once a feature has asked for it, or that it can't be made.
    marks: Option<Result<(PipelineHandle, BindGroupLayout), ()>>,
}

#[derive(Clone, Copy)]
struct MaterialGpu {
    inputs_layout: BindGroupLayout,
    frame_layout: BindGroupLayout,
    /// 1 by 1 `Depth32Float`, never written: the sky everywhere.
    no_depth: Texture,
}

/// What post keeps for one view. Each view has its own parameters and grading LUT, because a
/// post volume or a camera's overrides can give it its own stack (POST-09).
struct ViewState {
    exposure: Buffer,
    flags: Buffer,
    position: WorldPos,
    /// `PostParams` for this view's stack.
    params: Buffer,
    /// `GradeParams` for this view's LUT bake.
    grade_params: Buffer,
    /// The grading LUT and its size, and the grade it holds.
    lut: Option<(Texture, u32)>,
    baked: Option<(ColorGrade, u32)>,
    /// The authored LUT as a 3D texture (a two-texel identity when the grade has none), and
    /// the LUT it was made from.
    look: Texture,
    look_source: Option<Arc<CubeLut>>,
    /// The post materials' blocks, [`MAX_POST_MATERIALS`] of [`MATERIAL_FRAME_STRIDE`] bytes,
    /// made the first time the view draws one.
    material_frames: Option<Buffer>,
}

impl ViewState {
    /// Destroys the view's buffers and textures (REND-46); the exposure buffer is the one
    /// [`PostHandle`] lists, so the caller drops that entry too.
    fn destroy(self, device: &Device) {
        for buffer in [self.exposure, self.flags, self.params, self.grade_params] {
            device.destroy_buffer(buffer);
        }
        if let Some((lut, _)) = self.lut {
            device.destroy_texture(lut);
        }
        device.destroy_texture(self.look);
        if let Some(frames) = self.material_frames {
            device.destroy_buffer(frames);
        }
    }
}

/// Makes a view's LUT texture, authored LUT and bake parameters ready for `stack`'s grade.
/// True when the grade or the size changed, so the LUT must be baked this frame.
fn ready_lut(
    device: &Device,
    state: &mut ViewState,
    stack: &PostStack,
) -> Result<bool, RenderError> {
    let wanted = (stack.grade.clone(), stack.lut_size);
    if state.baked.as_ref() == Some(&wanted) && state.lut.is_some() {
        return Ok(false);
    }
    let n = wanted.1.clamp(2, CubeLut::MAX_SIZE);
    if state.lut.is_none_or(|(_, size)| size != n) {
        if let Some((old, _)) = state.lut.take() {
            device.destroy_texture(old);
        }
        state.lut = Some((lut_texture(device, GRADE_LUT, n, true)?, n));
    }
    let same_look = match (&state.look_source, &wanted.0.lut) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    };
    if !same_look {
        device.destroy_texture(state.look);
        state.look = match &wanted.0.lut {
            Some(cube) => upload_look(device, &cube.table)?,
            None => upload_look(device, &identity_look())?,
        };
        state.look_source = wanted.0.lut.clone();
    }
    let params: Vec<u8> = wanted
        .0
        .gpu_params(n)
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    device.write_buffer(state.grade_params, 0, &params)?;
    state.baked = Some((wanted.0, n));
    Ok(true)
}

/// The post feature. Keep its [`PostHandle`] to change the stack and read results.
pub struct PostFeature {
    gpu: Option<Gpu>,
    shared: PostHandle,
    views: HashMap<ViewId, ViewState>,
    /// The base stack this frame, before any view's volumes and overrides.
    frame_stack: PostStack,
    frame_volumes: Vec<PostVolume>,
    frame_overrides: HashMap<ViewId, PostOverrides>,
    reset_frame: bool,
    /// The balls TAA drops its history in this frame.
    frame_drops: Vec<(WorldPos, f32)>,
    /// Frames prepared, for the grain's noise.
    frame: u32,
    /// The material runtime post materials come from (MAT-17), when the feature draws them.
    materials: Option<SharedRuntime>,
    /// Upscaler plugins (POST-06): FSR, and any added with [`PostFeature::with_upscaler`].
    upscalers: Vec<Box<dyn Upscaler>>,
}

impl Default for PostFeature {
    fn default() -> Self {
        Self::new()
    }
}

fn layout(
    device: &Device,
    label: &str,
    stages: ShaderStages,
    types: &[BindingType],
) -> Result<BindGroupLayout, RenderError> {
    let entries = types
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
        .collect();
    Ok(device.create_bind_group_layout(&BindGroupLayoutDesc::new(label, entries))?)
}

const FILTERED: BindingType = BindingType::TEXTURE_2D;
const UNFILTERED: BindingType = BindingType::TEXTURE_2D_UNFILTERED;
const LINEAR: BindingType = BindingType::Sampler(SamplerKind::Filtering);
const TEXTURE_3D: BindingType = BindingType::SampledTexture {
    sample: SampleKind::Float { filterable: true },
    dimension: ViewDimension::D3,
    multisampled: false,
};

/// The light bloom's first level after its extra blur, with the smaller levels added (POST-36).
const BLOOM_SOFT: &str = "post.bloom.soft";
/// The most bloom levels a view builds (POST-31): the chain's scale
/// (`BLOOM_CHAIN_SCALE` in `COMMON_WGSL`, an eighth) keeps up to this many summed levels within
/// a half float's range. A readback of a `post.bloom.<i>` level holds that eighth: multiply by
/// 8 for the scene's units.
pub const BLOOM_MAX_LEVELS: u32 = 8;

impl PostFeature {
    pub const NAME: &'static str = "post.stack";

    pub fn new() -> Self {
        Self {
            gpu: None,
            shared: PostHandle::default(),
            views: HashMap::new(),
            frame_stack: PostStack::default(),
            frame_volumes: Vec::new(),
            frame_overrides: HashMap::new(),
            reset_frame: false,
            frame_drops: Vec::new(),
            frame: 0,
            materials: None,
            upscalers: vec![Box::new(FsrUpscaler::new())],
        }
    }

    /// Adds an upscaler plugin, selected by its name in `r.post.upscaler`; one with the name of
    /// a plugin already there replaces it. Add plugins before the feature goes to a renderer.
    pub fn with_upscaler(mut self, upscaler: Box<dyn Upscaler>) -> Self {
        self.upscalers.retain(|u| u.name() != upscaler.name());
        self.upscalers.push(upscaler);
        self
    }

    /// A post feature that also draws the post-process materials each view's stack names
    /// ([`PostStack::materials`], MAT-17), from `runtime`: the runtime the material feature
    /// keeps, which makes the materials' pipelines and instances.
    pub fn with_materials(runtime: SharedRuntime) -> Self {
        Self {
            materials: Some(runtime),
            ..Self::new()
        }
    }

    /// The draws of `stack`'s post materials this frame, each with its weight: those with
    /// weight, the first [`MAX_POST_MATERIALS`] of them, less any whose pipeline is not ready.
    fn material_draws(&self, stack: &PostStack) -> Vec<(PostDraw, f32)> {
        let Some(runtime) = &self.materials else {
            return Vec::new();
        };
        if stack.materials.is_empty() {
            return Vec::new();
        }
        let Ok(mut runtime) = runtime.lock() else {
            return Vec::new();
        };
        stack
            .materials
            .iter()
            .filter(|m| m.weight > 0.0)
            .take(MAX_POST_MATERIALS)
            .filter_map(|m| Some((runtime.post_draw(m.material)?, m.weight.min(1.0))))
            .collect()
    }

    /// The handle to keep for changing the stack and reading results.
    pub fn handle(&self) -> PostHandle {
        self.shared.clone()
    }

    /// `PostParams` for a view drawn with stack `s` and a LUT of `lut_size` texels a side. With
    /// `taa_at_render` TAA resolves at the render size (a spatial upscaler follows); with
    /// `no_sharpen` post's own sharpening steps back. With `limit_at_render` the colour limit
    /// dithers by render pixel, so each block of a `nearest` upscale is one colour.
    fn params_bytes(
        &self,
        s: &PostStack,
        lut_size: u32,
        taa_at_render: bool,
        no_sharpen: bool,
        limit_at_render: bool,
        origin: WorldPos,
    ) -> Vec<u8> {
        let e = &s.exposure;
        let (min_ev, max_ev, up, down) = match e.mode {
            ExposureMode::Auto {
                min_ev100,
                max_ev100,
                speed_up,
                speed_down,
            } => (min_ev100, max_ev100, speed_up, speed_down),
            _ => (HISTOGRAM_MIN_EV, HISTOGRAM_MAX_EV, 0.0, 0.0),
        };
        let fixed = e.fixed_ev100();
        let lut = lut_size as f32;
        let encode = self.gpu.as_ref().is_some_and(|g| g.encode_srgb);
        // The output encoding: an HDR mode where the target can carry it, else what it was.
        let format = self.gpu.as_ref().map(|g| g.format);
        let encoding = match format.map(|f| s.output.mode_for(f)) {
            Some(OutputMode::ScRgb) => 2.0,
            Some(OutputMode::Hdr10Pq) => 3.0,
            _ if encode => 1.0,
            _ => 0.0,
        };
        let debug = match s.debug {
            PostDebug::Off => 0.0,
            PostDebug::History => 1.0,
        };
        let a = &s.access;
        let f = a.color_filter();
        let (m, n, sep) = (f.planes[0], f.planes[1], f.separation);
        let (dof, blur, lens) = (&s.dof, &s.motion_blur, &s.lens);
        let on = |flag: bool, value: f32| if flag { value.max(0.0) } else { 0.0 };
        let values: [f32; 80] = [
            HISTOGRAM_MIN_EV,
            1.0 / (HISTOGRAM_MAX_EV - HISTOGRAM_MIN_EV),
            e.metering.code() as f32,
            0.0,
            e.low_percent,
            e.high_percent,
            e.compensation_ev,
            if fixed.is_some() { 1.0 } else { 0.0 },
            min_ev,
            max_ev,
            up,
            down,
            fixed.unwrap_or(0.0),
            0.0,
            0.0,
            0.0,
            s.taa.gamma,
            s.taa.max_history.clamp(1.0, TAA_MAX_HISTORY).floor(),
            s.taa.depth_tolerance,
            if taa_at_render { 1.0 } else { 0.0 },
            s.bloom.threshold.max(0.0),
            s.bloom.knee,
            s.bloom.intensity.clamp(0.0, 1.0),
            0.0,
            (lut - 1.0) / lut,
            0.5 / lut,
            encoding,
            debug,
            if no_sharpen { 0.0 } else { a.sharpen },
            if a.flash_limiter { FLASH_MAX_RISE } else { 0.0 },
            if a.filters() { 1.0 } else { 0.0 },
            FLASH_MIN_CHANGE,
            m[0][0],
            m[0][1],
            m[0][2],
            sep[0],
            m[1][0],
            m[1][1],
            m[1][2],
            sep[1],
            m[2][0],
            m[2][1],
            m[2][2],
            sep[2],
            n[0][0],
            n[0][1],
            n[0][2],
            0.0,
            n[1][0],
            n[1][1],
            n[1][2],
            0.0,
            n[2][0],
            n[2][1],
            n[2][2],
            0.0,
            dof.focus_distance_m.max(0.01),
            dof.coc_at_infinity(),
            dof.max_coc.clamp(0.0, 0.25),
            dof.quality.rings() as f32,
            0.5 * blur.shutter_fraction(),
            blur.max_blur.clamp(0.0, 0.25),
            blur.camera_scale.clamp(0.0, 1.0),
            blur.samples.clamp(1, 32) as f32,
            on(lens.chromatic_aberration, lens.chromatic_strength),
            on(lens.vignette, lens.vignette_intensity.min(1.0)),
            lens.vignette_falloff.max(0.1),
            on(lens.grain, lens.grain_intensity),
            on(lens.flare, lens.flare_intensity),
            lens.flare_threshold.max(0.0),
            on(lens.dirt, lens.dirt_intensity),
            lens.flare_ghosts.clamp(1, 4) as f32,
            if dof.quality == DofQuality::Bokeh {
                1.0
            } else {
                0.0
            },
            blur.object_scale.clamp(0.0, 1.0),
            (self.frame & 0x00ff_ffff) as f32,
            if limit_at_render { 1.0 } else { 0.0 },
            s.output.paper_white(),
            s.output.headroom(),
            s.color_limit.steps(),
            s.color_limit.dither.clamp(0.0, 1.0),
        ];
        let mut drops = [[0.0; 4]; MAX_DROPS];
        for (ball, (center, radius)) in drops.iter_mut().zip(&self.frame_drops) {
            let c = center.relative_to(origin);
            *ball = [c.x, c.y, c.z, *radius];
        }
        let values = values.iter().chain(drops.as_flattened());
        values.flat_map(|v| v.to_le_bytes()).collect()
    }

    /// Finds or makes the view's state. True when the camera teleported since last frame.
    fn view_state(&mut self, device: &Device, view: &View) -> Option<bool> {
        if let Some(state) = self.views.get_mut(&view.id) {
            let teleported = state.position.distance(view.position)
                > f64::from(self.frame_stack.taa.teleport_distance_m);
            state.position = view.position;
            return Some(teleported);
        }
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
        let exposure = device
            .create_buffer(&BufferDesc::new(
                format!("post.exposure{}", view.id.0),
                EXPOSURE_BYTES,
                usage,
            ))
            .ok()?;
        let uniform = |label: &str, bytes: u64| {
            device
                .create_buffer(&BufferDesc::new(
                    format!("post.{label}{}", view.id.0),
                    bytes,
                    BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                ))
                .ok()
        };
        let state = ViewState {
            exposure,
            flags: uniform("flags", 16)?,
            position: view.position,
            params: uniform("params", PARAMS_BYTES)?,
            grade_params: uniform("grade_params", GRADE_PARAMS_BYTES)?,
            lut: None,
            baked: None,
            look: upload_look(device, &identity_look()).ok()?,
            look_source: None,
            material_frames: None,
        };
        self.shared.lock().exposure.insert(view.id, exposure);
        self.views.insert(view.id, state);
        Some(false)
    }
}

fn fullscreen(
    ctx: &PrepareContext<'_>,
    label: &str,
    body: &str,
    entry: &str,
    layout: BindGroupLayout,
    target: ColorTarget,
    extra: &[ColorTarget],
) -> Result<PipelineHandle, RenderError> {
    let source = format!("{VIEW_WGSL}{COMMON_WGSL}{HDR_FINITE_WGSL}{FULLSCREEN_WGSL}{body}");
    let mut desc = GraphicsPipelineDesc::new(label, ctx.shaders.stage(&source, "vs_fullscreen"));
    desc.fragment = Some(ctx.shaders.stage(&source, entry));
    desc.color_targets = std::iter::once(target)
        .chain(extra.iter().copied())
        .collect();
    desc.layouts = vec![ctx.view_layout, layout];
    create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))
}

/// As [`fullscreen`], for the passes that read depth: the view-distance and reprojection
/// helpers come before the body.
fn fullscreen_depth(
    ctx: &PrepareContext<'_>,
    label: &str,
    body: &str,
    entry: &str,
    layout: BindGroupLayout,
    target: Format,
) -> Result<PipelineHandle, RenderError> {
    fullscreen(
        ctx,
        label,
        &format!("{DEPTH_WGSL}{body}"),
        entry,
        layout,
        ColorTarget::new(target),
        &[],
    )
}

fn compute(
    ctx: &PrepareContext<'_>,
    label: &str,
    body: &str,
    entry: &str,
    layout: BindGroupLayout,
) -> Result<PipelineHandle, RenderError> {
    let source = format!("{VIEW_WGSL}{COMMON_WGSL}{HDR_FINITE_WGSL}{body}");
    create_pipeline(
        ctx.device,
        ctx.shaders,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: label.to_string(),
            shader: ctx.shaders.stage(&source, entry),
            layouts: vec![ctx.view_layout, layout],
            push_constant_bytes: 0,
        }),
    )
}

/// [`POST_MARKS`]' pipeline and its group 2.
fn marks_pipeline(
    ctx: &BuildContext<'_>,
) -> Result<(PipelineHandle, BindGroupLayout), RenderError> {
    let layout = layout(
        ctx.device,
        "post.marks",
        ShaderStages::FRAGMENT,
        &[
            BindingType::TEXTURE_2D_UINT,
            BindingType::DEPTH_2D,
            UNFILTERED,
            FILTERED,
            LINEAR,
        ],
    )?;
    let source = [
        VIEW_WGSL,
        SCENE_WGSL,
        USER_FLAGS_WGSL,
        FULLSCREEN_WGSL,
        MARKS_WGSL,
    ]
    .concat();
    let vertex = ctx.shaders.stage(&source, "vs_fullscreen");
    let mut desc = GraphicsPipelineDesc::new("post.marks", vertex);
    desc.fragment = Some(ctx.shaders.stage(&source, "fs_marks"));
    desc.color_targets = vec![ColorTarget::new(MARKS_FORMAT)];
    desc.layouts = vec![ctx.view_layout, ctx.scene.layout(), layout];
    let pipeline = create_pipeline(ctx.device, ctx.shaders, PipelineDesc::Graphics(desc))?;
    Ok((pipeline, layout))
}

/// Everything an executor needs to draw or dispatch, captured at build time.
#[derive(Clone, Copy)]
struct PassEnv {
    view_layout: BindGroupLayout,
    params: Buffer,
    flags: Buffer,
    exposure: Buffer,
    sampler: Sampler,
}

fn bind_view(ctx: &mut PassContext<'_>, env: &PassEnv) -> bool {
    let Some(view) = ctx.view_uniforms() else {
        return false;
    };
    ctx.bind_sequential(
        0,
        "post.view",
        env.view_layout,
        [BindingResource::buffer(view)],
    );
    true
}

/// Draws a fullscreen triangle with group 1 made of `resources`.
fn draw_fullscreen(
    ctx: &mut PassContext<'_>,
    env: &PassEnv,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    resources: Vec<BindingResource>,
) {
    if ctx.view_uniforms().is_none() || !ctx.begin_render_pass() {
        return;
    }
    ctx.encoder.set_pipeline(pipeline);
    bind_view(ctx, env);
    ctx.bind_sequential(1, "post.pass", layout, resources);
    ctx.encoder.draw(3, 1, 0, 0);
    ctx.end_render_pass();
}

/// What [`marks_pass`] draws with.
#[derive(Clone, Copy)]
struct MarksEnv {
    view: PassEnv,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    scene_group: BindGroup,
    dummy: Texture,
}

/// Makes [`POST_MARKS`] for `view`: the marks this frame's ids show, blended into last frame's while
/// the camera is nudged each frame. A view without ids has none.
fn marks_pass(graph: &mut RenderGraph, view: &View, env: MarksEnv, reset: bool, timer: GpuTimer) {
    if [GBUFFER_IDS, GBUFFER_DEPTH, GBUFFER_MOTION]
        .iter()
        .any(|name| graph.texture(name).is_none())
    {
        return;
    }
    let [width, height] = view.output_size();
    let desc = GraphTextureDesc::new(width, height, MARKS_FORMAT);
    let (target, previous) = if view.jitter == [0.0; 2] {
        (graph.create_texture(POST_MARKS, desc), None)
    } else {
        let history = graph.history_texture(view.id, "post.marks_history", desc);
        graph.alias_texture(POST_MARKS, history.current);
        (history.current, Some(history.previous))
    };
    graph.add_pass(
        "post.marks",
        InsertionPoint::Post,
        PassKind::Raster,
        move |pass| {
            let inputs = [GBUFFER_IDS, GBUFFER_DEPTH, GBUFFER_MOTION].map(|name| read(pass, name));
            let previous = previous.map(|t| pass.read_texture(t, TextureRead::Sampled));
            pass.color_target(0, target, LoadOp::Clear([0.0; 4]), StoreOp::Store);
            Box::new(move |ctx| {
                let mut resources = Vec::with_capacity(5);
                for input in inputs {
                    let Some(r) = texture(ctx, input) else { return };
                    resources.push(r);
                }
                // An empty texture is a mean of no frames.
                let kept = previous.filter(|&t| !reset && ctx.resources.history_valid(t));
                let none = BindingResource::Texture(env.dummy);
                resources.push(texture(ctx, kept).unwrap_or(none));
                resources.push(BindingResource::Sampler(env.view.sampler));
                if ctx.view_uniforms().is_none() {
                    return;
                }
                let slot = {
                    let name = ctx.pass_name().to_string();
                    timer.begin(ctx.encoder, &name)
                };
                if !ctx.begin_render_pass() {
                    return;
                }
                ctx.encoder.set_pipeline(env.pipeline);
                bind_view(ctx, &env.view);
                ctx.encoder.set_bind_group(1, env.scene_group);
                ctx.bind_sequential(2, "post.marks", env.layout, resources);
                ctx.encoder.draw(3, 1, 0, 0);
                ctx.end_render_pass();
                timer.end(ctx.encoder, slot);
            })
        },
    );
}

/// One binding of an effect pass's group 1, in order.
#[derive(Clone)]
enum Bind {
    /// A graph texture by name, sampled.
    Graph(String),
    /// A texture the feature owns.
    Fixed(Texture),
    Sampler,
    Params,
    Flags,
    /// The exposure state, read.
    Exposure,
}

/// Adds a fullscreen pass that draws `pipeline` with `binds` into the graph texture `target`.
#[allow(clippy::too_many_arguments)]
fn effect_pass(
    graph: &mut RenderGraph,
    name: &str,
    env: PassEnv,
    timer: &GpuTimer,
    pipeline: PipelineHandle,
    layout: BindGroupLayout,
    binds: Vec<Bind>,
    target: &str,
) {
    let timer = timer.clone();
    let target = target.to_string();
    graph.add_pass(name, InsertionPoint::Post, PassKind::Raster, move |pass| {
        let reads: Vec<Option<GraphTexture>> = binds
            .iter()
            .map(|bind| match bind {
                Bind::Graph(name) => read(pass, name),
                _ => None,
            })
            .collect();
        if binds.iter().any(|bind| matches!(bind, Bind::Exposure))
            && let Some(b) = pass.buffer(EXPOSURE)
        {
            pass.read_buffer(b, BufferRead::Storage);
        }
        if let Some(dst) = pass.texture(&target) {
            pass.color_target(0, dst, LoadOp::Clear([0.0; 4]), StoreOp::Store);
        }
        Box::new(move |ctx| {
            let mut resources = Vec::with_capacity(binds.len());
            for (bind, read) in binds.iter().zip(&reads) {
                resources.push(match bind {
                    Bind::Graph(_) => {
                        let Some(r) = texture(ctx, *read) else { return };
                        r
                    }
                    Bind::Fixed(t) => BindingResource::Texture(*t),
                    Bind::Sampler => BindingResource::Sampler(env.sampler),
                    Bind::Params => BindingResource::buffer(env.params),
                    Bind::Flags => BindingResource::buffer(env.flags),
                    Bind::Exposure => BindingResource::buffer(env.exposure),
                });
            }
            let slot = {
                let name = ctx.pass_name().to_string();
                timer.begin(ctx.encoder, &name)
            };
            draw_fullscreen(ctx, &env, pipeline, layout, resources);
            timer.end(ctx.encoder, slot);
        })
    });
}

/// A number for the work post's last step `pass` does, for [`GpuPace::work`]: the output's size and
/// each thing the shader only does when it is on.
fn last_step_work(pass: &str, size: [u32; 2], stack: &PostStack, no_sharpen: bool) -> u64 {
    let mut work = DefaultHasher::new();
    let access = &stack.access;
    (pass, size, stack.output.mode, stack.debug as u8).hash(&mut work);
    (!no_sharpen && access.sharpen > 0.0).hash(&mut work);
    (access.filters(), access.flash_limiter).hash(&mut work);
    (stack.lens.grain, stack.color_limit.steps() > 0.0).hash(&mut work);
    work.finish()
}

/// A 3D `Rgba16Float` texture for the grading LUT (`storage`) or an authored one.
fn lut_texture(
    device: &Device,
    label: &str,
    n: u32,
    storage: bool,
) -> Result<Texture, RenderError> {
    let usage = if storage {
        TextureUsage::SAMPLED | TextureUsage::STORAGE
    } else {
        TextureUsage::SAMPLED | TextureUsage::COPY_DST
    };
    let mut desc = TextureDesc::d2(label, n, n, Format::Rgba16Float, usage);
    desc.dimension = TextureDimension::D3;
    desc.extent = [n, n, n];
    Ok(device.create_texture(&desc)?)
}

/// Uploads an authored LUT's table as a 3D texture.
fn upload_look(device: &Device, table: &Lut3d) -> Result<Texture, RenderError> {
    let n = table.size;
    let texture = lut_texture(device, "post.look_lut", n, false)?;
    let region = TextureRegion {
        extent: [n, n, n],
        ..TextureRegion::full(n, n)
    };
    device.write_texture(texture, &region, &table.to_rgba16f(), None)?;
    Ok(texture)
}

/// The LUT that changes nothing: two texels a side.
fn identity_look() -> Lut3d {
    let data = (0..8)
        .map(|i| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32])
        .collect();
    Lut3d { size: 2, data }
}

/// A one-byte-a-texel mask as RGBA8 texels.
fn dirt_texels(mask: &[u8]) -> Vec<u8> {
    mask.iter().flat_map(|v| [*v, *v, *v, 255]).collect()
}

fn read(pass: &mut PassBuilder<'_>, name: &str) -> Option<GraphTexture> {
    pass.texture(name)
        .map(|t| pass.read_texture(t, TextureRead::Sampled))
}

/// Whether a TAA view keeps the thin-feature lock this frame: always under render scale, and at
/// native resolution unless `r.post.taa_lock_native` is off (POST-17).
fn taa_keeps_lock(stack: &PostStack, render: [u32; 2], output: [u32; 2]) -> bool {
    stack.taa.lock_native || render != output
}

/// [`TAA_HISTORY`]'s format on a device: [`TAA_COMPACT_FORMAT`] where it can be drawn to and
/// the history-length debug view is off, else `Rgba16Float` (POST-23).
pub fn taa_history_format(caps: &DeviceCaps, debug_history: bool) -> Format {
    if caps.rg11b10_renderable && !debug_history {
        TAA_COMPACT_FORMAT
    } else {
        Format::Rgba16Float
    }
}

/// The CPU twin of the TAA shader's rounding for a compact colour history (POST-23,
/// `COMPACT_ROUND_WGSL`): each channel rounded to nearest, ties to even, at the format's step (6
/// mantissa bits in red and green, 5 in blue), clamped to its largest finite value (65024, and
/// 64512 in blue), with NaN, 0 and below as 0. Every result is a value `Rg11b10Ufloat` holds.
pub fn taa_compact_round(c: [f32; 3]) -> [f32; 3] {
    let channel = |v: f32, bits: i32, largest: f32| {
        if v.is_nan() || v <= 0.0 {
            return 0.0;
        }
        let c = v.min(largest);
        let e = (((c.to_bits() >> 23) & 0xff) as i32 - 127).max(-14);
        let pow2 = |e: i32| f32::from_bits(((e + 127) as u32) << 23);
        (c * pow2(bits - e)).round_ties_even() * pow2(e - bits)
    };
    [
        channel(c[0], 6, 65024.0),
        channel(c[1], 6, 65024.0),
        channel(c[2], 5, 64512.0),
    ]
}

/// POST-30: post's entry rule, the CPU twin of `HDR_FINITE_WGSL`. A colour channel post reads
/// goes no further unless finite: NaN becomes 0, and an infinity or any value beyond the largest
/// finite half float (65504) becomes that value with its sign. So a lit value past a half float's
/// range keeps its hue through history, bloom, the proxy and the grade on every device, whether
/// the device stored it as +Inf (SwiftShader) or as 65504 (lavapipe).
pub fn hdr_finite(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| {
        if v.is_nan() {
            0.0
        } else {
            v.clamp(-HDR_LARGEST, HDR_LARGEST)
        }
    })
}

/// The largest finite half float, the most a colour channel post reads may be (POST-30).
pub const HDR_LARGEST: f32 = 65504.0;

/// GPU memory one TAA view's history pairs take at an output size, both halves of each pair,
/// as the RHI sizes them: [`TAA_HISTORY`] in `color` (see [`taa_history_format`]), [`TAA_AUX`]
/// (Rg16Float) and [`TAA_LOCK`] (Rg16Float), the lock `None` when the view does not keep it.
/// The budget rows in post's Performance budgets come from this, and `tests/gpu.rs` checks it
/// against what the pool allocates (POST-17).
pub fn taa_history_bytes(
    output: [u32; 2],
    lock: bool,
    color: Format,
) -> [(&'static str, Option<u64>); 3] {
    let pair = |format| 2 * GraphTextureDesc::new(output[0], output[1], format).bytes();
    [
        (TAA_HISTORY, Some(pair(color))),
        (TAA_AUX, Some(pair(TAA_AUX_FORMAT))),
        (TAA_LOCK, lock.then(|| pair(TAA_LOCK_FORMAT))),
    ]
}

fn texture(ctx: &PassContext<'_>, t: Option<GraphTexture>) -> Option<BindingResource> {
    t.and_then(|t| ctx.texture(t)).map(BindingResource::Texture)
}

impl RenderFeature for PostFeature {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Frees every view's state and the upscalers' state, then the lens dirt, the stand-in
    /// texture and the sampler, and the stage captures' copies (REND-55).
    fn destroy(&mut self, device: &Device) {
        let views: Vec<ViewId> = self.views.keys().copied().collect();
        for view in views {
            self.forget_view(device, view);
        }
        for upscaler in &mut self.upscalers {
            upscaler.destroy(device);
        }
        if let Some(gpu) = self.gpu.take() {
            device.destroy_texture(gpu.dirt.0);
            device.destroy_texture(gpu.dummy);
            device.destroy_sampler(gpu.sampler);
        }
        let mut s = self.shared.lock();
        for (_, texture) in s.capture_copies.drain() {
            device.destroy_texture(texture);
        }
    }

    /// Frees a gone view's exposure, uniforms, grading LUTs and stage captures, and each
    /// upscaler's state for it (REND-46). A camera's own overrides
    /// ([`PostHandle::set_view_overrides`]) are the game's and stay.
    fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(state) = self.views.remove(&view) {
            state.destroy(device);
        }
        for upscaler in &mut self.upscalers {
            upscaler.forget_view(device, view);
        }
        let mut s = self.shared.lock();
        s.exposure.remove(&view);
        s.view_stacks.remove(&view);
        s.captured.retain(|(id, _), _| *id != view);
        s.capture_copies.retain(|(id, _, _), texture| {
            let keep = *id != view;
            if !keep {
                device.destroy_texture(*texture);
            }
            keep
        });
    }

    /// Reads the lit HDR and writes the output in place of the deferred path's tonemap.
    fn uses(&self) -> Vec<ResourceUse> {
        vec![
            ResourceUse::new(InsertionPoint::Post, SCENE_HDR, UseKind::Read),
            ResourceUse::new(InsertionPoint::Post, OUTPUT, UseKind::Write),
            ResourceUse::creates(POST_LIGHT),
            ResourceUse::creates(POST_GRADED),
            ResourceUse::creates(POST_MARKS),
        ]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let frag = ShaderStages::FRAGMENT;
        let comp = ShaderStages::COMPUTE;
        let uniform = BindingType::UniformBuffer;
        let read_only = BindingType::STORAGE_READ;
        let histogram_layout = layout(
            device,
            "post.histogram",
            comp,
            &[UNFILTERED, BindingType::STORAGE_RW, uniform],
        )?;
        let exposure_layout = layout(
            device,
            "post.exposure",
            comp,
            &[read_only, BindingType::STORAGE_RW, uniform, uniform],
        )?;
        let taa_layout = layout(
            device,
            "post.taa",
            frag,
            &[
                UNFILTERED,
                BindingType::DEPTH_2D,
                UNFILTERED,
                FILTERED,
                UNFILTERED,
                UNFILTERED,
                LINEAR,
                read_only,
                uniform,
                uniform,
                UNFILTERED,
                UNFILTERED,
                UNFILTERED,
            ],
        )?;
        let bloom_layout = layout(
            device,
            "post.bloom",
            frag,
            &[FILTERED, LINEAR, read_only, uniform],
        )?;
        let composite_layout = layout(
            device,
            "post.composite",
            frag,
            &[UNFILTERED, FILTERED, LINEAR, uniform, uniform],
        )?;
        let tonemap_layout = layout(
            device,
            "post.tonemap",
            frag,
            &[UNFILTERED, TEXTURE_3D, LINEAR, read_only, uniform],
        )?;
        let dof_layout = layout(
            device,
            "post.dof",
            frag,
            &[FILTERED, BindingType::DEPTH_2D, FILTERED, LINEAR, uniform],
        )?;
        let mblur_layout = layout(
            device,
            "post.mblur",
            frag,
            &[
                FILTERED,
                BindingType::DEPTH_2D,
                UNFILTERED,
                UNFILTERED,
                LINEAR,
                uniform,
            ],
        )?;
        let lens_layout = layout(
            device,
            "post.lens",
            frag,
            &[
                FILTERED, FILTERED, FILTERED, LINEAR, read_only, uniform, uniform,
            ],
        )?;
        let dirt = device.create_texture(&TextureDesc::d2(
            "post.lens_dirt",
            DIRT_SIZE,
            DIRT_SIZE,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(
            dirt,
            &TextureRegion::full(DIRT_SIZE, DIRT_SIZE),
            &dirt_texels(&default_lens_dirt(DIRT_SIZE)),
            None,
        )?;
        let bake_layout = layout(
            device,
            "post.lut_bake",
            comp,
            &[
                BindingType::StorageTexture {
                    format: Format::Rgba16Float,
                    access: StorageAccess::WriteOnly,
                    dimension: ViewDimension::D3,
                },
                TEXTURE_3D,
                LINEAR,
                uniform,
            ],
        )?;
        let bake = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "post.lut_bake".to_string(),
                shader: ctx.shaders.stage(LUT_BAKE_WGSL, "cs_bake"),
                layouts: vec![bake_layout],
                push_constant_bytes: 0,
            }),
        )?;
        let hdr = ColorTarget::new(Format::Rgba16Float);
        // TAA's colour history (POST-23): compact where the device draws to it.
        let taa_compact = device.caps().rg11b10_renderable;
        let taa_source = format!("{COMPACT_ROUND_WGSL}{TAA_WGSL}");
        let taa_pipe = |lock: bool, compact: bool| {
            let color = if compact && taa_compact {
                TAA_COMPACT_FORMAT
            } else {
                Format::Rgba16Float
            };
            let (label, entry) = if lock {
                ("post.taa", "fs_taa")
            } else {
                ("post.taa.nolock", "fs_taa_nolock")
            };
            let mut extra = vec![ColorTarget::new(TAA_AUX_FORMAT)];
            if lock {
                extra.push(ColorTarget::new(TAA_LOCK_FORMAT));
            }
            fullscreen(
                ctx,
                label,
                &taa_source,
                entry,
                taa_layout,
                ColorTarget::new(color),
                &extra,
            )
        };
        let format = ctx.output_format;
        let encode_srgb = !format.is_srgb()
            && (format.class() == FormatClass::Unorm8 || format == Format::Rgb10a2Unorm);
        let dummy = device.create_texture(&TextureDesc::d2(
            "post.dummy",
            1,
            1,
            Format::Rgba16Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        device.write_texture(dummy, &TextureRegion::full(1, 1), &[0u8; 8], None)?;
        let materials = match &self.materials {
            Some(_) => Some(MaterialGpu {
                inputs_layout: device.create_bind_group_layout(&post_inputs_layout_desc())?,
                frame_layout: device.create_bind_group_layout(&post_frame_layout_desc())?,
                no_depth: device.create_texture(&TextureDesc::d2(
                    "post.no_depth",
                    1,
                    1,
                    Format::Depth32Float,
                    TextureUsage::SAMPLED | TextureUsage::DEPTH_STENCIL,
                ))?,
            }),
            None => None,
        };
        let gpu = Gpu {
            histogram: compute(
                ctx,
                "post.histogram",
                HISTOGRAM_WGSL,
                "cs_histogram",
                histogram_layout,
            )?,
            histogram_layout,
            exposure: compute(
                ctx,
                "post.exposure",
                EXPOSURE_WGSL,
                "cs_exposure",
                exposure_layout,
            )?,
            exposure_layout,
            taa: taa_pipe(true, true)?,
            taa_full: taa_pipe(true, false)?,
            taa_nolock: taa_pipe(false, true)?,
            taa_nolock_full: taa_pipe(false, false)?,
            taa_compact,
            taa_layout,
            bloom_light: [
                fullscreen(
                    ctx,
                    "post.bloom.prefilter_light",
                    BLOOM_WGSL,
                    "fs_down_first_light",
                    bloom_layout,
                    hdr,
                    &[],
                )?,
                fullscreen(
                    ctx,
                    "post.bloom.composite_light",
                    COMPOSITE_WGSL,
                    "fs_composite_light",
                    composite_layout,
                    hdr,
                    &[],
                )?,
                fullscreen(
                    ctx,
                    "post.bloom.soften",
                    BLOOM_WGSL,
                    "fs_soften",
                    bloom_layout,
                    hdr,
                    &[],
                )?,
            ],
            down_first: fullscreen(
                ctx,
                "post.bloom.prefilter",
                BLOOM_WGSL,
                "fs_down_first",
                bloom_layout,
                hdr,
                &[],
            )?,
            down: fullscreen(
                ctx,
                "post.bloom.down",
                BLOOM_WGSL,
                "fs_down",
                bloom_layout,
                hdr,
                &[],
            )?,
            up: fullscreen(
                ctx,
                "post.bloom.up",
                BLOOM_WGSL,
                "fs_up",
                bloom_layout,
                ColorTarget::blended(Format::Rgba16Float, BlendMode::Additive),
                &[],
            )?,
            upscale: fullscreen(
                ctx,
                "post.upscale",
                BLOOM_WGSL,
                "fs_upscale",
                bloom_layout,
                hdr,
                &[],
            )?,
            upscale_nearest: fullscreen(
                ctx,
                "post.upscale_nearest",
                BLOOM_WGSL,
                "fs_upscale_nearest",
                bloom_layout,
                hdr,
                &[],
            )?,
            bloom_layout,
            composite: fullscreen(
                ctx,
                "post.bloom.composite",
                COMPOSITE_WGSL,
                "fs_composite",
                composite_layout,
                hdr,
                &[],
            )?,
            composite_layout,
            tonemap: fullscreen(
                ctx,
                "post.tonemap",
                TONEMAP_WGSL,
                "fs_tonemap",
                tonemap_layout,
                ColorTarget::new(format),
                &[],
            )?,
            tonemap_layout,
            dof_prefilter: fullscreen_depth(
                ctx,
                "post.dof.prefilter",
                DOF_WGSL,
                "fs_dof_prefilter",
                dof_layout,
                Format::Rgba16Float,
            )?,
            dof_blur: fullscreen_depth(
                ctx,
                "post.dof.blur",
                DOF_WGSL,
                "fs_dof_blur",
                dof_layout,
                Format::Rgba16Float,
            )?,
            dof_composite: fullscreen_depth(
                ctx,
                "post.dof.composite",
                DOF_WGSL,
                "fs_dof_composite",
                dof_layout,
                Format::Rgba16Float,
            )?,
            dof_layout,
            mblur_velocity: fullscreen_depth(
                ctx,
                "post.mblur.velocity",
                MOTION_BLUR_WGSL,
                "fs_mblur_velocity",
                mblur_layout,
                Format::Rg16Float,
            )?,
            mblur_tiles: fullscreen_depth(
                ctx,
                "post.mblur.tiles",
                MOTION_BLUR_WGSL,
                "fs_mblur_tiles",
                mblur_layout,
                Format::Rg16Float,
            )?,
            mblur_neighbors: fullscreen_depth(
                ctx,
                "post.mblur.neighbors",
                MOTION_BLUR_WGSL,
                "fs_mblur_neighbors",
                mblur_layout,
                Format::Rg16Float,
            )?,
            mblur: fullscreen_depth(
                ctx,
                "post.mblur.gather",
                MOTION_BLUR_WGSL,
                "fs_mblur",
                mblur_layout,
                Format::Rgba16Float,
            )?,
            mblur_layout,
            lens: fullscreen(
                ctx,
                "post.lens",
                LENS_WGSL,
                "fs_lens",
                lens_layout,
                hdr,
                &[],
            )?,
            lens_layout,
            dirt: (dirt, DIRT_SIZE, DIRT_SIZE),
            sampler: device.create_sampler(&SamplerDesc::linear("post.linear"))?,
            dummy,
            encode_srgb,
            format,
            bake,
            bake_layout,
            materials,
            marks: None,
        };
        self.gpu = Some(gpu);
        self.shared.lock().timer = GpuTimer::new(device);
        let mut listed = Vec::with_capacity(self.upscalers.len());
        for upscaler in &mut self.upscalers {
            let mut caps = upscaler.caps(ctx.device);
            // A plugin that cannot make its pipelines here is listed as unavailable.
            if caps.is_some() && upscaler.register(ctx).is_err() {
                caps = None;
            }
            listed.push((upscaler.name(), caps));
        }
        self.shared.lock().upscalers = listed;
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let (stack, reset, timer, dirt) = {
            let mut s = self.shared.lock();
            let reset = std::mem::take(&mut s.reset_all);
            self.frame_drops = std::mem::take(&mut s.drops);
            let hint = std::mem::take(&mut s.drs_hint);
            self.frame_volumes.clone_from(&s.volumes);
            self.frame_overrides.clone_from(&s.view_overrides);
            // Dynamic resolution picks this frame's scale before the renderer asks for it.
            let (mut drs, start) = (s.stack.drs, s.stack.upscale.scale);
            // Never below what the selected upscaler is made for.
            drs.min_scale = drs.min_scale.max(s.selected_caps().min_scale);
            s.drs.configure(drs, start);
            if s.drs_steers() {
                let hint = if reset {
                    FrameCostHint::CameraCut
                } else {
                    hint
                };
                let sample = ctx.gpu_frame.map(|t| GpuFrameSample {
                    frame: t.frame,
                    gpu_ms: t.gpu_ms as f32,
                });
                s.drs.update(ctx.frame, sample, hint);
            }
            if let Some((fixed_ms, work)) = s.timer.take_clock()
                && let Some(t) = ctx.gpu_frame
                && s.time_pace
            {
                s.pace = Some(GpuPace {
                    frame: t.frame,
                    frame_ms: t.gpu_ms as f32,
                    fixed_ms,
                    work,
                });
            }
            (s.drawn_stack(), reset, s.timer.clone(), s.dirt.take())
        };
        timer.begin_frame();
        self.frame_stack = stack;
        self.reset_frame = reset;
        self.frame = self.frame.wrapping_add(1);
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        if let Some((width, height, mask)) = dirt {
            if (gpu.dirt.1, gpu.dirt.2) != (width, height) {
                ctx.device.destroy_texture(gpu.dirt.0);
                gpu.dirt.0 = ctx.device.create_texture(&TextureDesc::d2(
                    "post.lens_dirt",
                    width,
                    height,
                    Format::Rgba8Unorm,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                ))?;
                (gpu.dirt.1, gpu.dirt.2) = (width, height);
            }
            ctx.device.write_texture(
                gpu.dirt.0,
                &TextureRegion::full(width, height),
                &dirt_texels(&mask),
                None,
            )?;
        }
        Ok(())
    }

    /// `r.post.scale`, or dynamic resolution's scale while it is on, for main and editor views
    /// below native. Capture and shadow views stay native. With TAA off a scaled view is
    /// upscaled bilinearly.
    fn render_scale(&mut self, view: &View, _frame: u64) -> Option<f32> {
        let scale = self.shared.lock().scale();
        (scale < 1.0 && matches!(view.kind, ViewKind::Main | ViewKind::Editor)).then_some(scale)
    }

    /// While dynamic resolution is on, the highest scale it may pick, so render-size targets
    /// are allocated once at that size and a step only changes the drawn rectangle (POST-18).
    /// A fixed `r.post.scale` allocates at its own size, as without this.
    fn max_render_scale(&mut self, view: &View, _frame: u64) -> Option<f32> {
        let s = self.shared.lock();
        if !s.drs_steers() || !matches!(view.kind, ViewKind::Main | ViewKind::Editor) {
            return None;
        }
        let caps = s.selected_caps();
        let (_, max) = s.stack.drs.bounds();
        Some(
            max.clamp(caps.min_scale, caps.max_scale.max(caps.min_scale))
                .min(1.0),
        )
    }

    /// Dynamic resolution and [`PostHandle::gpu_pace`] read the renderer's whole-frame GPU time
    /// while they are on.
    fn wants_gpu_frame_time(&self) -> bool {
        let s = self.shared.lock();
        s.drs_steers() || s.time_pace
    }

    fn jitter(&mut self, view: &View, frame: u64) -> Option<[f32; 2]> {
        let (taa, selected, plain) = {
            let s = self.shared.lock();
            (s.stack.taa, s.selected(), s.plain())
        };
        if plain.is_some() {
            return None;
        }
        let ratio = view.render_ratio()[0].min(view.render_ratio()[1]);
        let scaled = ratio < 1.0;
        let camera = matches!(view.kind, ViewKind::Main | ViewKind::Editor);
        let (on, phases) = match selected {
            // A temporal plugin jitters for its own history, with or without post's TAA.
            Some((i, caps)) if scaled && caps.temporal => {
                (true, self.upscalers[i].jitter_phases(taa.phases, ratio))
            }
            // Post's TAA resolves at the render size before a spatial one: native phases.
            Some(_) if scaled => (taa.enabled, taa.phases),
            _ => (taa.enabled, jitter_phases(taa.phases, ratio)),
        };
        (on && camera).then(|| jitter(frame, phases))
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow
            || graph.texture(SCENE_HDR).is_none()
            || graph.texture(OUTPUT).is_none()
            || self.gpu.is_none()
        {
            return;
        }
        // Made for the first feature that asks, so other games never compile it.
        if let Some(gpu) = &mut self.gpu
            && gpu.marks.is_none()
            && ctx.reads(POST_MARKS)
        {
            let made = marks_pipeline(ctx);
            gpu.marks = Some(made.map_err(|e| euc_rhi::report!("post: the marks are off: {e}")));
        }
        // The view's own stack: the base, the volumes that reach its camera, its own overrides
        // and the profile's rules. Captures and probes keep the base stack.
        let overrides = self.frame_overrides.get(&view.id);
        let camera_view = matches!(view.kind, ViewKind::Main | ViewKind::Editor);
        // The upscaler plugin this view uses (POST-06): only below the output size, on the
        // views a player looks through. `None` is post's own TAAU or bilinear upscale.
        let scaled = [view.width, view.height] != view.output_size();
        let plugin = if scaled && camera_view {
            self.shared.lock().selected()
        } else {
            None
        };
        // `nearest` or `bilinear`: no TAA and no sharpening either, whatever the scale (POST-35).
        let plain = if camera_view {
            self.shared.lock().plain()
        } else {
            None
        };
        let nearest = scaled && plain == Some(NEAREST);
        let taa_at_render = plugin.is_some_and(|(_, caps)| !caps.temporal);
        let no_sharpen = plain.is_some() || plugin.is_some_and(|(_, caps)| caps.sharpens);
        let stack = if camera_view && (!self.frame_volumes.is_empty() || overrides.is_some()) {
            blend_volumes(
                &self.frame_stack,
                &self.frame_volumes,
                view.position,
                overrides,
            )
        } else {
            self.frame_stack.clone()
        };
        let Some(teleported) = self.view_state(ctx.device, view) else {
            return;
        };
        let Some(state) = self.views.get_mut(&view.id) else {
            return;
        };
        let Ok(bake) = ready_lut(ctx.device, state, &stack) else {
            return;
        };
        let Some((lut, lut_size)) = state.lut else {
            return;
        };
        let (exposure_buffer, flags, params) = (state.exposure, state.flags, state.params);
        let (look, grade_params) = (state.look, state.grade_params);
        if ctx
            .device
            .write_buffer(
                params,
                0,
                &self.params_bytes(
                    &stack,
                    lut_size,
                    taa_at_render,
                    no_sharpen,
                    nearest,
                    ctx.scene.origin(),
                ),
            )
            .is_err()
        {
            return;
        }
        {
            let mut s = self.shared.lock();
            s.stats.lut_bakes += u64::from(bake);
            s.view_stacks.insert(view.id, stack.clone());
        }
        // Post materials (MAT-17): the pipelines ready this frame, and their blocks.
        let mut material_draws = self.material_draws(&stack);
        let mut material_frames = None;
        if !material_draws.is_empty() {
            let frames = self.views.get_mut(&view.id).and_then(|state| {
                if state.material_frames.is_none() {
                    state.material_frames = ctx
                        .device
                        .create_buffer(&BufferDesc::new(
                            format!("post.material_frames{}", view.id.0),
                            MAX_POST_MATERIALS as u64 * MATERIAL_FRAME_STRIDE,
                            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                        ))
                        .ok();
                }
                state.material_frames
            });
            let mut bytes = vec![0u8; material_draws.len() * MATERIAL_FRAME_STRIDE as usize];
            for (i, (_, weight)) in material_draws.iter().enumerate() {
                let at = i * MATERIAL_FRAME_STRIDE as usize;
                bytes[at..at + POST_FRAME_BYTES as usize]
                    .copy_from_slice(&post_frame_bytes(*weight));
            }
            match frames {
                Some(buffer) if ctx.device.write_buffer(buffer, 0, &bytes).is_ok() => {
                    material_frames = Some(buffer);
                }
                _ => material_draws.clear(),
            }
        }
        let Some(gpu) = &self.gpu else { return };
        let stack = &stack;
        // The scene is at the render size; TAA, bloom and the tonemap run at the output size.
        let (w, h) = (view.width, view.height);
        let [ow, oh] = view.output_size();
        let env = PassEnv {
            view_layout: ctx.view_layout,
            params,
            flags,
            exposure: exposure_buffer,
            sampler: gpu.sampler,
        };
        let shared = self.shared.clone();
        let timer = shared.lock().timer.clone();
        // Post's TAA, unless a temporal plugin takes its place or a plain upscaler drops it.
        let temporal = stack.taa.enabled
            && plain.is_none()
            && !plugin.is_some_and(|(_, caps)| caps.temporal)
            && matches!(view.kind, ViewKind::Main | ViewKind::Editor)
            && graph.texture(GBUFFER_DEPTH).is_some()
            && graph.texture(GBUFFER_MOTION).is_some();
        let reset = self.reset_frame || teleported;
        if reset && temporal {
            shared.lock().stats.history_resets += 1;
        }
        // Camera effects run on the views a player looks through, not on captures.
        let has_depth = graph.texture(GBUFFER_DEPTH).is_some();
        let dof_on = stack.dof.enabled && camera_view && has_depth;
        let mblur_on = stack.motion_blur.enabled
            && camera_view
            && has_depth
            && graph.texture(GBUFFER_MOTION).is_some();
        let lens_on = camera_view && stack.lens.pass_needed();
        // The flare and the dirt read the bloom chain's blur, so they build it without bloom.
        let bloom_on = stack.bloom.enabled && stack.bloom.intensity > 0.0;
        let bloom_levels = if bloom_on || (lens_on && stack.lens.needs_blur()) {
            let fit = (ow.min(oh) / 8).max(1).ilog2();
            let levels = stack.bloom.max_levels.min(fit).min(BLOOM_MAX_LEVELS);
            // The light chain is the same one without its first level.
            if stack.bloom.light {
                levels.saturating_sub(1).max(1)
            } else {
                levels
            }
        } else {
            0
        };
        shared.lock().stats.bloom_levels = bloom_levels;
        // The levels the quarter-size one holds: all of a light chain, all but the first of a full one.
        let lens_levels = if stack.bloom.light {
            bloom_levels
        } else {
            bloom_levels.saturating_sub(1)
        };

        // Exposure: histogram, then metering and adaptation.
        graph.create_buffer(
            HISTOGRAM,
            GraphBufferDesc {
                size: u64::from(HISTOGRAM_BINS) * 4,
            },
        );
        graph.import_buffer(EXPOSURE, exposure_buffer, AccessScope::SHADER_READ);
        let (histogram_pipe, histogram_layout) = (gpu.histogram, gpu.histogram_layout);
        let t = timer.clone();
        graph.add_pass(
            "post.histogram",
            InsertionPoint::Post,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let hdr = read(pass, SCENE_HDR);
                let hist = pass
                    .buffer(HISTOGRAM)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                Box::new(move |ctx| {
                    let (Some(hdr), Some(hist)) =
                        (texture(ctx, hdr), hist.and_then(|b| ctx.buffer(b)))
                    else {
                        return;
                    };
                    let slot = {
                        let name = ctx.pass_name().to_string();
                        t.begin(ctx.encoder, &name)
                    };
                    ctx.encoder.clear_buffer(hist, 0, None);
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("post.histogram"));
                    ctx.encoder.set_pipeline(histogram_pipe);
                    bind_view(ctx, &env);
                    ctx.bind_sequential(
                        1,
                        "post.histogram",
                        histogram_layout,
                        [
                            hdr,
                            BindingResource::buffer(hist),
                            BindingResource::buffer(env.params),
                        ],
                    );
                    ctx.encoder.dispatch(w.div_ceil(16), h.div_ceil(16), 1);
                    ctx.encoder.end_compute_pass();
                    t.end(ctx.encoder, slot);
                })
            },
        );
        let (exposure_pipe, exposure_layout) = (gpu.exposure, gpu.exposure_layout);
        let t = timer.clone();
        graph.add_pass(
            "post.exposure",
            InsertionPoint::Post,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let hist = pass
                    .buffer(HISTOGRAM)
                    .map(|b| pass.read_buffer(b, BufferRead::Storage));
                let state = pass
                    .buffer(EXPOSURE)
                    .map(|b| pass.write_buffer(b, BufferWrite::Storage));
                Box::new(move |ctx| {
                    let (Some(hist), Some(state)) = (
                        hist.and_then(|b| ctx.buffer(b)),
                        state.and_then(|b| ctx.buffer(b)),
                    ) else {
                        return;
                    };
                    let words: Vec<u8> =
                        [0u32, u32::from(reset), 0, bloom_levels | lens_levels << 8]
                            .iter()
                            .flat_map(|v| v.to_le_bytes())
                            .collect();
                    ctx.encoder.update_buffer(env.flags, 0, &words);
                    let slot = {
                        let name = ctx.pass_name().to_string();
                        t.begin(ctx.encoder, &name)
                    };
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("post.exposure"));
                    ctx.encoder.set_pipeline(exposure_pipe);
                    bind_view(ctx, &env);
                    ctx.bind_sequential(
                        1,
                        "post.exposure",
                        exposure_layout,
                        [
                            BindingResource::buffer(hist),
                            BindingResource::buffer(state),
                            BindingResource::buffer(env.params),
                            BindingResource::buffer(env.flags),
                        ],
                    );
                    ctx.encoder.dispatch(1, 1, 1);
                    ctx.encoder.end_compute_pass();
                    t.end(ctx.encoder, slot);
                })
            },
        );

        // TAA into the history pair; its current half is the anti-aliased HDR.
        let taa_current = format!("{TAA_HISTORY}.current");
        let mut color_source = SCENE_HDR.to_string();
        if temporal {
            // At the output size, or at the render size before a spatial plugin.
            // At the render size it is a render-size texture: allocated at the view's largest
            // render scale, so dynamic resolution keeps it (POST-18).
            let hist_desc = |format| {
                if taa_at_render {
                    view.render_desc(format)
                } else {
                    GraphTextureDesc::new(ow, oh, format)
                }
            };
            // Compact where the device draws to it, unless the history-length debug view reads
            // the packed length from its alpha (POST-23) or a test forced the full format.
            let compact = gpu.taa_compact
                && stack.debug != PostDebug::History
                && !self.shared.lock().full_taa_history;
            let color_format = if compact {
                TAA_COMPACT_FORMAT
            } else {
                Format::Rgba16Float
            };
            let history = graph.history_texture(view.id, TAA_HISTORY, hist_desc(color_format));
            let depth_history = graph.history_texture(view.id, TAA_AUX, hist_desc(TAA_AUX_FORMAT));
            // The thin-feature lock, at native resolution and under render scale (POST-14),
            // unless `r.post.taa_lock_native` is off and this view renders at its output size:
            // then no lock pair is made (POST-17).
            let lock_history = taa_keeps_lock(stack, [w, h], [ow, oh])
                .then(|| graph.history_texture(view.id, TAA_LOCK, hist_desc(TAA_LOCK_FORMAT)));
            let keeps_lock = lock_history.is_some();
            let taa_pipe = match (lock_history.is_some(), compact) {
                (true, true) => gpu.taa,
                (true, false) => gpu.taa_full,
                (false, true) => gpu.taa_nolock,
                (false, false) => gpu.taa_nolock_full,
            };
            let (taa_layout, dummy) = (gpu.taa_layout, gpu.dummy);
            let drops = self.frame_drops.len() as u32;
            let t = timer.clone();
            graph.add_pass(
                "post.taa",
                InsertionPoint::Post,
                PassKind::Raster,
                move |pass| {
                    let inputs = [
                        read(pass, SCENE_HDR),
                        read(pass, GBUFFER_DEPTH),
                        read(pass, GBUFFER_MOTION),
                    ];
                    let reactive = read(pass, REACTIVE_MASK);
                    // What tells a thin feature of a surface from one of the light on it. Read
                    // only where a lock is kept, as each lives on until this pass.
                    let surface = keeps_lock
                        .then(|| [GBUFFER_ALBEDO, GBUFFER_EMISSIVE].map(|name| read(pass, name)));
                    let previous = pass.read_texture(history.previous, TextureRead::Sampled);
                    let previous_depth =
                        pass.read_texture(depth_history.previous, TextureRead::Sampled);
                    if let Some(b) = pass.buffer(EXPOSURE) {
                        pass.read_buffer(b, BufferRead::Storage);
                    }
                    pass.color_target(0, history.current, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    pass.color_target(
                        1,
                        depth_history.current,
                        LoadOp::Clear([0.0; 4]),
                        StoreOp::Store,
                    );
                    let previous_lock = lock_history.map(|lock| {
                        pass.color_target(2, lock.current, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                        pass.read_texture(lock.previous, TextureRead::Sampled)
                    });
                    Box::new(move |ctx| {
                        let mut resources: Vec<BindingResource> = Vec::with_capacity(13);
                        for input in inputs {
                            let Some(r) = texture(ctx, input) else { return };
                            resources.push(r);
                        }
                        let (Some(prev), Some(prev_depth)) = (
                            texture(ctx, Some(previous)),
                            texture(ctx, Some(previous_depth)),
                        ) else {
                            return;
                        };
                        let valid = !reset
                            && ctx.resources.history_valid(previous)
                            && ctx.resources.history_valid(previous_depth);
                        // A lock pair made this frame (the setting turned on, or render scale
                        // left native) starts empty: the zero dummy, never last frame's
                        // garbage, and the colour history carries on (POST-17).
                        let (prev_lock, lock_valid) = match previous_lock {
                            Some(lock) if valid && ctx.resources.history_valid(lock) => {
                                let Some(r) = texture(ctx, Some(lock)) else {
                                    return;
                                };
                                (r, true)
                            }
                            _ => (BindingResource::Texture(dummy), false),
                        };
                        let reactive = texture(ctx, reactive);
                        let surface = match surface.map(|s| s.map(|name| texture(ctx, name))) {
                            Some([Some(albedo), Some(emissive)]) => Some([albedo, emissive]),
                            _ => None,
                        };
                        // Bit 1: last frame's lock, packed in the aux history, counts. Bit 2: the
                        // colour history is compact, so TAA rounds its writes (POST-23). Bit 3: the base
                        // colour and emitted light are bound (POST-38). Bits 4 to 7: how many
                        // balls drop their history (POST-44).
                        let words: Vec<u8> = [
                            u32::from(valid)
                                | (u32::from(lock_valid) << 1)
                                | (u32::from(compact) << 2)
                                | (u32::from(surface.is_some()) << 3)
                                | (drops << 4),
                            u32::from(reset),
                            u32::from(reactive.is_some()),
                        ]
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect();
                        ctx.encoder.update_buffer(env.flags, 0, &words);
                        resources.extend([
                            prev,
                            prev_depth,
                            reactive.unwrap_or(BindingResource::Texture(dummy)),
                            BindingResource::Sampler(env.sampler),
                            BindingResource::buffer(env.exposure),
                            BindingResource::buffer(env.params),
                            BindingResource::buffer(env.flags),
                            prev_lock,
                        ]);
                        let none = [(); 2].map(|()| BindingResource::Texture(dummy));
                        resources.extend(surface.unwrap_or(none));
                        let slot = {
                            let name = ctx.pass_name().to_string();
                            t.begin(ctx.encoder, &name)
                        };
                        draw_fullscreen(ctx, &env, taa_pipe, taa_layout, resources);
                        t.end(ctx.encoder, slot);
                    })
                },
            );
            color_source = taa_current.clone();
        }
        if let Some((index, _)) = plugin {
            graph.create_texture(UPSCALED, GraphTextureDesc::new(ow, oh, Format::Rgba16Float));
            let has = |name: &str| graph.texture(name).is_some().then(|| name.to_string());
            let inputs = UpscaleInputs {
                view: view.id,
                color: color_source.clone(),
                depth: has(GBUFFER_DEPTH),
                motion: has(GBUFFER_MOTION),
                reactive: has(REACTIVE_MASK),
                exposure: exposure_buffer,
                exposure_name: EXPOSURE,
                jitter_px: view.jitter,
                camera_cut: reset,
                render_size: [w, h],
                output_size: [ow, oh],
                sharpness: stack.access.sharpen.clamp(0.0, 1.0),
            };
            let upscaler = &mut self.upscalers[index];
            upscaler.add_passes(ctx.device, graph, &inputs, UPSCALED);
            shared.lock().active_upscaler = upscaler.name();
            color_source = UPSCALED.to_string();
        } else if !temporal && (w, h) != (ow, oh) {
            graph.create_texture(UPSCALED, GraphTextureDesc::new(ow, oh, Format::Rgba16Float));
            let pipe = if nearest {
                gpu.upscale_nearest
            } else {
                gpu.upscale
            };
            let layout = gpu.bloom_layout;
            if let Some(name) = plain {
                shared.lock().active_upscaler = name;
            }
            let t = timer.clone();
            graph.add_pass(
                "post.upscale",
                InsertionPoint::Post,
                PassKind::Raster,
                move |pass| {
                    let src = read(pass, SCENE_HDR);
                    if let Some(b) = pass.buffer(EXPOSURE) {
                        pass.read_buffer(b, BufferRead::Storage);
                    }
                    if let Some(dst) = pass.texture(UPSCALED) {
                        pass.color_target(0, dst, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    }
                    Box::new(move |ctx| {
                        let Some(src) = texture(ctx, src) else { return };
                        let slot = {
                            let name = ctx.pass_name().to_string();
                            t.begin(ctx.encoder, &name)
                        };
                        draw_fullscreen(
                            ctx,
                            &env,
                            pipe,
                            layout,
                            vec![
                                src,
                                BindingResource::Sampler(env.sampler),
                                BindingResource::buffer(env.exposure),
                                BindingResource::buffer(env.params),
                            ],
                        );
                        t.end(ctx.encoder, slot);
                    })
                },
            );
            color_source = UPSCALED.to_string();
        }

        // What the capture of [`Stage::PostUpscale`] copies: the image before the camera effects.
        let upscaled_source = color_source.clone();
        let hdr_desc = GraphTextureDesc::new(ow, oh, Format::Rgba16Float);

        // Depth of field: half-resolution prefilter and gather, composited over the sharp image.
        if dof_on {
            let (hw, hh) = ((ow / 2).max(1), (oh / 2).max(1));
            let half = GraphTextureDesc::new(hw, hh, Format::Rgba16Float);
            graph.create_texture("post.dof.half", half);
            graph.create_texture("post.dof.blur", half);
            graph.create_texture(DOF_COLOR, hdr_desc);
            let layout = gpu.dof_layout;
            let depth = || Bind::Graph(GBUFFER_DEPTH.to_string());
            effect_pass(
                graph,
                "post.dof.prefilter",
                env,
                &timer,
                gpu.dof_prefilter,
                layout,
                vec![
                    Bind::Graph(color_source.clone()),
                    depth(),
                    Bind::Fixed(gpu.dummy),
                    Bind::Sampler,
                    Bind::Params,
                ],
                "post.dof.half",
            );
            effect_pass(
                graph,
                "post.dof.blur",
                env,
                &timer,
                gpu.dof_blur,
                layout,
                vec![
                    Bind::Graph("post.dof.half".into()),
                    depth(),
                    Bind::Fixed(gpu.dummy),
                    Bind::Sampler,
                    Bind::Params,
                ],
                "post.dof.blur",
            );
            effect_pass(
                graph,
                "post.dof.composite",
                env,
                &timer,
                gpu.dof_composite,
                layout,
                vec![
                    Bind::Graph(color_source.clone()),
                    depth(),
                    Bind::Graph("post.dof.blur".into()),
                    Bind::Sampler,
                    Bind::Params,
                ],
                DOF_COLOR,
            );
            color_source = DOF_COLOR.to_string();
        }

        // Motion blur: blur vectors, tile and neighbour maxima, then the gather.
        if mblur_on {
            let (tw, th) = (ow.div_ceil(MOTION_TILE), oh.div_ceil(MOTION_TILE));
            let vectors = GraphTextureDesc::new(ow, oh, Format::Rg16Float);
            let tiles = GraphTextureDesc::new(tw, th, Format::Rg16Float);
            graph.create_texture("post.mblur.velocity", vectors);
            graph.create_texture("post.mblur.tiles", tiles);
            graph.create_texture("post.mblur.neighbors", tiles);
            graph.create_texture(MOTION_BLUR_COLOR, hdr_desc);
            let layout = gpu.mblur_layout;
            let depth = || Bind::Graph(GBUFFER_DEPTH.to_string());
            let dummy = Bind::Fixed(gpu.dummy);
            let tail = [Bind::Sampler, Bind::Params];
            let steps = [
                (
                    "post.mblur.velocity",
                    gpu.mblur_velocity,
                    [
                        dummy.clone(),
                        depth(),
                        Bind::Graph(GBUFFER_MOTION.into()),
                        dummy.clone(),
                    ],
                    "post.mblur.velocity",
                ),
                (
                    "post.mblur.tiles",
                    gpu.mblur_tiles,
                    [
                        dummy.clone(),
                        depth(),
                        Bind::Graph("post.mblur.velocity".into()),
                        dummy.clone(),
                    ],
                    "post.mblur.tiles",
                ),
                (
                    "post.mblur.neighbors",
                    gpu.mblur_neighbors,
                    [
                        dummy.clone(),
                        depth(),
                        Bind::Graph("post.mblur.tiles".into()),
                        dummy.clone(),
                    ],
                    "post.mblur.neighbors",
                ),
                (
                    "post.mblur.gather",
                    gpu.mblur,
                    [
                        Bind::Graph(color_source.clone()),
                        depth(),
                        Bind::Graph("post.mblur.velocity".into()),
                        Bind::Graph("post.mblur.neighbors".into()),
                    ],
                    MOTION_BLUR_COLOR,
                ),
            ];
            for (name, pipeline, head, target) in steps {
                let binds = head.into_iter().chain(tail.iter().cloned()).collect();
                effect_pass(graph, name, env, &timer, pipeline, layout, binds, target);
            }
            color_source = MOTION_BLUR_COLOR.to_string();
        }

        // Bloom: downsample chain, upsample back up, composite at full resolution.
        let mut graded_source = color_source.clone();
        let mut blur_source = None;
        if bloom_levels > 0 {
            let light = stack.bloom.light;
            let first_shift = if light { 2 } else { 1 };
            let names: Vec<String> = (0..bloom_levels)
                .map(|i| format!("post.bloom.{i}"))
                .collect();
            for (i, name) in names.iter().enumerate() {
                let down = i + first_shift;
                let (lw, lh) = ((ow >> down).max(1), (oh >> down).max(1));
                graph.create_texture(name, GraphTextureDesc::new(lw, lh, Format::Rgba16Float));
            }
            // The quarter-size level, where there is one, is the blur the flare and the dirt read.
            blur_source = Some(if light {
                let (lw, lh) = ((ow >> 2).max(1), (oh >> 2).max(1));
                let desc = GraphTextureDesc::new(lw, lh, Format::Rgba16Float);
                graph.create_texture(BLOOM_SOFT, desc);
                BLOOM_SOFT.to_string()
            } else {
                names[names.len().min(2) - 1].clone()
            });
            let first = if light {
                gpu.bloom_light[0]
            } else {
                gpu.down_first
            };
            let (layout, pipes) = (gpu.bloom_layout, (first, gpu.down, gpu.up));
            let mut steps: Vec<(String, String, String, PipelineHandle, bool)> = Vec::new();
            for i in 0..bloom_levels as usize {
                let src = if i == 0 {
                    color_source.clone()
                } else {
                    names[i - 1].clone()
                };
                let pipe = if i == 0 { pipes.0 } else { pipes.1 };
                steps.push((
                    format!("post.bloom.down{i}"),
                    src,
                    names[i].clone(),
                    pipe,
                    false,
                ));
            }
            // A light chain's first level is blurred once more after the chain has read it, and the
            // smaller levels are added to that.
            if light {
                let (src, dst) = (names[0].clone(), BLOOM_SOFT.to_string());
                let name = "post.bloom.soften".to_string();
                steps.push((name, src, dst, gpu.bloom_light[2], false));
            }
            for i in (0..bloom_levels as usize - 1).rev() {
                let dst = if light && i == 0 {
                    BLOOM_SOFT.to_string()
                } else {
                    names[i].clone()
                };
                steps.push((
                    format!("post.bloom.up{i}"),
                    names[i + 1].clone(),
                    dst,
                    pipes.2,
                    true,
                ));
            }
            for (pass_name, src, dst, pipe, additive) in steps {
                let t = timer.clone();
                graph.add_pass(
                    &pass_name,
                    InsertionPoint::Post,
                    PassKind::Raster,
                    move |pass| {
                        let src = read(pass, &src);
                        if let Some(b) = pass.buffer(EXPOSURE) {
                            pass.read_buffer(b, BufferRead::Storage);
                        }
                        let load = if additive {
                            LoadOp::Load
                        } else {
                            LoadOp::Clear([0.0; 4])
                        };
                        if let Some(dst) = pass.texture(&dst) {
                            pass.color_target(0, dst, load, StoreOp::Store);
                        }
                        Box::new(move |ctx| {
                            let Some(src) = texture(ctx, src) else { return };
                            let slot = {
                                let name = ctx.pass_name().to_string();
                                t.begin(ctx.encoder, &name)
                            };
                            draw_fullscreen(
                                ctx,
                                &env,
                                pipe,
                                layout,
                                vec![
                                    src,
                                    BindingResource::Sampler(env.sampler),
                                    BindingResource::buffer(env.exposure),
                                    BindingResource::buffer(env.params),
                                ],
                            );
                            t.end(ctx.encoder, slot);
                        })
                    },
                );
            }
        }
        if bloom_levels > 0 && bloom_on {
            graph.create_texture(
                POST_COLOR,
                GraphTextureDesc::new(ow, oh, Format::Rgba16Float),
            );
            let composite = if stack.bloom.light {
                gpu.bloom_light[1]
            } else {
                gpu.composite
            };
            let composite_layout = gpu.composite_layout;
            let scene_name = color_source.clone();
            let first = if stack.bloom.light {
                BLOOM_SOFT.to_string()
            } else {
                "post.bloom.0".to_string()
            };
            let t = timer.clone();
            graph.add_pass(
                "post.bloom.composite",
                InsertionPoint::Post,
                PassKind::Raster,
                move |pass| {
                    let scene = read(pass, &scene_name);
                    let bloom = read(pass, &first);
                    if let Some(out) = pass.texture(POST_COLOR) {
                        pass.color_target(0, out, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    }
                    Box::new(move |ctx| {
                        let (Some(scene), Some(bloom)) = (texture(ctx, scene), texture(ctx, bloom))
                        else {
                            return;
                        };
                        let slot = {
                            let name = ctx.pass_name().to_string();
                            t.begin(ctx.encoder, &name)
                        };
                        draw_fullscreen(
                            ctx,
                            &env,
                            composite,
                            composite_layout,
                            vec![
                                scene,
                                bloom,
                                BindingResource::Sampler(env.sampler),
                                BindingResource::buffer(env.params),
                                BindingResource::buffer(env.flags),
                            ],
                        );
                        t.end(ctx.encoder, slot);
                    })
                },
            );
            graded_source = POST_COLOR.to_string();
        }

        // Lens effects on the bloomed HDR: chromatic aberration, flare, dirt, vignette.
        if lens_on {
            graph.create_texture(LENS_COLOR, hdr_desc);
            let blur = match blur_source {
                Some(name) => Bind::Graph(name),
                None => Bind::Fixed(gpu.dummy),
            };
            effect_pass(
                graph,
                "post.lens",
                env,
                &timer,
                gpu.lens,
                gpu.lens_layout,
                vec![
                    Bind::Graph(graded_source.clone()),
                    blur,
                    Bind::Fixed(gpu.dirt.0),
                    Bind::Sampler,
                    Bind::Exposure,
                    Bind::Params,
                    Bind::Flags,
                ],
                LENS_COLOR,
            );
            graded_source = LENS_COLOR.to_string();
        }

        // Post materials, in the stack's order, each over the image so far.
        if let (Some(frames), Some(mat)) = (material_frames, gpu.materials) {
            let has_depth = graph.texture(GBUFFER_DEPTH).is_some();
            for (i, (draw, _)) in material_draws.iter().copied().enumerate() {
                let target = format!("{MATERIAL_COLOR}.{i}");
                graph.create_texture(&target, hdr_desc);
                let source = graded_source.clone();
                let out = target.clone();
                let t = timer.clone();
                let offset = i as u64 * MATERIAL_FRAME_STRIDE;
                graph.add_pass(
                    &target,
                    InsertionPoint::Post,
                    PassKind::Raster,
                    move |pass| {
                        let color = read(pass, &source);
                        let depth = if has_depth {
                            read(pass, GBUFFER_DEPTH)
                        } else {
                            None
                        };
                        if let Some(dst) = pass.texture(&out) {
                            pass.color_target(0, dst, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                        }
                        Box::new(move |ctx| {
                            let Some(color) = texture(ctx, color) else {
                                return;
                            };
                            let depth = match depth {
                                Some(depth) => match texture(ctx, Some(depth)) {
                                    Some(depth) => depth,
                                    None => return,
                                },
                                None => BindingResource::Texture(mat.no_depth),
                            };
                            if ctx.view_uniforms().is_none() || !ctx.begin_render_pass() {
                                return;
                            }
                            let slot = {
                                let name = ctx.pass_name().to_string();
                                t.begin(ctx.encoder, &name)
                            };
                            ctx.encoder.set_pipeline(draw.pipeline);
                            bind_view(ctx, &env);
                            ctx.bind_sequential(
                                1,
                                "post.material.inputs",
                                mat.inputs_layout,
                                [color, depth, BindingResource::Sampler(env.sampler)],
                            );
                            ctx.bind_sequential(
                                2,
                                "post.material.frame",
                                mat.frame_layout,
                                [BindingResource::Buffer {
                                    buffer: frames,
                                    offset,
                                    size: Some(POST_FRAME_BYTES),
                                }],
                            );
                            ctx.encoder.set_bind_group(3, draw.bind_group);
                            ctx.encoder.draw(3, 1, 0, 0);
                            ctx.end_render_pass();
                            t.end(ctx.encoder, slot);
                        })
                    },
                );
                graded_source = target;
            }
        }

        // The grading LUT: baked by one compute dispatch when the grade changed, read as it is
        // otherwise.
        let lut_state = if bake {
            TextureState::Undefined
        } else {
            TextureState::ShaderRead
        };
        graph.import_texture(GRADE_LUT, lut, lut_state);
        if bake {
            let (pipeline, layout) = (gpu.bake, gpu.bake_layout);
            let sampler = gpu.sampler;
            let t = timer.clone();
            graph.add_pass(
                "post.lut_bake",
                InsertionPoint::Post,
                PassKind::Compute { async_ok: false },
                move |pass| {
                    let target = pass
                        .texture(GRADE_LUT)
                        .map(|t| pass.write_texture(t, TextureWrite::Storage));
                    Box::new(move |ctx| {
                        let Some(target) = target.and_then(|t| ctx.texture(t)) else {
                            return;
                        };
                        let slot = {
                            let name = ctx.pass_name().to_string();
                            t.begin(ctx.encoder, &name)
                        };
                        ctx.encoder
                            .begin_compute_pass(&ComputePassDesc::new("post.lut_bake"));
                        ctx.encoder.set_pipeline(pipeline);
                        ctx.bind_sequential(
                            0,
                            "post.lut_bake",
                            layout,
                            [
                                BindingResource::Texture(target),
                                BindingResource::Texture(look),
                                BindingResource::Sampler(sampler),
                                BindingResource::buffer(grade_params),
                            ],
                        );
                        let groups = lut_size.div_ceil(4);
                        ctx.encoder.dispatch(groups, groups, groups);
                        ctx.encoder.end_compute_pass();
                        t.end(ctx.encoder, slot);
                    })
                },
            );
        }

        if let Some(light) = graph.texture(&graded_source) {
            graph.alias_texture(POST_LIGHT, light);
        }

        if let Some(Ok(marks)) = gpu.marks.filter(|_| ctx.reads(POST_MARKS)) {
            let env = MarksEnv {
                view: env,
                pipeline: marks.0,
                layout: marks.1,
                scene_group: ctx.scene_group,
                dummy: gpu.dummy,
            };
            marks_pass(graph, view, env, reset, timer.clone());
        }

        // Exposure, grade and tonemap into the view's output, and into a picture of its own when
        // a feature asks for one: the graph drops whichever nothing uses.
        let [width, height] = view.output_size();
        let graded = ctx.reads(POST_GRADED);
        if graded {
            let desc = GraphTextureDesc::new(width, height, ctx.output_format);
            graph.create_texture(POST_GRADED, desc);
        }
        let targets = [
            ("post.tonemap", OUTPUT),
            ("post.tonemap_graded", POST_GRADED),
        ];
        let timed = matches!(view.kind, ViewKind::Main) && shared.lock().time_pace;
        let megapixels = (width as f32 * height as f32) / 1.0e6;
        for (name, target) in targets.into_iter().take(1 + usize::from(graded)) {
            let work = last_step_work(name, [width, height], stack, no_sharpen);
            let (tonemap, tonemap_layout) = (gpu.tonemap, gpu.tonemap_layout);
            let t = timer.clone();
            let source = graded_source.clone();
            graph.add_pass(name, InsertionPoint::Post, PassKind::Raster, move |pass| {
                let color = read(pass, &source);
                let lut = read(pass, GRADE_LUT);
                if let Some(b) = pass.buffer(EXPOSURE) {
                    pass.read_buffer(b, BufferRead::Storage);
                }
                if let Some(out) = pass.texture(target) {
                    let clear = LoadOp::Clear([0.0, 0.0, 0.0, 1.0]);
                    pass.color_target(0, out, clear, StoreOp::Store);
                }
                Box::new(move |ctx| {
                    let (Some(color), Some(lut)) = (texture(ctx, color), texture(ctx, lut)) else {
                        return;
                    };
                    let slot = {
                        let name = ctx.pass_name().to_string();
                        t.begin(ctx.encoder, &name)
                    };
                    draw_fullscreen(
                        ctx,
                        &env,
                        tonemap,
                        tonemap_layout,
                        vec![
                            color,
                            lut,
                            BindingResource::Sampler(env.sampler),
                            BindingResource::buffer(env.exposure),
                            BindingResource::buffer(env.params),
                        ],
                    );
                    t.end(ctx.encoder, slot);
                    t.resolve(ctx.encoder);
                    if timed {
                        t.read_clock(ctx.encoder, slot, megapixels, work);
                    }
                })
            });
        }

        // Copies of requested stages.
        let stages = shared.lock().captures.clone();
        if stages.is_empty() {
            return;
        }
        let names: Vec<(Stage, String)> = stages
            .into_iter()
            .map(|stage| {
                let name = match stage {
                    Stage::PreUpscale => SCENE_HDR.to_string(),
                    Stage::PostUpscale => upscaled_source.clone(),
                    Stage::PreGrade => graded_source.clone(),
                    Stage::Final => OUTPUT.to_string(),
                };
                (stage, name)
            })
            .collect();
        let view_id = view.id;
        graph.add_pass(
            "post.capture",
            InsertionPoint::Post,
            PassKind::Copy,
            move |pass| {
                // A render-size stage is copied from the rectangle drawn this frame (POST-18).
                let sources: Vec<(Stage, Option<GraphTexture>, Option<[u32; 2]>)> = names
                    .iter()
                    .map(|(stage, name)| {
                        let texture = pass.texture(name);
                        let drawn = texture
                            .and_then(|t| pass.texture_desc(t))
                            .map(|d| d.drawn_size());
                        (
                            *stage,
                            texture.map(|t| pass.read_texture(t, TextureRead::Copy)),
                            drawn,
                        )
                    })
                    .collect();
                pass.side_effect();
                Box::new(move |ctx| {
                    for (stage, source, drawn) in sources {
                        let Some(src) = source.and_then(|t| ctx.texture(t)) else {
                            continue;
                        };
                        let Some(desc) = ctx.device.texture_desc(src) else {
                            continue;
                        };
                        // The copy is as large as the source, so a dynamic-resolution step
                        // allocates nothing; the drawn rectangle is copied and read back.
                        let [w, h] = drawn.unwrap_or([desc.extent[0], desc.extent[1]]);
                        let [w, h] = [w.min(desc.extent[0]), h.min(desc.extent[1])];
                        let mut s = shared.lock();
                        let key = (view_id, stage, desc.format);
                        let existing = s.capture_copies.get(&key).copied();
                        let target = match existing {
                            Some(t)
                                if ctx.device.texture_desc(t).is_some_and(|d| {
                                    d.extent == desc.extent && d.format == desc.format
                                }) =>
                            {
                                t
                            }
                            _ => {
                                if let Some(old) = existing {
                                    ctx.device.destroy_texture(old);
                                }
                                let copy = TextureDesc::d2(
                                    format!("post.capture.{stage:?}"),
                                    desc.extent[0],
                                    desc.extent[1],
                                    desc.format,
                                    TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
                                );
                                let Ok(t) = ctx.device.create_texture(&copy) else {
                                    continue;
                                };
                                s.capture_copies.insert(key, t);
                                t
                            }
                        };
                        s.captured.insert((view_id, stage), (target, [w, h]));
                        drop(s);
                        let region = TextureRegion::full(w, h);
                        ctx.encoder.copy_texture(src, &region, target, &region);
                    }
                })
            },
        );
    }

    fn settings(&self) -> &'static [&'static str] {
        SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        self.shared.lock().stack.apply_setting(key, value)
    }

    fn set_quality(&mut self, tier: QualityTier) {
        self.shared.lock().stack.set_quality(tier);
    }

    fn counters(&self) -> Vec<(&'static str, u64)> {
        let stats = self.shared.lock().stats;
        vec![
            ("post.history_resets", stats.history_resets),
            ("post.lut_bakes", stats.lut_bakes),
            ("post.bloom_levels", u64::from(stats.bloom_levels)),
        ]
    }
}

/// The top-left `width` by `height` texels of a read-back texture.
fn crop(data: TextureData, width: u32, height: u32) -> TextureData {
    if (width, height) == (data.width, data.height) || data.width == 0 || data.height == 0 {
        return data;
    }
    let (width, height) = (width.min(data.width), height.min(data.height));
    let texel = data.bytes.len() / (data.width as usize * data.height as usize);
    let row = data.width as usize * texel;
    let bytes = data
        .bytes
        .chunks_exact(row)
        .take(height as usize)
        .flat_map(|r| &r[..width as usize * texel])
        .copied()
        .collect();
    TextureData {
        width,
        height,
        bytes,
        ..data
    }
}
