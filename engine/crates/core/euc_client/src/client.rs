//! The client a game runs in: its window, GPU device and swapchain, the renderer with the
//! standard features, the player's settings, input and sound, and the frame's clock.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use euc_asset_pipeline::{Content, ContentSource};
use euc_audio::{AudioConfig, MixSettings};
use euc_diagnostics::{
    CaptureError, CaptureInfo, CaptureSession, CaptureSettings, MetricRegistry, Metrics,
    OverlayPageId, OverlaySettings,
};
use euc_io::IoSettings;
use euc_kernel::pie::PieLink;
use euc_kernel::{
    AppDesc, FramePacer, JobMode, JobSystem, LatencyLog, LatencyMarkers, LatencyPoint, Pacing,
    TimeFlow,
};
use euc_math::{Quat, WorldPos};
use euc_memory::{FrameOwner, MemorySystem};
use euc_platform::a11y::ScreenReaderBridge;
#[cfg(target_arch = "wasm32")]
use euc_platform::page::{self, PageRequests};
use euc_platform::page::{MouseLook, PageEvent, PagePause};
use euc_platform::speech::Speech;
use euc_platform::{
    canvas_drawing_size, capped_output_size, capped_pixel_ratio, known_dir, monitors, now_ns,
    window_attributes, window_drawing_size, DeviceId, DeviceKind, DisplaySettings, KnownDir,
    MonitorInfo, PointerKind, RawInputEvent, RawInputKind, Side, WindowDesc, WindowMode,
};
use euc_reflect::settings::{SettingValue, Tier};
use euc_renderer::{
    FrameInput, PipelineKind, Renderer, RendererDesc, RendererSettings, View, ViewFade, ViewId,
    ViewTarget,
};
use euc_rhi::{
    Device, DeviceDesc, DeviceLostInfo, Enlarger, FallbackLatency, Format, Instance, InstanceDesc,
    LatencyProvider, LatencyReport, RhiError, RhiSettings, StagingTelemetry, Swapchain,
    SwapchainDesc, Texture,
};
use euc_settings::{
    renderer_tier, start_device_facts, AutoQuality, FrameCap, FrameTime, Page, PendingFacts,
    PlayerSettings, PlayerSettingsDesc, QualityLadder, QualityNote, RebindProgress, ScreenCommand,
    ScreenEffect, ScreenState,
};
use euc_telemetry::TelemetryClient;
use euc_ui::{A11yTracker, ReactiveCx, Rect, UiFrameOutput, UiTree, SCREEN_READER_KEY};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;
#[cfg(not(target_arch = "wasm32"))]
use winit::window::{CursorGrabMode, Fullscreen};

#[cfg(not(target_arch = "wasm32"))]
use crate::adapters::{adapter_list, named_first, Tries, PROVEN_FRAMES};
use crate::audio::{Audio, HearShot, Hearing};
use crate::features::{check_pipeline, Features};
use crate::input::FIXED_STEP_NS;
use crate::input::{Input, InputDesc, PLAYER};
use crate::loading::{built_together, LoadingHook};
use crate::narration::Narration;
#[cfg(not(target_arch = "wasm32"))]
use crate::opening::{Opening, Polled};
use crate::overlay::Overlay;
use crate::play::WindowPlay;
use crate::slow_motion::{SlowedBuses, SlowsWithGame};
use crate::telemetry::{forward_settings, open_telemetry, telemetry_settings};

/// The view a window frame draws.
pub const WINDOW_VIEW: ViewId = ViewId(0);
/// The view an offscreen frame draws and [`Client::render`] captures. It is not the window's,
/// so the temporal passes keep one view's history.
pub const OFFSCREEN_VIEW: ViewId = ViewId(1);
/// The longest frame [`Client::begin_frame`] reports, in seconds, so a stall does not throw
/// the game forward.
pub const MAX_FRAME_S: f32 = 0.1;

/// A screenshot the client takes itself: frame `frame` of the run, counting from 0, saved to
/// `path` (`--shot PATH@FRAME`, KERN-20).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameShot {
    pub path: PathBuf,
    pub frame: u64,
}

/// The frames `--film` draws before each picture ([`ClientDesc::shot_warm`]): enough for
/// temporal anti-aliasing to settle after the frames that were not drawn.
pub const FILM_WARM: u32 = 8;

/// Reports a window frame's error once while it repeats, and forgets it after a frame that
/// rendered (the #908 review's G3).
fn frame_result(
    said: &mut Option<String>,
    program: &str,
    result: Result<(), euc_renderer::RenderError>,
) {
    match result {
        Ok(()) => *said = None,
        Err(e) => {
            let message = e.to_string();
            if said.as_deref() != Some(message.as_str()) {
                report!("{program}: frame: {message}");
                *said = Some(message);
            }
        }
    }
}

/// The game's folder for log files; empty for the platform's (PLAT-49).
const LOG_DIR_KEY: &str = "diag.log_dir";

/// The materials' draws in a frame past which the client says so (REND-68).
#[cfg(feature = "world")]
const MANY_MATERIAL_DRAWS: u64 = 4_000;

/// Frames after a settings change before [`Client::tell_lighting`] looks at the view.
#[cfg(feature = "world")]
const LIGHTING_SETTLES: u64 = 8;

/// How long a client waits for its renderer's pipelines before it says so (REND-47).
const UNREADY_REPORT_NS: u64 = 10_000_000_000;

/// How a game's client starts.
pub struct ClientDesc {
    /// The window's title.
    pub title: String,
    /// The program's name, such as `rooftop-run`: the folder the player's settings are saved
    /// in, the package the first-launch warm-up checks, the GPU device's label, and what
    /// messages on stderr start with.
    pub program: String,
    /// The window's inner size in logical pixels, unless `display` picks one.
    pub width: u32,
    pub height: u32,
    /// Open the window as the player's display settings say (mode, monitor and resolution).
    /// False keeps a window of `width` by `height`, as a `--size` flag or a screenshot run asks.
    pub display: bool,
    /// Whether the window opens full screen, for a game that keeps that choice itself, such as
    /// on a settings page of its own: it holds from the first loading picture (KERN-61).
    /// `Some(true)` fills the screen (exclusively, or on another monitor, only where `display`
    /// is on and the player's display settings say so), `Some(false)` opens a window, and
    /// `None`, the default, does as `display` says. `--size` and a screenshot run clear it, and
    /// a page ignores it.
    pub fullscreen: Option<bool>,
    /// A screenshot run: draw offscreen, so frames can be captured, never capture the cursor,
    /// keep the player's settings at their defaults in memory, and leave gamepads and sound off.
    pub offscreen: bool,
    /// Play no sound.
    pub silent: bool,
    /// The rows of the engine's Settings screen the game honours. Rows left out read as unset,
    /// so their modules keep the defaults in their settings files. It also carries the game's
    /// saved values (`with_game_values`, usually from `euc_settings::game_values!`): rows with
    /// no player scope take them, and untiered player rows start at them (SET-11).
    pub settings: PlayerSettingsDesc,
    /// The game's input actions and contexts.
    pub input: InputDesc,
    /// The audio engine's configuration.
    pub audio: AudioConfig,
    /// Where the game's content comes from ([`crate::content_source`] finds it). `None` for a
    /// game that loads none.
    pub content: Option<ContentSource>,
    /// The key the game's content package must be signed with (IO-37):
    /// `desc.content_key = euc_client::content_key!();`. With one, the game starts only on a
    /// package signed with it, on every route, and a content folder is refused; nothing at run
    /// time turns that off. `None`, as in a run from cargo, checks no signature.
    pub content_key: Option<crate::ContentKey>,
    /// The content paths a browser build fetches before the game starts, when its package is in
    /// range chunks (the `web-client` cook, IO-17): each path comes with everything it needs, as
    /// the cook's dependency index records it, and the rest is fetched as it is read. Empty
    /// fetches the whole package first, or as much of it, from the start of its data, as the
    /// game's `io.web_chunk_budget_mb` holds; a named start set larger than that budget stops the
    /// start, naming the setting (IO-21). A path the package lacks stops the start with its name.
    /// Native builds read their package from disk and ignore it.
    pub start_content: Vec<String>,
    /// The render pipeline: `Deferred` for a 3D world with the world features, unless the
    /// game's saved `r.pipeline` says `visbuffer`; `VisBuffer` for that one whatever is saved;
    /// `Forward2d` for a pixel canvas. A game made as 2D in the new-game flow saves
    /// `forward2d` in its `config/renderer.ron` and sets this to match.
    pub pipeline: PipelineKind,
    /// On `deferred`, adds the pixel canvas too, drawn after post: a game with a 3D view and
    /// a 2D one, or 2D menus over its world ([`ClientDesc::two_d_with_world`]). `forward2d`
    /// always has the canvas.
    pub canvas: bool,
    /// Strict float mode (`math.strict`): the engine's own deterministic transcendentals on
    /// every platform. A game that saves `math.strict: true` in its `config/math.ron` sets this
    /// to match; the client applies it once, before the game starts.
    pub strict_math: bool,
    /// When each frame starts (`kernel.pacing`): with the display (the default), at a frame
    /// cap, or as fast as frames finish. When the game shows the frame cap rows, the player's
    /// choice replaces it once settings apply.
    pub pacing: Pacing,
    /// The studio's Play link, for a window that takes pause, step and stop
    /// ([`ClientDesc::play`]).
    pub play: Option<(PieLink, bool)>,
    /// The diagnostics overlay (`diag.overlay`, `diag.overlay_key`): the page it starts on and
    /// the key that cycles the pages. It starts hidden here, so screenshots stay clean; a game
    /// passes `OverlaySettings::from_lookup` of its config for the setting's default, the
    /// frame page. The key works either way.
    pub overlay: OverlaySettings,
    /// Frames to save, in frame order, on an offscreen client: the frames step 1/60 s apart,
    /// and [`crate::run`] ends after the last (KERN-20).
    pub shots: Vec<FrameShot>,
    /// How many frames before each of [`ClientDesc::shots`] are drawn, so exposure and the
    /// passes that build on earlier frames settle; the game plays the other frames without
    /// drawing them, which is what takes the time on a machine with no GPU. `None`, the
    /// default, draws every frame. `--shot-warm` sets it, and `--film` sets
    /// [`FILM_WARM`] (KERN-51).
    pub shot_warm: Option<u32>,
    /// The graphics API a window starts on (`--backend`), over the player's `rhi.api`. Either way
    /// the client goes on to the next adapter when the first is missing or cannot start
    /// (KERN-58). `None` leaves it to the setting. A page and [`Client::headless`] ignore it.
    pub backend: Option<euc_rhi::BackendPreference>,
    /// The graphics card a window starts on (`--adapter`), by its name or a part of it, in any
    /// letter case: `"nvidia"`. It goes before [`ClientDesc::backend`]. A name that fits no card
    /// changes nothing, and the log says so. `None` takes the best one (RHI-59). A page and
    /// [`Client::headless`] ignore it.
    pub adapter: Option<String>,
    /// Records what the first seconds of an offscreen run play, as a WAV (`--hear`, KERN-57).
    /// The run steps 1/60 s a frame, as one with [`ClientDesc::shots`] does, draws only what
    /// its shots need, and ends once the sound and the shots are saved.
    pub hear: Option<HearShot>,
    /// A recorded input session (`.mrec`) fed in from frame 0 ([`Input::replay`]).
    pub replay: Option<PathBuf>,
    /// Where to save this run's input as a recording when it stops.
    pub record: Option<PathBuf>,
    /// The render scale an offscreen client draws its world at, over `r.post.scale` and
    /// dynamic resolution, so screenshots are sharp on any GPU. The default is 1, full
    /// resolution; `--shot-scale` sets it, and `None` keeps the game's and player's settings.
    /// A window ignores it.
    pub shot_scale: Option<f32>,
    /// The game's kernel settings (KERN-23): `AppDesc::from_game_config` of its `config/`
    /// folder and Play's session values. The job pool takes its workers (`kernel.workers`)
    /// and job mode from it. The default is `kernel.workers` 0, the core count minus 2.
    pub kernel: AppDesc,
    /// The game's memory budget profiles (MEM-13): each a profile's name, such as `pc_high`,
    /// and the RON text of its `budgets/<name>.ron`, usually by `include_str!`. The one
    /// `mem.budget_profile` picks replaces the engine's built-in profile of that name; with
    /// none, the built-in one applies. A game that registers memory tags does so before it
    /// opens the client.
    pub budget_profiles: Vec<(String, String)>,
    /// Whether the game reads its own frames back with [`Client::check_frame`] (VER-40): a
    /// browser smoke's fixture sets it. On a page it makes the WebGPU canvas copyable, which a
    /// game that never checks its frames should not ask of the browser. Off by default.
    pub frame_checks: bool,
    /// Whether a later launch draws the PSO warm-up's bar over its frames while the boot walk
    /// runs (PKG-19). A game that draws [`Client::warmup_progress`] itself turns it off
    /// (PKG-28). The first launch's loading screen, before the game draws anything, keeps its
    /// bar either way. On by default.
    pub warmup_overlay: bool,
    /// Whether a window that is opening draws a plain loading bar, once the start has taken a
    /// third of a second (KERN-59): the first launch's warm-up and the renderer's pipelines. A
    /// game that would rather keep the window black turns it off. It needs the `world` feature.
    /// On by default.
    pub loading_bar: bool,
    /// Told how far a window that is opening has got, each time it changes (KERN-59), such as
    /// to show it in the window's title or a launcher. It runs on the window's thread, so it
    /// must not wait. A page, a screenshot run and [`Client::headless`] do not call it.
    pub loading: Option<LoadingHook>,
    /// The font file (TTF or OTF) that [`crate::MakeStep::NotYet`]'s line is drawn in, over the
    /// loading bar (KERN-61), such as `include_bytes!` of the game's own. The engine carries no
    /// font of its own for it: without one, and without the `mono-font` feature, the picture is
    /// the bar alone.
    pub loading_font: Option<&'static [u8]>,
    /// Whether a window keeps what the engine reports (an adapter that failed, a frame that did
    /// not draw, a panic) in a file, `<program>.log`, with the file of the last run that
    /// reported something beside it as `<program>.previous.log` (PLAT-49). It goes in the game's `diag.log_dir`, or the
    /// platform's logs folder when that is empty. A run that reports nothing writes no file. A
    /// Windows release build shows no stderr, so without it the messages are lost. On by default;
    /// a page and a screenshot run write none.
    pub log_file: bool,
    /// Takes each line the engine reports, as well as stderr and the file, such as for a crash
    /// service of the game's own (PLAT-49). It is called on whichever thread reports, and must be
    /// quick. It is for the whole process: a second client's hook replaces the first's. A page
    /// sends the renderer's lines here, and the client's to the console.
    pub log_hook: Option<euc_platform::ReportHook>,
    /// In a browser, pause while the page is hidden (another tab, a minimised browser, a
    /// phone's home screen; PLAT-38): the sound output is paused and the frame clock holds,
    /// and the first frame after the page is shown is one step, not the time away. Off, the
    /// game's clock keeps its time across the hidden spell and its sound is only muted. On by
    /// default; a native window ignores it.
    pub pause_when_hidden: bool,
    /// In a browser, let the browser's context menu open over the canvas. Off by default, so a
    /// right click or a long press reaches the game (PLAT-38); a native window ignores it.
    pub canvas_context_menu: bool,
    /// In a browser, hold the screen in landscape while the page is fullscreen (PLAT-39), the
    /// only time browsers allow it. A browser that refuses or cannot (Safari on iPhone) logs
    /// once, and the game's prompt to turn the phone stays the fallback. Off by default; a
    /// native window ignores it.
    pub lock_landscape: bool,
    /// How see-through UI mixes with what is under it. [`UiBlend::Linear`] by
    /// default.
    pub ui_blend: UiBlend,
}

/// How a see-through colour mixes with what is under it on the finished picture: the UI, the
/// overlay and text edges. The 3D world, bloom and translucent surfaces always mix in linear
/// light, before the picture is encoded for the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiBlend {
    /// In linear light, as light itself adds up. Black at 80% over a bright picture looks
    /// lighter than the same panel in a design tool.
    #[default]
    Linear,
    /// On the sRGB values, as CSS, Figma and Photoshop do by default, so a panel's opacity
    /// can be copied from a design as it is. Not with the pixel canvas
    /// ([`ClientDesc::two_d`], [`ClientDesc::two_d_with_world`]), which stays linear.
    Srgb,
}

impl ClientDesc {
    /// A 1280 by 720 window titled `title` that opens as the player's display settings say,
    /// with sound, every live player row and no actions of the game's own.
    pub fn new(title: impl Into<String>, program: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            program: program.into(),
            width: 1280,
            height: 720,
            display: true,
            fullscreen: None,
            offscreen: false,
            silent: false,
            settings: PlayerSettingsDesc::default(),
            input: InputDesc::default(),
            audio: AudioConfig::default(),
            content: None,
            content_key: None,
            start_content: Vec::new(),
            pipeline: PipelineKind::Deferred,
            canvas: false,
            strict_math: false,
            pacing: Pacing::Vsync,
            play: None,
            overlay: OverlaySettings {
                page: None,
                ..OverlaySettings::default()
            },
            shots: Vec::new(),
            shot_warm: None,
            backend: None,
            adapter: None,
            hear: None,
            replay: None,
            record: None,
            shot_scale: Some(1.0),
            kernel: AppDesc {
                workers: None,
                ..AppDesc::default()
            },
            budget_profiles: Vec::new(),
            frame_checks: false,
            warmup_overlay: true,
            loading_bar: true,
            loading: None,
            loading_font: None,
            log_file: true,
            log_hook: None,
            pause_when_hidden: true,
            canvas_context_menu: false,
            lock_landscape: false,
            ui_blend: UiBlend::Linear,
        }
    }

    /// The same description in the studio's Play: the window answers the studio's pause,
    /// resume, step and stop on `link`, starting paused when `paused` (`--pie-paused`). Pass
    /// the link `euc_kernel::pie::PieGame::run_with_play_window` hands the window.
    pub fn play(mut self, link: PieLink, paused: bool) -> Self {
        self.play = Some((link, paused));
        self
    }

    /// The same description on the `forward2d` pipeline: a pixel canvas instead of the 3D
    /// world features.
    pub fn two_d(mut self) -> Self {
        self.pipeline = PipelineKind::Forward2d;
        self.canvas = false;
        self
    }

    /// The same description with both the 3D world features and the pixel canvas, on the
    /// `deferred` pipeline. A canvas frame either covers the frame, as on `forward2d`, or is
    /// an overlay (`CanvasFrame::overlay`) that draws only its quads over the world, such as
    /// text boxes and menus.
    pub fn two_d_with_world(mut self) -> Self {
        self.pipeline = PipelineKind::Deferred;
        self.canvas = true;
        self
    }

    /// Takes the pipeline of the game's saved `r.pipeline` (REND-68). It changes only the
    /// `deferred` a description starts with: a game that names another pipeline in its code
    /// keeps that one, and a 3D client cannot become a 2D one here.
    fn take_saved_pipeline(&mut self) {
        let saved = self
            .settings
            .game_values
            .values()
            .get(euc_renderer::settings::PIPELINE);
        let Some(saved) = saved.and_then(|v| v.as_str()) else {
            return;
        };
        let kind = PipelineKind::parse(saved);
        if kind == self.pipeline {
            return;
        }
        if self.pipeline == PipelineKind::Deferred && kind != PipelineKind::Forward2d {
            self.pipeline = kind;
        } else {
            report!(
                "{}: r.pipeline is saved as {saved}, but the game's ClientDesc asks for {:?}, which it gets",
                self.program,
                self.pipeline
            );
        }
    }
}

/// Where the world is drawn from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: WorldPos,
    pub rotation: Quat,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    /// How things close to the camera, or between it and the player, fade (REND-59). The
    /// default fades nothing.
    pub fade: ViewFade,
    /// Moves the picture by these fractions of the screen, right and down, without turning the
    /// camera: `[0.2, 0.0]` puts what it looks at a fifth of the screen right of the middle,
    /// beside a menu, with straight lines kept straight. Half a screen at most.
    pub shift: [f32; 2],
}

impl Camera {
    pub fn new(position: WorldPos, rotation: Quat, fov_y: f32) -> Self {
        Self {
            position,
            rotation,
            fov_y,
            fade: ViewFade::default(),
            shift: [0.0; 2],
        }
    }

    /// The same camera, fading what opted in as `fade` says.
    pub fn with_fade(mut self, fade: ViewFade) -> Self {
        self.fade = fade;
        self
    }

    /// The same camera with its picture moved by `shift` ([`Camera::shift`]).
    pub fn with_shift(mut self, shift: [f32; 2]) -> Self {
        self.shift = shift;
        self
    }

    /// A camera at `eye` looking at `target`, with +Y up.
    pub fn looking_at(eye: WorldPos, target: WorldPos, fov_y: f32) -> Self {
        let view = View::perspective(WINDOW_VIEW, eye, 1.0, 1, 1).looking_at(target);
        Self::new(eye, view.rotation, fov_y)
    }
}

/// What the Settings screen does next after [`Client::run_settings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsStep {
    /// Stay on the page: nothing changed, or the client has applied what did.
    Stay,
    /// Show this page.
    Page(Page),
    /// Leave the Settings screen. A display mode the player did not keep is already back.
    Leave,
}

/// The window and what draws to it.
struct WindowParts {
    window: Arc<Window>,
    swapchain: Swapchain,
}

/// What a page's recovery task fills: the new device and the surface it draws to, or why none
/// was made (RHI-34).
#[cfg(target_arch = "wasm32")]
type RecoverySlot = Arc<std::sync::Mutex<Option<Result<(Device, euc_rhi::Surface), String>>>>;

/// A page's recovery from a lost device while its new device is on its way (RHI-34): the
/// window, out of the client so nothing draws to it, the loss, and the task's slot.
#[cfg(target_arch = "wasm32")]
struct PageRecovery {
    window: Arc<Window>,
    lost: DeviceLost,
    slot: RecoverySlot,
}

/// The facts for a page on a phone or tablet (SET-20), which starts on the Phone preset without a
/// timed pass. `None` anywhere else.
#[cfg(target_arch = "wasm32")]
fn page_phone_facts(device: &Device) -> Option<euc_settings::AdapterFacts> {
    crate::web::on_phone().then(|| euc_settings::AdapterFacts {
        phone: true,
        ..euc_settings::facts_from_info(device.info())
    })
}

/// A client's window and the player's settings, before its GPU device: [`Client::open`]'s first
/// half, which a page finishes once its device has arrived (RHI-33).
pub(crate) struct OpenWindow {
    pub(crate) desc: ClientDesc,
    pub(crate) program: String,
    pub(crate) settings: PlayerSettings,
    /// No saved settings were found: the device's quality pick runs.
    pub(crate) first_launch: bool,
    pub(crate) window: Arc<Window>,
    /// The window's screen-reader bridge (UI-12), inactive with `ui.screen_reader` off.
    pub(crate) screen_reader: ScreenReaderBridge,
}

/// What a client draws with, made on one device.
pub(crate) struct Graphics {
    pub(crate) device: Device,
    pub(crate) swapchain: Swapchain,
    pub(crate) renderer: Renderer,
    pub(crate) features: Features,
    pub(crate) gpu_facts: Option<PendingFacts>,
    #[cfg(feature = "world")]
    pub(crate) warmup: Option<euc_package::prewarm::LaunchWarmup>,
    #[cfg(feature = "world")]
    pub(crate) warmup_bar: Option<euc_package::prewarm::WarmupBar>,
}

impl OpenWindow {
    /// What the window needs of its `device` before anything draws: the first launch's quality
    /// pick from `facts`, what its probe found, and the swapchain on `surface`.
    pub(crate) fn screen(
        &mut self,
        device: &Device,
        surface: euc_rhi::Surface,
        facts: Option<euc_settings::AdapterFacts>,
    ) -> Result<(Swapchain, Option<PendingFacts>), String> {
        let OpenWindow {
            desc,
            program,
            settings,
            window,
            ..
        } = self;
        let mut gpu_facts = None;
        if self.first_launch {
            // Without facts there is no recommended preset; say why, never silently (#907 C2).
            // A page cannot wait for the timed pass, so it times it over the next frames and
            // records the preset when the timestamps land (SET-14, `Client::begin_frame`).
            if facts.is_none() {
                if !device.waits_block() {
                    gpu_facts = Some(start_device_facts(device));
                } else {
                    report!(
                        "{program}: settings: the GPU could not be ranked: memory unknown and the timed pass did not run"
                    );
                }
            }
            if let Err(e) = settings.first_launch(facts.as_ref()) {
                report!("{program}: settings: {e}");
            }
        }
        let swapchain = window_swapchain(
            device,
            surface,
            window,
            &|k| settings.value(k),
            desc.frame_checks,
            plain_output(desc),
        )?;
        Ok((swapchain, gpu_facts))
    }

    /// Everything that draws, on a page's `device` and `surface`. A page is not installed, so it
    /// has no PSO warm-up, and its pipelines settle over its first frames (REND-47).
    #[cfg(target_arch = "wasm32")]
    fn graphics(&mut self, device: Device, surface: euc_rhi::Surface) -> Result<Graphics, String> {
        let facts = (self.first_launch)
            .then(|| page_phone_facts(&device).or_else(|| euc_settings::device_facts(&device)))
            .flatten();
        let (swapchain, gpu_facts) = self.screen(&device, surface, facts)?;
        let (renderer, features) = renderer_on(&device, swapchain.format(), &self.desc)?;
        if device.is_lost() {
            return Err(lost_reason(&device));
        }
        Ok(Graphics {
            device,
            swapchain,
            renderer,
            features,
            gpu_facts,
            #[cfg(feature = "world")]
            warmup: None,
            #[cfg(feature = "world")]
            warmup_bar: None,
        })
    }

    /// The rest of [`Client::open`] once its graphics are made: input, the game's content and
    /// sound.
    pub(crate) fn open_with(
        self,
        graphics: Graphics,
        process: Process,
        #[cfg(not(target_arch = "wasm32"))] tries: Tries,
    ) -> Result<Client, String> {
        let OpenWindow {
            desc,
            settings,
            window,
            screen_reader,
            ..
        } = self;
        let Graphics {
            device,
            swapchain,
            renderer,
            features,
            gpu_facts,
            #[cfg(feature = "world")]
            warmup,
            #[cfg(feature = "world")]
            warmup_bar,
        } = graphics;
        let focused = window.has_focus();
        let parts = WindowParts { window, swapchain };
        let drawn = (renderer, features);
        let mut client = Client::finish(desc, settings, process, &device, drawn, Some(parts))?;
        client.gpu_facts = gpu_facts;
        // What failed at the start still counts if this device is lost later.
        #[cfg(not(target_arch = "wasm32"))]
        {
            client.tries = tries;
            client.report_adapter();
        }
        client.screen_reader = screen_reader;
        // A preset the player picks from here on outranks the late recommendation (SET-15).
        client.gpu_since = client.settings.quality_edits();
        #[cfg(feature = "world")]
        {
            client.warmup = warmup;
            client.warmup_bar = warmup_bar;
        }
        // Until the first focus event, the window's own answer says whether the game has it.
        client.input.raw.set_window_focused(focused);
        Ok(client)
    }

    /// Awaits the window's GPU device on the page, then opens the client on it (RHI-33).
    #[cfg(target_arch = "wasm32")]
    pub(crate) async fn open_on_page(mut self) -> Result<Client, String> {
        let (device, surface) =
            window_device_async(&self.program, &self.window, &|k| self.settings.value(k)).await?;
        crate::web::info(&crate::web::backend_line(device.info().backend));
        crate::web::info(&crate::web::adapter_line(device.info()).await);
        let process = start_process(&self.desc, &self.settings);
        let graphics = self.graphics(device, surface)?;
        self.open_with(graphics, process)
    }
}

/// A game's client: its window and GPU, the renderer with the standard features, the player's
/// settings, input and sound. [`crate::run`] opens it and hands it to the game each frame.
pub struct Client {
    program: String,
    /// Whether the loading picture shows, and its font ([`ClientDesc::loading_bar`]).
    #[cfg(not(target_arch = "wasm32"))]
    loading_look: (bool, Option<&'static [u8]>),
    /// What the device's first picture was drawn into, until the next.
    #[cfg(not(target_arch = "wasm32"))]
    first_image: Option<Texture>,
    /// The UI's clipboard kept in step with the system's (PLAT-07).
    clipboard: crate::system_clipboard::ClipboardSync,
    /// The machine's power and thermal state, read each frame at most every
    /// `plat.power_poll_s` (PLAT-07).
    power: euc_platform::PowerMonitor,
    /// What changed in this frame's power poll.
    power_events: Vec<euc_platform::PowerEvent>,
    window: Option<WindowParts>,
    /// The size an offscreen client with no window draws at.
    headless_size: (u32, u32),
    pub renderer: Renderer,
    pub features: Features,
    pub settings: PlayerSettings,
    pub input: Input,
    /// `None` when the audio engine could not start.
    pub audio: Option<Audio>,
    /// The game's content, from [`ClientDesc::content`]; empty when it names none.
    pub content: Content,
    /// The client's job pool, from `kernel.workers`: package reads decode on it (IO-12). One
    /// pool per process is KERN-15. Declared after `content`, so the content and its reads drop
    /// first.
    jobs: Arc<JobSystem>,
    /// Telemetry with the engine's events and the content's `telemetry/events.ron`, on the
    /// player's `telemetry.*` settings. Each settings commit is forwarded as `settings.applied`.
    pub telemetry: TelemetryClient,
    /// Seconds of game time the next frame draws at; [`Client::begin_frame`] moves it on, at
    /// the speed [`Client::time_flow`] runs the game.
    pub time: f32,
    /// How fast the game runs: slow motion, hit stop, a pause that eases back in (KERN-52). At
    /// normal speed until a game sets it. A networked game leaves it alone: its world keeps the
    /// server's time.
    pub time_flow: TimeFlow,
    /// Whether the interface and which sounds slow down with [`Client::time_flow`].
    pub slows_with_game: SlowsWithGame,
    slowed_buses: SlowedBuses,
    /// Seconds since the client opened, whatever the game's speed: telemetry's and the texture
    /// streamer's time.
    real_time: f32,
    game_dt: f32,
    monitors: Vec<MonitorInfo>,
    quality: Option<Tier>,
    /// A page's GPU ranking on its way (SET-14): the canned pass without waiting, started on the
    /// first launch when the adapter info alone cannot rank the GPU, and polled each frame.
    gpu_facts: Option<PendingFacts>,
    /// [`PlayerSettings::quality_edits`] when the ranking started: a change since then is the
    /// player's choice, which the late recommendation does not override (SET-15).
    gpu_since: u64,
    offscreen: bool,
    captured: bool,
    /// The window system refused to capture the cursor (PLAT-43); a page's refusals are in
    /// `page`.
    grab_refused: bool,
    /// Frames left to ask again for a capture the window system refused.
    #[cfg(not(target_arch = "wasm32"))]
    grab_tries: u32,
    /// Whether the window shows the cursor.
    cursor_shown: bool,
    /// Where the mouse is over the drawing, in its pixels; `None` once it left.
    cursor: Option<[f32; 2]>,
    /// In a browser, the fullscreen and pointer lock the game wants, which the page grants only
    /// during a player's gesture (PLAT-26).
    #[cfg(target_arch = "wasm32")]
    page: PageRequests,
    /// Whether the page is hidden, and the game paused for it (PLAT-38).
    page_pause: PagePause,
    /// The page's hidden and shown events and the canvas's context menu, once the runner
    /// watches them.
    #[cfg(target_arch = "wasm32")]
    page_watch: Option<page::PageWatch>,
    #[cfg(target_arch = "wasm32")]
    canvas_context_menu: bool,
    /// When the page last drew a frame, for [`Client::frame_room`].
    #[cfg(target_arch = "wasm32")]
    drew_at: u64,
    /// Landscape held while the page is fullscreen, when the game asked for it (PLAT-39).
    #[cfg(target_arch = "wasm32")]
    orientation: page::PageOrientation,
    pacer: FramePacer,
    pacing: Pacing,
    play: Option<WindowPlay>,
    /// The frame time [`Client::begin_frame`] took this frame, for the sound's idle mix.
    frame_dt: Option<f32>,
    /// The process's memory frame, while this client owns it (MEM-13).
    memory_frame: Option<FrameOwner>,
    /// The device's staging and readback rings, charged to `MemTag::GpuStaging` and published
    /// each frame, and trimmed on memory pressure (RHI-23).
    staging_telemetry: StagingTelemetry,
    /// Frames begun so far; the frame being drawn is this less one.
    frames: u64,
    /// Frame shots still to take, in frame order, and whether any were asked for.
    shots: Vec<FrameShot>,
    frame_shots: bool,
    /// Why the run's sound could not be recorded.
    hear_error: Option<String>,
    /// [`ClientDesc::shot_warm`].
    shot_warm: Option<u32>,
    /// Where this run's input recording goes when it stops.
    record: Option<PathBuf>,
    latency: LatencyLog,
    /// The RHI's low-latency provider, the latency log's pacing hook (RHI-07).
    low_latency: Arc<FallbackLatency>,
    pipeline: PipelineKind,
    #[cfg(feature = "world")]
    told_material_draws: bool,
    canvas: bool,
    /// Where a lost device's crash report goes: `euc_diagnostics::crash_dir` of it.
    crash_base: Option<PathBuf>,
    /// The hang watchdog this client started with the crash hook (PLAT-22): each frame checks
    /// in. `None` offscreen, in a browser, with `plat.crash_handler` off, or when another client
    /// in the process installed the hook first.
    #[cfg(not(target_arch = "wasm32"))]
    watchdog: Option<euc_platform::Watchdog>,
    device_lost: Option<DeviceLost>,
    /// Frames drawn on the device in use, for [`PROVEN_FRAMES`].
    frames_on_device: u32,
    /// [`ClientDesc::backend`] and [`ClientDesc::adapter`], and the adapters that failed (KERN-58).
    #[cfg(not(target_arch = "wasm32"))]
    backend: Option<euc_rhi::BackendPreference>,
    #[cfg(not(target_arch = "wasm32"))]
    adapter: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    tries: Tries,
    /// A page's recovery while its new device is on its way (RHI-34).
    #[cfg(target_arch = "wasm32")]
    page_recovery: Option<PageRecovery>,
    /// This launch's PSO warm-up, and the bar drawn over each frame while a later launch's boot
    /// walk runs (PKG-19).
    #[cfg(feature = "world")]
    warmup: Option<euc_package::prewarm::LaunchWarmup>,
    #[cfg(feature = "world")]
    warmup_bar: Option<euc_package::prewarm::WarmupBar>,
    /// Scenes [`Client::spawn_scene`] has loaded, by path (KERN-30).
    #[cfg(feature = "world")]
    pub(crate) scenes:
        std::collections::HashMap<String, std::sync::Arc<crate::scene_spawn::LoadedScene>>,
    /// The spawned scenes' large textures, streamed by distance (IO-27).
    #[cfg(feature = "world")]
    pub(crate) texture_streaming: crate::texture_stream::TextureStreaming,
    overlay: Overlay,
    /// The capture [`Client::start_capture`] started, sampled once a frame (DIAG-07).
    capture: Option<CaptureSession>,
    /// The frame checks [`Client::check_frame`] asked for (VER-40).
    frame_checks: crate::frame_check::FrameChecks,
    /// Whether the picture is stored without sRGB encoding, so UI mixes the encoded values.
    plain_output: bool,
    /// The text box the game draws outside a UI tree ([`Client::set_text_box`]).
    game_text_box: Option<Rect>,
    /// The text box the window was last told of.
    text_box: Option<Rect>,
    /// Window pixels a pixel of the picture covered on each axis, when the system's text input
    /// and the screen reader were last told of places in it (POST-40).
    text_box_scale: [f32; 2],
    a11y_scale: [f32; 2],
    /// Since when the renderer has not been ready (REND-47), in [`now_ns`] nanoseconds, and
    /// whether the wait has been reported.
    unready_since: Option<u64>,
    unready_said: bool,
    /// The last frame error reported: one that repeats each frame is said once (G3).
    frame_error: Option<String>,
    /// Called at the end of each [`Client::apply_settings`] (GAME-52).
    settings_listeners: Vec<SettingsListener>,
    /// Automatic quality (SET-21).
    auto_quality: AutoQuality,
    /// Seconds a frame should take, `None` while automatic quality is off.
    auto_target_s: Option<f32>,
    /// The most pixels a point a 3D page draws at, 0 for no limit (PLAT-44).
    max_pixel_ratio: f64,
    /// `r.post.max_output_height`: the most pixels the picture's short side has, 0 for no limit
    /// (POST-40).
    max_output_height: u32,
    /// Enlarges the picture to the window's image when it is held smaller, where the window
    /// system does not (a native window).
    enlarger: Option<Enlarger>,
    /// [`PlayerSettings::quality_edits`] when automatic quality last started from the preset.
    auto_edits: u64,
    /// The frame of the GPU times automatic quality last counted.
    #[cfg(feature = "world")]
    pace_frame: u64,
    /// The frame from which the lighting program in use is worth a look, after the settings
    /// changed, and what the log last said of it ([`Client::tell_lighting`]).
    #[cfg(feature = "world")]
    lighting_due: Option<u64>,
    #[cfg(feature = "world")]
    lighting_told: Option<u32>,
    /// When the last frame began, in ns.
    frame_began: Option<u64>,
    /// The window's screen readers (UI-12): inactive offscreen, headless, with
    /// `ui.screen_reader` off, and where the platform has no bridge.
    screen_reader: ScreenReaderBridge,
    /// What the bridge has been sent of the tree [`Client::update_ui`] mirrors.
    a11y: A11yTracker,
    /// The bridge's requests, taken each UI frame.
    a11y_requests: Vec<euc_ui::A11yRequest>,
    /// Menu narration (UI-31): silent, with no voice, until `ui.narration` is on.
    narration: Narration,
}

/// A listener [`Client::on_settings_applied`] keeps: it reads the player's settings by key.
pub type SettingsListener = Box<dyn FnMut(&dyn Fn(&str) -> Option<SettingValue>) + Send>;

/// Applies the memory budget profile and pressure settings once per process, before anything
/// reserves (MEM-13). A second client in the process (multi-client Play) keeps the first's. A
/// profile or setting that cannot be read is reported and leaves the budgets as they were, so
/// the game still starts.
fn configure_memory(
    program: &str,
    files: &[(String, String)],
    lookup: &dyn Fn(&str) -> Option<SettingValue>,
) {
    static CONFIGURED: std::sync::Once = std::sync::Once::new();
    CONFIGURED.call_once(|| {
        let physical = euc_memory::physical_memory_bytes();
        match euc_diagnostics::memory_config(lookup, false, physical, files)
            .map_err(|e| e.to_string())
            .and_then(|config| {
                MemorySystem::configure(&config).map_err(|e| e.to_string())?;
                Ok(config.profile.name)
            }) {
            Ok(name) => report!("{program}: memory: {name} budgets"),
            Err(e) => report!("{program}: memory: {e}"),
        }
    });
}

/// The client's job pool from the game's kernel settings: `kernel.workers` workers (`None`,
/// from 0, is the core count minus 2) in the job mode `kernel.deterministic` picks. A shuffle
/// seed runs the window deterministically instead: the shuffle mode runs a job only when
/// something waits for it, and nothing waits for the window's streaming jobs.
/// Installs the platform's crash hook, its reports in `euc_diagnostics::crash_dir(base)`, and
/// starts the hang watchdog at `plat.hang_timeout_s`, unless `plat.crash_handler` is off
/// (PLAT-22). The hook is per process: when another client installed it first, this one starts
/// no watchdog of its own. Reports carry this run's release id ([`running_release`], PKG-14).
#[cfg(not(target_arch = "wasm32"))]
fn start_crash_handling(
    kernel: &AppDesc,
    base: &std::path::Path,
    program: &str,
) -> Option<euc_platform::Watchdog> {
    if kernel.crash_handler == euc_kernel::CrashHandler::Off {
        return None;
    }
    let release = euc_diagnostics::release_id();
    match euc_platform::CrashHook::install(euc_diagnostics::crash_dir(base), &release) {
        Ok(_hook) => {
            euc_platform::mark_zone("client.start");
            Some(euc_platform::Watchdog::start(
                kernel.hang_timeout_s.saturating_mul(1_000),
            ))
        }
        Err(e) => {
            report!("{program}: crash handler: {e}");
            None
        }
    }
}

/// This run's release id (PKG-14): the `build_id` of the installed manifest above the
/// executable, read once. `None` for a run with no installed manifest (a development run from
/// cargo, or a browser page), which reports `euc_diagnostics::DEV_RELEASE`; a manifest that
/// does not read is reported once and treated the same way.
pub fn running_release() -> Option<euc_package::BuildId> {
    static RELEASE: std::sync::OnceLock<Option<euc_package::BuildId>> = std::sync::OnceLock::new();
    *RELEASE.get_or_init(|| {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        euc_package::installed_release(&exe).unwrap_or_else(|e| {
            report!("release id: {e}");
            None
        })
    })
}

pub(crate) fn job_pool(kernel: &AppDesc) -> Arc<JobSystem> {
    let workers = kernel.workers.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .saturating_sub(2)
    });
    let mode = match kernel.job_mode {
        JobMode::Shuffle { .. } => JobMode::Deterministic {
            single_thread: false,
        },
        mode => mode,
    };
    Arc::new(JobSystem::with_mode(workers, mode))
}

/// A GPU device loss the client recovered from (RHI-08). The renderer and its features are new,
/// so a game reloads what it uploaded (meshes, materials, instances) before its next frame.
#[derive(Clone, Debug)]
pub struct DeviceLost {
    pub info: DeviceLostInfo,
    /// The crash report written for it, when the client has a crash folder.
    pub report: Option<PathBuf>,
}

impl Client {
    /// The client's job pool, from `kernel.workers`. A game's simulation shares it: its `App`
    /// through [`Client::app`], and its physics world through
    /// `PhysicsPlugin::install_in(&app, &mut world)` with that app, which takes the app's pool
    /// in the app's job mode (PHYS-44, PHYS-46), so the process runs one pool (KERN-15).
    pub fn jobs(&self) -> &Arc<JobSystem> {
        &self.jobs
    }

    /// The game's `App` on this client's job pool (KERN-15), so the window's content decode,
    /// the simulation's systems and the client's own jobs share `kernel.workers` threads.
    /// The pool's mode is the client's (its `kernel.job_mode`, Normal or
    /// Deterministic). `JobMode::Shuffle` keeps a pool of its own: a shuffled pool has no
    /// workers and runs only the jobs someone waits for, so the window's streaming decode,
    /// which nothing waits for, would never run on it. Any other `desc.job_mode`, or a
    /// `desc.workers` the pool does not run, is refused with `KernelError::JobPoolMismatch`
    /// rather than run on the client's pool as it is (KERN-41).
    pub fn app(&self, desc: AppDesc) -> Result<euc_kernel::App, euc_kernel::KernelError> {
        match desc.job_mode {
            JobMode::Shuffle { .. } => euc_kernel::App::new(desc),
            _ => euc_kernel::App::with_jobs(desc, Arc::clone(&self.jobs)),
        }
    }

    /// Opens the window and everything that draws to it, in this order: the player's settings,
    /// the window (as their display settings say, or `width` by `height`), the GPU device for
    /// it, the first launch's quality pick, the swapchain, the package's PSO warm-up (PKG-19),
    /// the renderer and its features, input, the game's content and sound.
    ///
    /// It returns once the client is open, showing the loading bar meanwhile. The window does not
    /// answer the player in that time; [`crate::run`] opens the client from its event loop, so
    /// its window does (KERN-59).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(event_loop: &ActiveEventLoop, desc: ClientDesc) -> Result<Self, String> {
        let mut opening = Self::start_opening(event_loop, desc)?;
        loop {
            match opening.poll()? {
                Polled::Open(client, _) => return Ok(*client),
                Polled::Waiting(rest) => opening = *rest,
            }
            std::thread::sleep(crate::opening::POLL_EVERY);
        }
    }

    /// The window now, and the rest of [`Client::open`] step by step from its event loop.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn start_opening(
        event_loop: &ActiveEventLoop,
        desc: ClientDesc,
    ) -> Result<Opening, String> {
        let open = Self::open_window(event_loop, desc)?;
        let process = start_process(&open.desc, &open.settings);
        Ok(Opening::new(open, process))
    }

    /// The first half of [`Client::open`]: the player's settings and the window. A page awaits
    /// its GPU device after this, then calls [`OpenWindow::open_on_page`] (RHI-33).
    pub(crate) fn open_window(
        event_loop: &ActiveEventLoop,
        mut desc: ClientDesc,
    ) -> Result<OpenWindow, String> {
        desc.take_saved_pipeline();
        check_pipeline(desc.pipeline)?;
        let program = desc.program.clone();
        // The player's settings live in the save folder; a screenshot run keeps the defaults.
        let settings_dir = if desc.offscreen {
            None
        } else {
            known_dir(&program, KnownDir::Saves).ok()
        };
        let (settings, report) =
            PlayerSettings::open(desc.settings.clone(), settings_dir.as_deref());
        // Before the window, so what stops it from opening is kept too.
        start_reports(&desc, &settings);
        let window_desc = WindowDesc {
            title: desc.title.clone(),
            width: desc.width,
            height: desc.height,
        };
        let display = first_display(&desc, settings.display());
        // A browser page cannot go fullscreen before the player clicks, so it keeps the window.
        let own_display = display.is_some() && !cfg!(target_arch = "wasm32");
        let attributes = if let Some(display) = display.as_ref().filter(|_| own_display) {
            display.window_attributes(&window_desc)
        } else {
            window_attributes(&window_desc)
        };
        // In a browser the window is the page's canvas, sized by the page's style; with no canvas
        // on the page, one is added to the body at the window's size.
        #[cfg(target_arch = "wasm32")]
        let attributes = {
            use winit::platform::web::WindowAttributesExtWebSys;
            let attributes = attributes.with_prevent_default(true).with_focusable(true);
            match crate::web::page_canvas() {
                Some(canvas) => {
                    let mut attributes = attributes.with_canvas(Some(canvas));
                    attributes.inner_size = None;
                    attributes
                }
                None => attributes.with_append(true),
            }
        };
        // Screen readers (UI-12): AccessKit's adapter must exist before the window first shows,
        // so a window that gets one opens hidden and shows once it is made.
        let screen_reader = !desc.offscreen
            && ScreenReaderBridge::SUPPORTED
            && settings
                .value(SCREEN_READER_KEY)
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
        let shown = attributes.visible;
        let attributes = if screen_reader {
            attributes.with_visible(false)
        } else {
            attributes
        };
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| format!("could not open a window: {e}"))?;
        let screen_reader = if screen_reader {
            let bridge = ScreenReaderBridge::new(event_loop, &window, &desc.title);
            window.set_visible(shown);
            bridge
        } else {
            ScreenReaderBridge::inactive()
        };
        let window = Arc::new(window);
        #[cfg(target_arch = "wasm32")]
        crate::web::take_touch(&window);
        if let Some(display) = display.filter(|_| own_display)
            && display.mode == WindowMode::Exclusive
            && let Err(e) = display.apply(&window)
        {
            report!("{program}: display: {e}");
        }
        Ok(OpenWindow {
            desc,
            program,
            settings,
            first_launch: report.first_launch,
            window,
            screen_reader,
        })
    }

    /// [`headless`](Self::headless) for a test: first records the calling thread's name
    /// (libtest's test name) as a running test, so a fatal signal from device creation on names
    /// the test (VER-59, `euc_platform::running_test`). Every test of this crate makes its
    /// client with it (`tests/client.rs`'s `every_headless_test_client_is_recorded` checks).
    pub fn headless_for_test(desc: ClientDesc) -> Result<Self, String> {
        euc_platform::running_test::enter_this_thread();
        Self::headless(desc)
    }

    /// A client with no window on a headless GPU device, for tests and tools: it always draws
    /// offscreen, at `width` by `height`, with the player's settings at their defaults in
    /// memory, no gamepads and no sound device.
    pub fn headless(mut desc: ClientDesc) -> Result<Self, String> {
        desc.take_saved_pipeline();
        check_pipeline(desc.pipeline)?;
        desc.offscreen = true;
        let (settings, _) = PlayerSettings::open(desc.settings.clone(), None);
        start_reports(&desc, &settings);
        let device =
            Device::headless_with(&device_desc(&desc.program, None)).map_err(|e| e.to_string())?;
        let process = start_process(&desc, &settings);
        let output_format = if plain_output(&desc) {
            euc_rhi::Format::Rgba8Unorm
        } else {
            RendererDesc::default().output_format
        };
        let drawn = built_together(&device, || renderer_on(&device, output_format, &desc))?;
        Self::finish(desc, settings, process, &device, drawn, None)
    }

    fn finish(
        desc: ClientDesc,
        settings: PlayerSettings,
        process: Process,
        device: &Device,
        (renderer, features): (Renderer, Features),
        window: Option<WindowParts>,
    ) -> Result<Self, String> {
        let plain_output = plain_output(&desc);
        let program = desc.program;
        let Process {
            crash_base,
            #[cfg(not(target_arch = "wasm32"))]
            watchdog,
        } = process;
        let mut input = Input::new(desc.input, !desc.offscreen, |k| settings.value(k));
        if let Some(path) = &desc.replay {
            let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let recording = euc_input::InputRecording::decode(&bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            input.replay(recording);
        }
        if desc.record.is_some() {
            input.record();
        }
        match (input.pad_backend(), input.pad_error()) {
            // A browser reads pads through the page's Gamepad API (PLAT-25); the console hears
            // only when they are off.
            (euc_platform::GamepadBackend::Native, _) if cfg!(target_arch = "wasm32") => {}
            (euc_platform::GamepadBackend::Native, _) => report!("{program}: gamepads: SDL3"),
            (euc_platform::GamepadBackend::Gilrs, Some(e)) => {
                report!("{program}: gamepads: gilrs (SDL: {e})")
            }
            (euc_platform::GamepadBackend::Gilrs, None) => report!("{program}: gamepads: gilrs"),
            (euc_platform::GamepadBackend::Headless, Some(e)) => {
                report!("{program}: gamepads are off ({e})")
            }
            (euc_platform::GamepadBackend::Headless, _) => {}
        }
        // A browser has no raw mouse and says nothing of it.
        if let Some(e) = input
            .raw_mouse_error()
            .filter(|_| !cfg!(target_arch = "wasm32"))
        {
            report!("{program}: raw mouse is off ({e})");
        } else if input.raw.mouse_backend() != euc_platform::MouseBackend::Window {
            report!(
                "{program}: raw mouse on the raw input thread ({})",
                input.raw.mouse_backend().name()
            );
        }
        let jobs = job_pool(&desc.kernel);
        // A key that does not read stops the game: it is never taken for no key (IO-37).
        let content_key = desc.content_key.map(|k| k.verifying_key()).transpose()?;
        let content = match desc.content {
            Some(source) => {
                let (at, io) = (source.to_string(), IoSettings::default());
                match &content_key {
                    Some(key) => Content::open_trusted(source, &io, Some(Arc::clone(&jobs)), key),
                    None => Content::open_with_jobs(source, &io, Arc::clone(&jobs)),
                }
                .map_err(|e| format!("{at}: {e}"))?
            }
            None => Content::empty(),
        };
        let telemetry = open_telemetry(&content, &settings, &program);
        let audio = match Audio::open(desc.audio, desc.silent || desc.offscreen, &program) {
            Ok(audio) => Some(audio),
            Err(e) => {
                report!("{program}: sound did not start: {e}");
                None
            }
        };
        let mut audio = audio;
        if let Some(audio) = &mut audio {
            audio.decode_on(&jobs);
        }
        let mut hear_error = None;
        let hears = desc.hear.is_some();
        if let Some(shot) = desc.hear.filter(|_| desc.offscreen) {
            match &mut audio {
                Some(audio) => audio.hear = Some(Hearing::new(shot)),
                None => {
                    hear_error = Some(format!("--hear {}: no sound", shot.path.display()));
                }
            }
        }
        let low_latency = Arc::new(FallbackLatency::for_device(device));
        low_latency.set_enabled(RhiSettings::from_lookup(&|k| settings.value(k)).low_latency_on());
        let mut latency = LatencyLog::new();
        latency.set_pacing_hook(Some(low_latency.clone()));
        let power_poll_s = euc_platform::power_poll_s(desc.settings.game_values.values());
        Ok(Self {
            clipboard: crate::system_clipboard::ClipboardSync::new(&program, desc.offscreen),
            power: if desc.offscreen {
                euc_platform::PowerMonitor::headless()
            } else {
                euc_platform::PowerMonitor::new(power_poll_s)
            },
            power_events: Vec::new(),
            program,
            jobs,
            window,
            headless_size: (desc.width.max(1), desc.height.max(1)),
            renderer,
            features,
            settings,
            input,
            audio,
            content,
            telemetry,
            time: 0.0,
            time_flow: TimeFlow::new(),
            slows_with_game: SlowsWithGame::default(),
            slowed_buses: SlowedBuses::default(),
            real_time: 0.0,
            game_dt: 0.0,
            monitors: Vec::new(),
            quality: None,
            gpu_facts: None,
            gpu_since: 0,
            offscreen: desc.offscreen,
            captured: false,
            grab_refused: false,
            #[cfg(not(target_arch = "wasm32"))]
            grab_tries: 0,
            cursor_shown: true,
            cursor: None,
            #[cfg(target_arch = "wasm32")]
            page: PageRequests::default(),
            page_pause: PagePause::new(desc.pause_when_hidden),
            #[cfg(target_arch = "wasm32")]
            page_watch: None,
            #[cfg(target_arch = "wasm32")]
            canvas_context_menu: desc.canvas_context_menu,
            #[cfg(target_arch = "wasm32")]
            drew_at: now_ns(),
            #[cfg(target_arch = "wasm32")]
            orientation: page::PageOrientation::page(desc.lock_landscape),
            pacer: pacer(desc.pacing),
            pacing: desc.pacing,
            play: desc
                .play
                .map(|(link, paused)| WindowPlay::new(link, paused)),
            latency,
            low_latency,
            pipeline: desc.pipeline,
            #[cfg(feature = "world")]
            told_material_draws: false,
            canvas: desc.canvas,
            crash_base,
            #[cfg(not(target_arch = "wasm32"))]
            watchdog,
            device_lost: None,
            frames_on_device: 0,
            #[cfg(not(target_arch = "wasm32"))]
            backend: desc.backend,
            #[cfg(not(target_arch = "wasm32"))]
            adapter: desc.adapter.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            tries: Tries::default(),
            #[cfg(target_arch = "wasm32")]
            page_recovery: None,
            #[cfg(feature = "world")]
            warmup: None,
            #[cfg(feature = "world")]
            warmup_bar: None,
            #[cfg(feature = "world")]
            scenes: std::collections::HashMap::new(),
            #[cfg(feature = "world")]
            texture_streaming: crate::texture_stream::TextureStreaming::new(
                IoSettings::default().stream,
            ),
            frame_dt: None,
            memory_frame: None,
            staging_telemetry: StagingTelemetry::new(),
            overlay: Overlay::new(&desc.overlay),
            capture: None,
            frame_checks: crate::frame_check::FrameChecks::new(desc.frame_checks),
            plain_output,
            game_text_box: None,
            text_box: None,
            text_box_scale: [1.0; 2],
            a11y_scale: [1.0; 2],
            unready_since: None,
            unready_said: false,
            frame_error: None,
            settings_listeners: Vec::new(),
            auto_quality: AutoQuality::default(),
            auto_target_s: None,
            max_pixel_ratio: 0.0,
            max_output_height: 0,
            enlarger: None,
            auto_edits: 0,
            #[cfg(feature = "world")]
            pace_frame: 0,
            #[cfg(feature = "world")]
            lighting_due: None,
            #[cfg(feature = "world")]
            lighting_told: None,
            frame_began: None,
            screen_reader: ScreenReaderBridge::inactive(),
            a11y: A11yTracker::new(),
            a11y_requests: Vec::new(),
            narration: Narration::new(!desc.offscreen),
            frames: 0,
            frame_shots: desc.offscreen && (!desc.shots.is_empty() || hears),
            hear_error,
            #[cfg(not(target_arch = "wasm32"))]
            first_image: None,
            #[cfg(not(target_arch = "wasm32"))]
            loading_look: (desc.loading_bar, desc.loading_font),
            shots: desc.shots,
            shot_warm: desc.shot_warm,
            record: desc.record,
        })
    }

    /// The package's PSO warm-up progress this launch: the boot walk's while it runs on a later
    /// launch, for a menu; `None` when the game runs with no package (from cargo) or its
    /// payload is missing (PKG-19).
    #[cfg(feature = "world")]
    pub fn warmup_progress(&self) -> Option<euc_package::warmup::WarmupProgress> {
        self.warmup.as_ref().map(|w| w.progress())
    }

    /// The program's name, as [`ClientDesc::program`].
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The window, when the client has one.
    pub fn window(&self) -> Option<&Window> {
        self.window.as_ref().map(|parts| parts.window.as_ref())
    }

    /// Whether frames draw offscreen (a screenshot run, or a client with no window).
    pub fn offscreen(&self) -> bool {
        self.offscreen
    }

    /// The size frames draw at, in physical pixels: the window's inner size (in a browser, the
    /// canvas's CSS size times [`Client::scale_factor`]), at least 1 by 1, scaled down evenly to
    /// fit the GPU's largest texture ([`euc_platform::canvas_drawing_size`]), and to
    /// `r.post.max_output_height` in a game with a 3D world (POST-40): the picture is then
    /// enlarged to the window.
    pub fn size(&self) -> (u32, u32) {
        match &self.window {
            Some(parts) => {
                let whole =
                    window_drawing_size(&parts.window, self.max_pixel_ratio, self.max_side());
                let [w, h] = capped_output_size(whole, self.max_output_height);
                (w, h)
            }
            None => self.headless_size,
        }
    }

    /// Whether the picture is held to `r.post.max_output_height` and must be enlarged here: a
    /// page's canvas is enlarged by the browser.
    fn enlarges(&self) -> bool {
        !cfg!(target_arch = "wasm32")
            && self.window.as_ref().is_some_and(|parts| {
                let whole =
                    window_drawing_size(&parts.window, self.max_pixel_ratio, self.max_side());
                capped_output_size(whole, self.max_output_height) != whole
            })
    }

    /// The GPU's largest texture side, which a frame never passes.
    fn max_side(&self) -> u32 {
        self.renderer.device().caps().max_texture_dimension_2d
    }

    /// The window's scale factor, 1 with no window. In a browser, the pixels a point the canvas
    /// draws at: `devicePixelRatio`, or `plat.max_pixel_ratio` where a game with a 3D world has a lower one
    /// (PLAT-44). A picture held to `r.post.max_output_height` has as many fewer pixels a point
    /// (POST-40).
    pub fn scale_factor(&self) -> f32 {
        self.window().map_or(1.0, |w| {
            let ratio = if cfg!(target_arch = "wasm32") {
                capped_pixel_ratio(w.scale_factor(), self.max_pixel_ratio)
            } else {
                w.scale_factor()
            };
            let whole = window_drawing_size(w, self.max_pixel_ratio, self.max_side());
            let drawn = capped_output_size(whole, self.max_output_height);
            (ratio * f64::from(drawn[1]) / f64::from(whole[1].max(1))) as f32
        })
    }

    /// The UI's scale: the window's scale factor times the player's `ui.scale` (KERN-47). A
    /// game passes it to `UiTree::set_viewport` and to its touch layout, and sets them again
    /// when it changes (a window dragged to another display, or the setting), so text and
    /// controls keep their size on a high-density screen.
    pub fn ui_scale(&self) -> f32 {
        let s = self.scale_factor() * self.settings.ui_scale();
        if s.is_finite() && s > 0.0 {
            s
        } else {
            1.0
        }
    }

    /// Resizes the swapchain to the window's new inner size, `width` by `height` physical
    /// pixels, fitted to the GPU's largest texture as [`Client::size`] is. In a browser the
    /// canvas's CSS box is measured again instead, as [`Client::size`] measures it.
    pub fn resize(&mut self, width: u32, height: u32) {
        let max_side = self.max_side();
        let (w, h) = self.size();
        if let Some(parts) = &mut self.window {
            let size = if cfg!(target_arch = "wasm32") {
                [w, h]
            } else {
                let ratio = parts.window.scale_factor();
                let css = [f64::from(width) / ratio, f64::from(height) / ratio];
                canvas_drawing_size(css, ratio, max_side)
            };
            let _ = parts.swapchain.resize(size);
        }
    }

    /// Starts a frame of play and returns the real seconds since the last one (at most
    /// [`MAX_FRAME_S`]): what cameras and input move by. The game's own seconds, which its tick
    /// clock and effects take, are [`Client::game_dt`], and are added to [`Client::time`]; they
    /// are the same until the game slows itself with [`Client::time_flow`]. A display mode the
    /// player did not keep goes back when its countdown runs out. Screenshot runs, which step on
    /// the game's own clock, leave it out.
    pub fn begin_frame(&mut self) -> f32 {
        // The game steps its world on this thread; a debug build checks nothing (a driver or a
        // plugin) changed its floating-point environment since the last frame.
        euc_math::assert_fp_environment();
        // With `rhi.low_latency` on, the provider holds the frame here so it reaches the GPU as
        // the GPU frees up, and input is sampled as late as it can be.
        self.latency.pace();
        for (frame, t_ns) in self.low_latency.take_gpu_done() {
            self.latency.mark_gpu_done(frame, t_ns);
        }
        // The game reads this frame's input from here on.
        let now = now_ns();
        self.latency.mark(LatencyPoint::InputSample, now);
        self.power_events.clear();
        self.power.poll(now, &mut self.power_events);
        for event in &self.power_events {
            report!("{}: {}", self.program, power_line(event));
        }
        self.auto_quality_frame(now);
        // While a hidden page is paused the clock holds (PLAT-38).
        let mut dt = self
            .page_pause
            .frame_dt(self.pacer.pace(seconds(now)).dt as f32);
        // A replay steps as the recorded run did, and a run that takes frame shots on a fixed
        // step, so the same frame shows the same thing every run (KERN-20).
        if let Some(replayed) = self.input.replay_dt() {
            dt = replayed.clamp(0.0, MAX_FRAME_S);
        } else if self.frame_shots {
            dt = FIXED_STEP_NS as f32 * 1e-9;
        }
        self.frames += 1;
        #[cfg(feature = "world")]
        self.warn_of_material_draws();
        #[cfg(feature = "world")]
        self.tell_lighting();
        // The last frame ended here: merge what every thread recorded in it (DIAG-09).
        self.overlay.metrics().merge();
        if let Some(play) = &mut self.play {
            play.poll();
        }
        // A fullscreen the player left with Esc is not asked for again at the next click.
        #[cfg(target_arch = "wasm32")]
        if let Some(parts) = &self.window {
            let now = page::is_fullscreen(&parts.window);
            self.page.observe_fullscreen(now);
            self.orientation.observe(now);
        }
        self.edge_look(dt);
        self.game_dt = self.time_flow.advance(f64::from(dt)) as f32;
        self.time += self.game_dt;
        self.real_time += dt;
        if let Some(audio) = &mut self.audio {
            self.slowed_buses.follow(
                &mut audio.engine,
                &self.slows_with_game.sound_buses,
                self.time_flow.speed(),
            );
        }
        self.frame_dt = Some(dt);
        let gpu_ms = self
            .renderer
            .timing_passes()
            .then(|| self.renderer.pass_timings())
            .flatten()
            .map(|(_, passes)| passes.iter().map(|(_, ms)| ms).sum());
        // Reads parked on range chunks of a package over HTTP retry once their chunks are in
        // (IO-17); with nothing parked it does nothing.
        self.content.io().pump();
        self.overlay
            .frame(dt, self.latency.last(), gpu_ms, Some(self.content.io()));
        if let Some(capture) = &mut self.capture {
            capture.sample(
                self.frames.saturating_sub(1),
                self.overlay.registry(),
                self.overlay.metrics(),
            );
        }
        if let Some(display) = self.settings.tick(dt) {
            self.apply_display(&display);
        }
        if let Some(facts) = self.gpu_facts.as_mut().and_then(PendingFacts::poll) {
            self.gpu_facts = None;
            self.rank_gpu(facts.as_ref());
        }
        let family = self.input.family();
        // The Controls page names a pad's buttons as the last pad used does, also while the
        // player is back on the keyboard.
        if family == euc_input::DeviceFamily::Gamepad {
            self.settings.pad_make = self.input.pad_make();
        }
        forward_settings(
            &mut self.settings,
            &self.monitors,
            family,
            &self.telemetry,
            f64::from(self.real_time),
        );
        dt
    }

    /// The game seconds in this frame, for the world's tick clock (`TickClock::advance`) and
    /// anything else that slows with it: [`Client::begin_frame`]'s real seconds through
    /// [`Client::time_flow`] (KERN-52). 0 while a hit stop or a pause holds the game.
    pub fn game_dt(&self) -> f32 {
        self.game_dt
    }

    /// The seconds the interface moves by this frame ([`Client::update_ui`]): real ones, or the
    /// game's when [`SlowsWithGame::ui`] is on.
    pub fn ui_dt(&self) -> f32 {
        if self.slows_with_game.ui {
            self.game_dt
        } else {
            self.frame_dt.unwrap_or(0.0)
        }
    }

    /// Hands a window's input event to the game's actions, unless it is the overlay key. A
    /// key press or click also lets a browser's sound start ([`Audio::gesture`]), and a cursor
    /// or finger position is moved onto the drawing size when that was fitted to the GPU
    /// ([`Client::size`]). The first finger on a touch screen is the pointer: it moves the
    /// cursor and presses the left button (PLAT-37, [`euc_platform::RawInput::pointer_kind`]).
    pub fn push_input(&mut self, mut event: RawInputEvent) {
        if let Some(audio) = &mut self.audio
            && crate::audio::is_gesture(&event.kind)
        {
            audio.gesture();
        }
        if let RawInputKind::MousePosition { x, y } | RawInputKind::Touch { x, y, .. } =
            &mut event.kind
            && let Some(parts) = &self.window
        {
            // A window cursor is in CSS (logical) pixels times the ratio, the drawing size
            // before it is capped and fitted.
            let unfitted = window_drawing_size(&parts.window, 0.0, u32::MAX);
            let (w, h) = self.size();
            [*x, *y] = cursor_on_drawing([*x, *y], unfitted, [w, h]);
        }
        if let RawInputKind::MousePosition { x, y } = event.kind {
            self.cursor = Some([x, y]);
        }
        if !self.overlay.key_event(&event) {
            self.input.push(event);
        }
    }

    /// The gauges the diagnostics overlay reads. The client sets the frame, latency and memory
    /// ones; a game sets its job pool's (`euc_diagnostics::publish_jobs`) and its session's
    /// here too, after registering them in [`Client::metric_registry`].
    pub fn metrics(&self) -> &Metrics {
        self.overlay.metrics()
    }

    /// The metrics the overlay's pages list. The engine's frame, latency, memory and job
    /// gauges are registered; a page shows the rows whose names start with its prefixes.
    pub fn metric_registry(&self) -> &MetricRegistry {
        self.overlay.registry()
    }

    /// Starts a capture of the frames from the next one on, to be written under `root`
    /// (usually `euc_diagnostics::capture_root` of the game's data folder) when
    /// [`Client::stop_capture`] is called (DIAG-07). Each frame adds a row of the metrics in
    /// [`Client::metric_registry`]; the log tail is the engine's log. One capture runs at a time
    /// in a process. With none running, a frame does no capture work.
    pub fn start_capture(
        &mut self,
        root: &std::path::Path,
        label: &str,
        settings: CaptureSettings,
    ) -> Result<(), CaptureError> {
        if self.capture.is_some() {
            return Err(CaptureError::Busy);
        }
        self.capture = Some(CaptureSession::start(root, label, settings)?);
        Ok(())
    }

    /// Stops the running capture and writes its folder; `None` when none was running.
    pub fn stop_capture(&mut self) -> Option<Result<CaptureInfo, CaptureError>> {
        self.capture.take().map(CaptureSession::stop)
    }

    /// Whether a capture started with [`Client::start_capture`] is running.
    pub fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// The overlay page shown, `None` when it is hidden.
    pub fn overlay_page(&self) -> Option<OverlayPageId> {
        self.overlay.page()
    }

    pub fn set_overlay_page(&mut self, page: Option<OverlayPageId>) {
        self.overlay.set_page(page);
    }

    /// Adds the overlay's panel to `ui` on a HUD screen of its own, updates it, or removes it
    /// when the overlay is hidden. Call it before `ui.update`, or use [`Client::update_ui`].
    pub fn overlay_ui(&mut self, ui: &mut UiTree) {
        self.overlay.apply(ui);
    }

    /// One frame of the game's UI: the overlay's panel, the update with this frame's menu
    /// input, and the submit to the UI feature. A tree with no job pool for its distance
    /// fields gets the client's (UI-18), so large text never makes fields while painting.
    pub fn update_ui(&mut self, ui: &mut UiTree, cx: &mut ReactiveCx, dt: f32) -> UiFrameOutput {
        if !ui.text().has_field_jobs() {
            ui.set_field_jobs(Some(Arc::clone(&self.jobs)));
        }
        self.overlay.apply(ui);
        let mut input = self.input.ui_frame(dt);
        // A screen reader's requests are frame input, as a key or click is (UI-12).
        self.screen_reader.take_requests(&mut self.a11y_requests);
        input.a11y.append(&mut self.a11y_requests);
        // Transitions and animations run on this frame's time unless the game moved them (UI-42).
        if !ui.has_advanced() {
            ui.advance(dt);
        }
        self.clipboard.before(ui, &input);
        let out = ui.update(cx, &input);
        self.clipboard.after(ui);
        let scale = self.window_scale();
        if self.screen_reader.take_full_request() || scale != self.a11y_scale {
            self.a11y.reset();
        }
        self.a11y_scale = scale;
        // The tree is built only while a screen reader is connected.
        if self.screen_reader.is_active()
            && let Some(mut update) = self.a11y.update(ui)
        {
            if scale != [1.0; 2] {
                for node in &mut update.nodes {
                    let b = &mut node.bounds;
                    let at = on_window([b.x, b.y, b.w, b.h], scale);
                    [b.x, b.y, b.w, b.h] = at;
                }
            }
            self.screen_reader.update(update);
        }
        self.narration.update(ui);
        self.features.ui.submit(ui);
        self.show_text_box(ui.text_input_area().or(self.game_text_box));
        out
    }

    /// Tells the system that the player is typing in a box the game draws itself, outside a UI
    /// tree: `area` is the box in pixels of the picture, and `None` ends it. The window then
    /// takes composed text (Japanese, Chinese, accents), opens the touch keyboard where the
    /// system has one, and puts its suggestions beside the box. The typed text comes in the
    /// frame's `UiFrameInput::text`. A widget of the game's own in a [`UiTree`] needs no call:
    /// it returns true from `Widget::accepts_text` and [`Client::update_ui`] does this while it
    /// has focus. A page on a phone does not open the phone's keyboard.
    pub fn set_text_box(&mut self, area: Option<Rect>) {
        self.game_text_box = area;
        self.show_text_box(area);
    }

    /// The text box the player is typing in, as the window was last told: a focused text widget
    /// of the tree [`Client::update_ui`] updates, or [`Client::set_text_box`]'s.
    pub fn text_box(&self) -> Option<Rect> {
        self.text_box
    }

    /// Window pixels a pixel of the picture covers on each axis: 1 unless the picture is drawn
    /// smaller than the window ([`Client::size`]).
    fn window_scale(&self) -> [f32; 2] {
        let Some(parts) = &self.window else {
            return [1.0; 2];
        };
        let whole = window_drawing_size(&parts.window, 0.0, u32::MAX);
        let (w, h) = self.size();
        if whole == [w, h] {
            return [1.0; 2];
        }
        [
            whole[0] as f32 / w.max(1) as f32,
            whole[1] as f32 / h.max(1) as f32,
        ]
    }

    fn show_text_box(&mut self, area: Option<Rect>) {
        let scale = self.window_scale();
        if self.text_box == area && self.text_box_scale == scale {
            return;
        }
        self.text_box = area;
        self.text_box_scale = scale;
        if let Some(parts) = &self.window {
            let pixels = area.map(|r| {
                let [x, y, w, h] = on_window([r.x, r.y, r.w, r.h], scale);
                (
                    x.round() as i32,
                    y.round() as i32,
                    w.max(1.0).round() as u32,
                    h.max(1.0).round() as u32,
                )
            });
            euc_platform::set_text_input(&parts.window, area.is_some(), pixels);
        }
    }

    /// Passes a window event to the screen-reader bridge (UI-12), before anything else sees it.
    pub(crate) fn screen_reader_event(&mut self, event: &winit::event::WindowEvent) {
        if let Some(parts) = &self.window {
            self.screen_reader.window_event(&parts.window, event);
        }
    }

    /// Speaks menu narration through `speech` in place of the system's voice (UI-31): a console's
    /// voice, or the game's own. It is used while `ui.narration` is on, offscreen too.
    pub fn set_speech(&mut self, speech: Speech) {
        let settings = &self.settings;
        self.narration.set_speech(speech, &|k| settings.value(k));
    }

    /// Stops what narration is saying: the window lost focus.
    pub(crate) fn stop_narration(&mut self) {
        self.narration.stop();
    }

    /// The machine's power and thermal state (PLAT-07). Inject a state through
    /// [`Client::power_mut`] to try a game's reaction to `ThermalState::Serious`, say.
    pub fn power(&self) -> &euc_platform::PowerMonitor {
        &self.power
    }

    pub fn power_mut(&mut self) -> &mut euc_platform::PowerMonitor {
        &mut self.power
    }

    /// What changed in the power or thermal state at this frame's start: empty on most frames.
    pub fn power_events(&self) -> &[euc_platform::PowerEvent] {
        &self.power_events
    }

    /// Marks `point` now, for a game that steps its own simulation: the client marks the input
    /// sample, the render submit and the present itself.
    pub fn mark_latency(&mut self, point: LatencyPoint) {
        self.latency.mark(point, now_ns());
    }

    /// The last finished frame's latency markers.
    pub fn latency(&self) -> &LatencyMarkers {
        self.latency.last()
    }

    /// The newest frame the GPU finished, with every marker up to its GPU-done.
    pub fn gpu_latency(&self) -> &LatencyMarkers {
        self.latency.last_gpu_done()
    }

    /// What the low-latency provider has done (`rhi.low_latency`).
    pub fn latency_report(&self) -> LatencyReport {
        self.low_latency.report()
    }

    /// Restarts the frame clock, so the first frame after a long load is not one long step.
    pub fn restart_clock(&mut self) {
        self.pacer.restart();
    }

    /// How many of the `due` fixed ticks the game may run this frame. Outside Play, all of
    /// them. In the studio's Play ([`ClientDesc::play`]): all of them while running, none while
    /// paused, and the ticks a step asks for, at most `euc_kernel::pie::MAX_TICKS_PER_PASS` a
    /// frame. A game that steps its world through this takes Play's pause and step.
    pub fn play_ticks(&mut self, due: u32) -> u32 {
        match &mut self.play {
            Some(play) => play.allow(due),
            None => due,
        }
    }

    /// Whether the studio's Play has paused the game. False outside Play.
    pub fn play_paused(&self) -> bool {
        self.play.as_ref().is_some_and(WindowPlay::paused)
    }

    /// Fixed ticks [`Client::play_ticks`] let run in Play, as the studio's status shows them.
    pub fn play_tick(&self) -> Option<u64> {
        self.play.as_ref().map(WindowPlay::ticks)
    }

    /// Whether the studio's Play ejected the window to a free camera. The game owns its camera:
    /// while this is true it draws from a free camera and leaves the player's where it was,
    /// and goes back to the player's when the studio possesses again. False outside Play.
    pub fn play_ejected(&self) -> bool {
        self.play.as_ref().is_some_and(WindowPlay::ejected)
    }

    /// Whether the studio's Play asked the window to close.
    pub fn play_stopped(&self) -> bool {
        self.play.as_ref().is_some_and(WindowPlay::stopped)
    }

    /// Sends Play's last status and bye when the window closes with `result`. [`crate::run`]
    /// calls it; a loop of the game's own calls it once as its window closes.
    pub fn finish_play(&self, result: &Result<(), String>) {
        if let Some(play) = &self.play {
            play.finish(result);
        }
    }

    /// Ends a run: saves the input recording `--record` asked for, then tells Play. Returns
    /// the run's result, or why the recording was not saved.
    pub fn finish_run(&mut self, result: Result<(), String>) -> Result<(), String> {
        let mut result = result;
        if let (Some(path), Some(recording)) = (self.record.take(), self.input.take_recording()) {
            match std::fs::write(&path, recording.encode()) {
                Ok(()) => println!(
                    "recorded {} ({} frames)",
                    path.display(),
                    recording.samples.len()
                ),
                Err(e) => {
                    if result.is_ok() {
                        result = Err(format!("{}: {e}", path.display()));
                    }
                }
            }
        }
        self.finish_play(&result);
        result
    }

    /// The frame being drawn, counting from 0: the frames [`Client::begin_frame`] has begun,
    /// less one. A frame shot at `N` saves frame `N`.
    pub fn frame_index(&self) -> u64 {
        self.frames.saturating_sub(1)
    }

    /// Whether the frame shots asked for are all taken: an offscreen run then ends.
    pub fn frame_shots_done(&self) -> bool {
        self.frame_shots && self.shots.is_empty() && self.pending_hear().is_none()
    }

    /// The sound recording not saved yet ([`ClientDesc::hear`]), for a run that ended before it.
    pub fn pending_hear(&self) -> Option<&HearShot> {
        let hear = self.audio.as_ref()?.hear.as_ref()?;
        Some(&hear.shot)
    }

    /// Why [`ClientDesc::hear`]'s recording could not be made, once.
    pub fn take_hear_error(&mut self) -> Option<String> {
        self.hear_error.take()
    }

    /// The first frame shot not taken yet, for a run that ended before it.
    pub fn pending_shot(&self) -> Option<&FrameShot> {
        self.shots.first()
    }

    /// The first frame shot whose frame has passed without a draw: once the frame being drawn
    /// is done, a shot at it or before it that is still waiting can never be taken.
    pub fn missed_shot(&self) -> Option<&FrameShot> {
        self.shots
            .first()
            .filter(|shot| self.frames > 0 && shot.frame <= self.frame_index())
    }

    /// Whether [`Client::render`] draws the frame being played. False only on an offscreen run
    /// with frame shots or a sound recording: for a frame after the last shot, and, with a
    /// [`ClientDesc::shot_warm`], one too far from the next shot to show in it. A game may
    /// skip its own drawing work on such a frame, but not its simulation.
    pub fn draws_this_frame(&self) -> bool {
        match (self.frame_shots, self.shot_warm, self.shots.first()) {
            (true, Some(warm), Some(shot)) => {
                shot.frame <= self.frame_index().saturating_add(u64::from(warm))
            }
            (true, _, None) => false,
            _ => true,
        }
    }

    /// How long to wait before the next frame: zero unless frames are capped
    /// ([`Pacing::FrameCap`]) and the last one started less than a frame ago.
    pub fn until_next_frame(&self) -> Duration {
        let Pacing::FrameCap(_) = self.pacing else {
            return Duration::ZERO;
        };
        match self.pacer.next_due() {
            Some(due) => Duration::from_secs_f64((due - seconds(now_ns())).max(0.0)),
            None => Duration::ZERO,
        }
    }

    /// Keeps the client going between two steps of a game that is being made (KERN-61): sound,
    /// `dt` seconds of it, and the hang watchdog.
    pub(crate) fn between_steps(&mut self, dt: f32) {
        #[cfg(not(target_arch = "wasm32"))]
        self.check_in();
        if let Some(audio) = &mut self.audio {
            audio.idle(dt.min(MAX_FRAME_S));
        }
    }

    /// Tells the hang watchdog that the loop still runs, on a turn that draws no frame.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn check_in(&self) {
        if let Some(watchdog) = &self.watchdog {
            watchdog.check_in();
        }
    }

    /// The picture shown while the game is made, unless it draws its own
    /// ([`ClientDesc::loading_bar`]). The start began at `began`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn loading_picture(
        &self,
        began: std::time::Instant,
    ) -> Option<crate::making::LoadingPicture> {
        let (shown, font) = self.loading_look;
        shown.then(|| crate::making::LoadingPicture::new(font, began))
    }

    /// Whether the GPU still draws one of the first few pictures.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn first_pictures_wait(&self) -> bool {
        const FIRST: u32 = 3;
        let device = self.renderer.device();
        let first = self.frames_on_device < FIRST;
        let wait = first && device.unfinished_frames() > 0;
        device.keep_destroyed(first);
        if first && !wait {
            device.collect_garbage();
        }
        wait
    }

    /// The window's device, image and size for a picture drawn without the renderer, with the
    /// interface's scale there. `None` without a window.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn bare_window(&mut self) -> Option<(Device, &mut Swapchain, f32)> {
        let scale = self.settings.ui_scale();
        let device = self.renderer.device().clone();
        let parts = self.window.as_mut()?;
        let scale = scale * parts.window.scale_factor() as f32;
        Some((device, &mut parts.swapchain, scale))
    }

    /// Whether the page may draw now: the GPU has room for a frame
    /// ([`Device::frame_room`](euc_rhi::Device::frame_room)), or has had none for 10 seconds, the
    /// longest a frame waits elsewhere. A browser that never reported finished work would so still
    /// draw, but only one frame every 10 seconds.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn frame_room(&mut self) -> bool {
        const LONGEST_WAIT_NS: u64 = 10_000_000_000;
        let now = now_ns();
        let room = self.renderer.device().frame_room()
            || now.saturating_sub(self.drew_at) >= LONGEST_WAIT_NS;
        if room {
            self.drew_at = now;
        }
        room
    }

    /// Ends a frame: mixes the frame's sound when there is no device, charges the GPU staging
    /// the frame left and publishes its gauges (trimming it when memory pressure rose), then
    /// ends the memory frame. The runner calls it.
    pub(crate) fn end_frame(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(watchdog) = &self.watchdog {
            euc_platform::mark_zone("client.end_frame");
            watchdog.check_in();
        }
        if let (Some(dt), Some(audio)) = (self.frame_dt.take(), &mut self.audio) {
            audio.idle(dt);
            if let Err(e) = audio.save_heard() {
                self.hear_error = Some(e);
            }
        }
        // Before the memory frame ends, so its levels count this frame's charge.
        self.staging_telemetry
            .end_frame(self.renderer.device(), self.overlay.metrics());
        self.end_memory_frame();
    }

    /// Ends the process's memory frame when this client owns it, claiming it first when no
    /// one does: in multi-client Play the first client to end a frame owns it, and another
    /// takes over once that client closes, so the frame advances once however many run.
    fn end_memory_frame(&mut self) {
        if self.memory_frame.is_none() {
            self.memory_frame = MemorySystem::claim_frame();
        }
        if let Some(owner) = &self.memory_frame {
            owner.end_frame();
        }
    }

    /// Whether this client ends the process's memory frame.
    pub fn owns_memory_frame(&self) -> bool {
        self.memory_frame.is_some()
    }

    /// Applies the player's settings: the preset's quality tier and every row the renderer's
    /// features read, from the module settings files and the player's saved values; the
    /// swapchain's present mode (`rhi.present_mode`), low-latency pacing (`rhi.low_latency`) and the
    /// frame cap (`kernel.pacing`, `kernel.pacing_hz`); the
    /// mixer's volumes; menu narration and its voice (`ui.narration*`); and input's dead zones, look
    /// and rumble strength. A game reads the rest
    /// (UI scale, subtitles) from [`Client::settings`] when it needs them.
    pub fn apply_settings(&mut self) {
        let tier = self.settings.quality();
        // A preset the player chose starts automatic quality again from it; any other change keeps
        // the steps taken (SET-26).
        let edits = self.settings.quality_edits();
        let values = self.settings.values();
        let auto_on = AutoQuality::wanted(&values);
        self.auto_target_s = auto_on
            .then(|| AutoQuality::target_s(&values, self.settings.refresh_hz(&self.monitors)));
        if !auto_on || self.quality != Some(tier) {
            self.auto_quality.reset();
        } else if self.auto_edits != edits {
            self.auto_quality.settings_changed();
        }
        self.auto_edits = edits;
        if self.quality != Some(tier) {
            self.renderer.set_quality(renderer_tier(tier));
            self.quality = Some(tier);
        }
        let (settings, auto) = (&self.settings, &self.auto_quality);
        let value = |k: &str| auto.value(&values, k);
        // A game with no 3D world keeps every pixel of the screen for its text and pixel art.
        #[cfg(feature = "world")]
        if self.features.world().is_ok() {
            self.max_pixel_ratio = value(euc_platform::MAX_PIXEL_RATIO_KEY)
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            self.max_output_height = value(euc_post::MAX_OUTPUT_HEIGHT)
                .and_then(|v| v.as_f64())
                .map_or(0, |v| v.max(0.0) as u32);
        }
        self.renderer.apply_settings(&value);
        let rhi = RhiSettings::from_lookup(&value);
        let present_mode = rhi.present_mode;
        self.low_latency.set_enabled(rhi.low_latency_on());
        if let Some(parts) = &mut self.window
            && parts.swapchain.present_mode() != present_mode
        {
            // The surface falls back to a mode it has, so this does not fail.
            let _ = parts.swapchain.set_present_mode(present_mode);
        }
        // The frame cap rows, when the game shows them; otherwise the pacing it set in code.
        if value(euc_kernel::PACING_KEY).is_some() {
            let pacing = match settings.frame_cap() {
                FrameCap::Unlimited => Pacing::Unlimited,
                cap @ FrameCap::Cap { .. } => Pacing::FrameCap(
                    cap.cap_hz(settings.refresh_hz(&self.monitors))
                        .unwrap_or(60.0),
                ),
                // Low latency is the RHI's provider (`rhi.low_latency`) on top of the display.
                FrameCap::Vsync | FrameCap::LowLatency => Pacing::Vsync,
            };
            if pacing != self.pacing {
                self.pacing = pacing;
                self.pacer = pacer(pacing);
            }
        }
        if let Some(audio) = &mut self.audio {
            audio
                .engine
                .set_mix_settings(MixSettings::from_settings(value));
        }
        self.telemetry
            .apply_settings(telemetry_settings(&self.settings));
        if let Err(e) = self.settings.apply_input(&mut self.input.runtime) {
            report!("{}: settings: {e}", self.program);
        }
        let (values, auto) = (self.settings.values(), &self.auto_quality);
        let value = |k: &str| auto.value(&values, k);
        // Whether on-screen touch controls take fingers (INPUT-19).
        self.input
            .runtime
            .map
            .set_touch_controls(euc_input::TouchControls::from_settings(value));
        // How quick a still touch on a stick is a tap (INPUT-20).
        self.input
            .runtime
            .map
            .set_touch_tap_secs(euc_input::touch_tap_secs(value));
        self.narration.apply(&value);
        for listener in &mut self.settings_listeners {
            listener(&value);
        }
        #[cfg(feature = "world")]
        {
            if let Some(world) = &self.features.world {
                world.post.time_gpu_pace(auto_on);
            }
            self.lighting_due = Some(self.frames + LIGHTING_SETTLES);
        }
        // Last, since it asks what the features made of the settings.
        if auto_on {
            self.refresh_auto_quality();
        }
    }

    /// Finds automatic quality's steps that change something, by what post makes of the render
    /// scale (SET-26): no lower than the upscaler takes, and under dynamic resolution only by its
    /// lowest scale, since the picture of a slow frame is there already.
    fn refresh_auto_quality(&mut self) {
        let values = self.settings.values();
        #[cfg(feature = "world")]
        if let Some(world) = &self.features.world {
            let on = |k: &str| values.in_force(k).and_then(|v| v.as_bool()) == Some(true);
            let drs = on(euc_post::drs::DRS);
            let steers = drs && self.renderer.device().caps().timestamps_in_encoders;
            let floor = f64::from(world.post.lowest_scale());
            // With no GPU times to steer by, dynamic resolution stays at the fixed scale held
            // between its bounds, so a step changes something by any of the three.
            let effective = |key: &str, value: SettingValue| {
                let used = match key {
                    euc_post::stack::SCALE | euc_post::drs::DRS_MAX_SCALE if steers => false,
                    euc_post::drs::DRS_MIN_SCALE | euc_post::drs::DRS_MAX_SCALE => drs,
                    euc_post::stack::SCALE => true,
                    _ => return value,
                };
                let scale = value.as_f64().unwrap_or(1.0).max(floor);
                SettingValue::Float(if used { scale } else { 1.0 })
            };
            self.auto_quality.refresh_with(&values, &effective);
            return;
        }
        self.auto_quality.refresh(&values);
    }

    /// Gives automatic quality (`settings.auto_quality`, SET-21) this game's own steps in place
    /// of [`QualityLadder::standard`], starting from the first again. An `Err` names every step
    /// that asks for something no setting can do, and leaves the steps as they were.
    pub fn set_quality_ladder(&mut self, ladder: QualityLadder) -> Result<(), String> {
        let problems = ladder.problems(self.settings.store.catalogue());
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        self.auto_quality = AutoQuality::new(ladder);
        self.apply_settings();
        Ok(())
    }

    /// The steps automatic quality has taken. A game with steps of its own asks
    /// [`AutoQuality::is_on`] each frame, or in a [`Client::on_settings_applied`] listener, which
    /// every step calls.
    pub fn auto_quality(&self) -> &AutoQuality {
        &self.auto_quality
    }

    /// Counts the frame that begins at `now` (ns) for automatic quality, and applies the settings
    /// again when it took or gave back a step. A hidden page and a replay do not count: their
    /// frames say nothing of the game's speed.
    fn auto_quality_frame(&mut self, now: u64) {
        let last = self.frame_began.replace(now);
        let stepped = self.frame_shots || self.input.replay_dt().is_some();
        let (Some(target_s), Some(last)) = (self.auto_target_s, last) else {
            return;
        };
        // Nor does one still making its pipelines: loading is not slowness.
        let loading = !self.renderer.last_report().pending_features.is_empty();
        if stepped || loading || self.page_pause.hidden() {
            self.auto_quality.interrupted();
            return;
        }
        #[cfg(feature = "world")]
        let resolution_at_floor = self
            .features
            .world
            .as_ref()
            .is_some_and(|w| w.post.drs_at_floor());
        #[cfg(not(feature = "world"))]
        let resolution_at_floor = false;
        #[cfg(feature = "world")]
        if let Some(world) = &self.features.world
            && let Some(pace) = world.post.gpu_pace()
            && pace.frame != self.pace_frame
        {
            self.pace_frame = pace.frame;
            self.auto_quality.gpu(euc_settings::GpuPace {
                frame_ms: pace.frame_ms,
                fixed_ms: pace.fixed_ms,
                work: pace.work,
            });
        }
        self.record_frame_time(FrameTime {
            interval_s: seconds(now.saturating_sub(last)) as f32,
            target_s,
            resolution_at_floor,
        });
    }

    /// Judges one frame's time for automatic quality. The client does this each frame; a test or
    /// a benchmark may feed times of its own.
    pub fn record_frame_time(&mut self, frame: FrameTime) {
        let level = self.auto_quality.frame(frame);
        if let Some(note) = self.auto_quality.take_note() {
            let found = match note {
                QualityNote::ChipSlowed(times) => format!(
                    "the graphics chip runs {times:.1} times slower than at its best, so the \
                     steps are kept"
                ),
                QualityNote::NoHelp => "the steps did not make frames faster, so they are given \
                                        back one at a time"
                    .into(),
                QualityNote::Helped => {
                    "giving a step back made frames slower, so the steps are kept".into()
                }
            };
            report!("{}: automatic quality: {found}", self.program);
        }
        let Some(level) = level else {
            return;
        };
        let taken = self.auto_quality.taken();
        report!(
            "{}: automatic quality: step {level} of {}{}",
            self.program,
            self.auto_quality.ladder().steps.len(),
            taken
                .last()
                .map_or(String::new(), |s| format!(" ({})", s.name))
        );
        self.apply_settings();
    }

    /// The page's quality at its first whole frame (VER-52): the preset in effect and, with the
    /// world features, post's render scale, for `xtask web-budget`'s report.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn first_frame_line(&self) -> String {
        #[cfg(feature = "world")]
        if let Some(world) = &self.features.world {
            return format!(
                "euc: first frame quality {:?}, render scale {:.2}",
                self.settings.quality(),
                world.post.render_scale()
            );
        }
        format!("euc: first frame quality {:?}", self.settings.quality())
    }

    /// A page's first launch once its GPU's facts have landed (SET-14): the recommended preset,
    /// recorded and applied, or why there is none.
    fn rank_gpu(&mut self, facts: Option<&euc_settings::AdapterFacts>) {
        let program = &self.program;
        if facts.is_none() {
            report!(
                "{program}: settings: the GPU could not be ranked: the browser reports no memory and the timed pass could not be read without waiting"
            );
            return;
        }
        match self.settings.first_launch_since(facts, self.gpu_since) {
            Ok(Some((tier, true))) => {
                report!("{program}: settings: the GPU on this page recommends {tier:?}");
                self.apply_settings();
            }
            Ok(Some((tier, false))) => report!(
                "{program}: settings: the GPU on this page recommends {tier:?}; the quality chosen since the window opened stays"
            ),
            Ok(None) => {}
            Err(e) => report!("{program}: settings: {e}"),
        }
    }

    /// Whether a page's GPU ranking is still on its way (SET-14): the first launch's preset is
    /// recorded when it lands, a few frames after the window opened.
    pub fn ranking_gpu(&self) -> bool {
        self.gpu_facts.is_some()
    }

    /// Ranks the GPU from `facts` as they land, polled in each [`Client::begin_frame`], then
    /// records and applies the first launch's preset: what a page's first launch starts by itself
    /// (SET-14). A tool or test may start one on a client it opened another way.
    pub fn rank_gpu_later(&mut self, facts: PendingFacts) {
        self.gpu_facts = Some(facts);
        self.gpu_since = self.settings.quality_edits();
    }

    /// Calls `listener` with the player's settings now and at the end of every
    /// [`Client::apply_settings`]: at start and after each change. It is how the player's
    /// settings reach a part of the engine the client does not own, such as a world's camera
    /// shake (`ShakeSettingsFeed::publish_from` in `euc_gameplay`, GAME-52).
    pub fn on_settings_applied(
        &mut self,
        mut listener: impl FnMut(&dyn Fn(&str) -> Option<SettingValue>) + Send + 'static,
    ) {
        let settings = &self.settings;
        listener(&|k| settings.value(k));
        self.settings_listeners.push(Box::new(listener));
    }

    /// Puts the window in `display`'s mode. A browser page has no monitors or resolutions: its
    /// window mode is the page's fullscreen ([`Client::set_fullscreen`]).
    pub fn apply_display(&mut self, display: &DisplaySettings) {
        if cfg!(target_arch = "wasm32") {
            self.set_fullscreen(display.mode != WindowMode::Windowed);
            return;
        }
        if let Some(window) = self.window()
            && let Err(e) = display.apply(window)
        {
            report!("{}: display: {e}", self.program);
        }
    }

    /// Lists the monitors again, for the Settings screen's display rows. Call it when the
    /// screen opens.
    pub fn refresh_monitors(&mut self) {
        self.monitors = self.window().map(monitors).unwrap_or_default();
    }

    /// The monitors the display rows offer, as last listed.
    pub fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    /// What the Settings screen shows on `page` this frame, with the player's sticks.
    pub fn settings_screen(&self, page: Page) -> ScreenState {
        let map = self.input.map();
        let raw = [Side::Left, Side::Right].map(|side| map.raw_stick(PLAYER, side));
        let mut state = self.settings.screen_state(Some(page), &self.monitors, raw);
        state.view.bindings = self
            .settings
            .binding_rows(map, PLAYER, self.input.game_actions());
        state
    }

    /// Where a rebind the Controls page started stands, after [`Input::sample`] this frame;
    /// `None` with no rebind. A captured control is already saved and bound.
    pub fn poll_rebind(&mut self) -> Option<RebindProgress> {
        match self.settings.poll_rebind(&self.input.runtime.map) {
            Ok(progress) => progress,
            Err(e) => {
                report!("{}: settings: {e}", self.program);
                None
            }
        }
    }

    /// Carries out what the player did on the Settings screen, open on `page`: saves and
    /// applies a changed row, puts the window in a new display mode or back, and says what the
    /// screen does next.
    pub fn run_settings(&mut self, command: ScreenCommand, page: Page) -> SettingsStep {
        match self.settings.run(command, page, &self.monitors) {
            Ok(ScreenEffect::None) => SettingsStep::Stay,
            Ok(ScreenEffect::Page(page)) => SettingsStep::Page(page),
            Ok(ScreenEffect::Changed) => {
                self.apply_settings();
                SettingsStep::Stay
            }
            Ok(ScreenEffect::Display(display)) => {
                self.apply_display(&display);
                SettingsStep::Stay
            }
            Ok(ScreenEffect::Leave(display)) => {
                self.settings.cancel_rebind(&mut self.input.runtime.map);
                if let Some(display) = display {
                    self.apply_display(&display);
                }
                SettingsStep::Leave
            }
            Ok(ScreenEffect::Rebind(at)) => {
                let map = &mut self.input.runtime.map;
                if let Err(e) = self.settings.start_rebind(map, PLAYER, at) {
                    report!("{}: settings: {e}", self.program);
                }
                SettingsStep::Stay
            }
            Ok(ScreenEffect::Conflict(choice)) => {
                let map = &mut self.input.runtime.map;
                if let Err(e) = self.settings.answer_conflict(map, choice) {
                    report!("{}: settings: {e}", self.program);
                }
                SettingsStep::Stay
            }
            Err(e) => {
                report!("{}: settings: {e}", self.program);
                SettingsStep::Stay
            }
        }
    }

    /// Captures the cursor for mouse look (locked, or confined where it cannot lock) and hides
    /// it, or lets it go. Raw mouse motion reaches input only while it is captured. Offscreen
    /// clients never capture it. In a browser this is the page's pointer lock, which the browser
    /// grants only during a player's gesture and lets go when the player presses Esc: a lock it
    /// refused or let go is asked for again at the next click or key press. Where the mouse
    /// cannot be captured at all, it stays visible and turns the view near the screen's edges;
    /// [`Client::mouse_look`] says which (PLAT-43).
    pub fn capture_cursor(&mut self, capture: bool) {
        let grab = capture && !self.offscreen;
        if grab == self.captured {
            return;
        }
        let Some(parts) = &self.window else {
            return;
        };
        self.captured = grab;
        let window = &parts.window;
        #[cfg(target_arch = "wasm32")]
        {
            self.page.set_pointer_lock(grab);
            page::set_pointer_lock(window, grab);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if grab {
            self.grab_refused = !grab_cursor(window);
            self.grab_tries = GRAB_TRIES;
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
        }
        // The raw input thread reads the mouse only while it is really the game's.
        self.input
            .raw
            .set_mouse_captured(grab && !self.grab_refused);
        self.show_cursor();
    }

    /// The window gained focus: a capture refused without it is asked for again (X11 refuses one
    /// for a window not yet shown, or while another window holds the mouse).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn focus_gained(&mut self) {
        self.grab_tries = GRAB_TRIES;
    }

    /// Asks again for a capture the window system refused: as the player clicks, and for the
    /// first frames the window has focus.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn retry_capture(&mut self) {
        let Some(parts) = &self.window else {
            return;
        };
        if self.captured && self.grab_refused && grab_cursor(&parts.window) {
            self.grab_refused = false;
            self.input.raw.set_mouse_captured(true);
            self.show_cursor();
        }
    }

    /// How the mouse turns the view now (PLAT-43): captured, waiting for a click the browser
    /// needs first (show "click to play"), or free where it cannot be captured, when it turns
    /// the view near the screen's edges at `input.mouse.edge_look_speed`.
    pub fn mouse_look(&self) -> MouseLook {
        #[cfg(target_arch = "wasm32")]
        if let Some(parts) = &self.window {
            return self.page.mouse_look(page::pointer_locked(&parts.window));
        }
        match (self.captured, self.grab_refused) {
            (false, _) => MouseLook::Off,
            (true, false) => MouseLook::Captured,
            (true, true) => MouseLook::Free,
        }
    }

    /// Shows the cursor unless the mouse is captured, so a player can see a free one.
    fn show_cursor(&mut self) {
        let show = self.mouse_look() != MouseLook::Captured;
        if show != self.cursor_shown
            && let Some(parts) = &self.window
        {
            parts.window.set_cursor_visible(show);
            self.cursor_shown = show;
        }
    }

    /// The mouse left the window.
    pub(crate) fn cursor_left(&mut self) {
        self.cursor = None;
    }

    /// Turns the view for a free mouse near an edge, as the mouse motion that would turn it as
    /// far in `dt` seconds: the game's look actions, the late latch and a recording see no
    /// difference from a captured mouse.
    fn edge_look(&mut self, dt: f32) {
        #[cfg(target_arch = "wasm32")]
        if page::take_lock_refused() {
            self.page.lock_refused(now_ns());
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(parts) = &self.window {
            let locked = page::pointer_locked(&parts.window);
            self.page.observe_pointer_lock(locked, now_ns());
        }
        let focused = self.window.as_ref().is_some_and(|p| p.window.has_focus());
        #[cfg(not(target_arch = "wasm32"))]
        if self.grab_refused && focused && self.grab_tries > 0 {
            self.grab_tries -= 1;
            self.retry_capture();
        }
        self.show_cursor();
        if self.mouse_look() != MouseLook::Free
            || !focused
            || self.input.replaying()
            || !steers_with_mouse(&self.input)
        {
            return;
        }
        let Some(cursor) = self.cursor else {
            return;
        };
        let (w, h) = self.size();
        let runtime = &self.input.runtime;
        let turn = runtime.edge_look().turn(cursor, [w as f32, h as f32]);
        if let Some(kind) = edge_motion(turn, dt, runtime.mouse().degrees_per_count()) {
            self.input.push(RawInputEvent {
                device: DeviceId::MOUSE,
                t_ns: now_ns(),
                kind,
            });
        }
    }

    /// Whether the cursor is captured. In a browser, only while the page holds the pointer
    /// lock, so mouse motion does not turn the view after the player pressed Esc.
    pub fn cursor_captured(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        if let Some(window) = self.window() {
            return self.captured && page::pointer_locked(window);
        }
        self.captured && !self.grab_refused
    }

    /// Borderless fullscreen, or back to the window, leaving the player's display rows as they
    /// are. In a browser the canvas fills the screen: the browser grants that only during a
    /// player's gesture, so a request it refused is made again at the next click or key press,
    /// and a fullscreen the player left with Esc is not. Offscreen clients have no window.
    pub fn set_fullscreen(&mut self, on: bool) {
        let Some(parts) = self.window.as_ref().filter(|_| !self.offscreen) else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        {
            self.page.set_fullscreen(on);
            page::set_fullscreen(&parts.window, on);
        }
        #[cfg(not(target_arch = "wasm32"))]
        parts
            .window
            .set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
    }

    /// Whether the window (in a browser, the canvas) is fullscreen.
    pub fn fullscreen(&self) -> bool {
        self.window().is_some_and(|w| w.fullscreen().is_some())
    }

    /// A player's gesture in a browser (a click, a touch, or a key other than Escape), during
    /// which the page may enter fullscreen and lock the pointer: asks for what the game wants
    /// and the page lacks. The runner calls it as the gesture's event arrives.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn page_gesture(&mut self) {
        let Some(parts) = &self.window else {
            return;
        };
        let window = &parts.window;
        // An answer to an earlier ask is not this click's.
        if page::take_lock_refused() {
            self.page.lock_refused(now_ns());
        }
        let ask = self
            .page
            .gesture(page::is_fullscreen(window), page::pointer_locked(window));
        if ask.pointer_lock {
            page::set_pointer_lock(window, true);
        }
        if ask.fullscreen {
            page::set_fullscreen(window, true);
        }
    }

    /// Whether the page is hidden (another tab, a minimised browser, a phone's home screen;
    /// PLAT-38). While it is, and [`ClientDesc::pause_when_hidden`] is on, the client has paused
    /// its sound and holds its clock. Always false in a native window.
    pub fn page_hidden(&self) -> bool {
        self.page_pause.hidden()
    }

    /// Starts watching the page for being hidden and shown, and the canvas's context menu
    /// (PLAT-38). `wake` reaches the event loop, which then calls [`Client::poll_page`]: a
    /// hidden page draws no frames, so the events cannot wait for one. A page opened in a
    /// background tab starts hidden.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn watch_page(&mut self, wake: impl Fn() + 'static) {
        use winit::platform::web::WindowExtWebSys;
        let Some(canvas) = self.window().and_then(|w| w.canvas()) else {
            return;
        };
        self.page_watch = page::PageWatch::start(&canvas, self.canvas_context_menu, wake);
        if self
            .page_watch
            .as_ref()
            .is_some_and(page::PageWatch::hidden_now)
        {
            self.page_event(PageEvent::Hidden);
        }
    }

    /// Applies the page events since the last call.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn poll_page(&mut self) {
        let events = self
            .page_watch
            .as_ref()
            .map(page::PageWatch::take)
            .unwrap_or_default();
        for event in events {
            self.page_event(event);
        }
    }

    /// The page was hidden or shown again ([`page_actions`]). Hidden, its sound is muted at
    /// once, whatever `snd.mute_unfocused` says, since no frame runs to send it, and with
    /// pausing on the output is paused too; shown, the player's mix, the window's focus and the
    /// output come back and the frame clock restarts, so the first frame back is one step, not
    /// the time away.
    #[cfg(target_arch = "wasm32")]
    fn page_event(&mut self, event: PageEvent) {
        let actions = page_actions(&mut self.page_pause, event);
        if let (Some(audio), Some(mute)) = (&mut self.audio, actions.mute) {
            let settings = &self.settings;
            let mut mix = MixSettings::from_settings(|k| settings.value(k));
            mix.mute_unfocused |= mute;
            audio.engine.set_mix_settings(mix);
            let focused = !mute && self.window.as_ref().is_some_and(|p| p.window.has_focus());
            audio.engine.set_focused(focused);
            audio.engine.update();
        }
        if let (Some(audio), Some(paused)) = (&mut self.audio, actions.pause_audio)
            && let Err(e) = audio.engine.set_output_paused(paused)
        {
            crate::web::warn(&format!("could not pause the sound: {e}"));
        }
        if actions.restart_clock {
            self.restart_clock();
        }
    }

    /// Draws the world from `camera` at [`Client::time`], with the UI the game last submitted
    /// on top: to the window, or offscreen, where `capture` saves the frame as a PNG. A frame
    /// the window cannot show is reported on stderr and skipped.
    ///
    /// When the GPU device is lost, the client writes its crash report (the passes that were on
    /// the GPU) and builds a new device, renderer and features, and the swapchain for the window;
    /// [`Client::take_device_lost`] then says so, and the game reloads what it uploaded. It
    /// returns an error, for the game to exit, only when no new device can be made.
    ///
    /// On a page the new device arrives asynchronously (RHI-34): until it does, nothing is
    /// drawn and [`Client::recovering`] is true.
    pub fn render(&mut self, camera: &Camera, capture: Option<&Path>) -> Result<(), String> {
        if self.recovering() {
            return Ok(());
        }
        #[cfg(feature = "world")]
        self.stream_textures(camera);
        if capture.is_none() && !self.draws_this_frame() {
            return Ok(());
        }
        if capture.is_none() && self.shot_warm.is_some() && self.frame_shots {
            // The frames that were not drawn took no time, so materials may still compile.
            self.features.wait_for_materials();
        }
        let drawn = self.draw(camera, capture);
        if self.renderer.device().is_lost() {
            self.recover_device()?;
            return Ok(());
        }
        self.frames_on_device = self.frames_on_device.saturating_add(1);
        // It works after all: an early loss long ago does not count towards giving up.
        #[cfg(not(target_arch = "wasm32"))]
        if self.frames_on_device == PROVEN_FRAMES {
            self.tries.worked(self.renderer.device().info());
        }
        drawn
    }

    /// Steps the texture streamer from `camera` and uploads the textures whose levels changed
    /// (IO-27): before the frame draws, so it samples them.
    #[cfg(feature = "world")]
    fn stream_textures(&mut self, camera: &Camera) {
        let Ok(world) = self.features.world() else {
            return;
        };
        let Ok(mut runtime) = world.materials.lock() else {
            return;
        };
        let (_, h) = self.size();
        let view = euc_io::StreamView {
            height_px: h as f32,
            proj_y: 1.0 / (camera.fov_y * 0.5).tan(),
        };
        self.texture_streaming.tick(
            self.content.io(),
            &mut runtime,
            camera.position,
            view,
            f64::from(self.real_time),
        );
    }

    /// The texture streamer's counters (IO-27).
    #[cfg(feature = "world")]
    pub fn texture_streaming(&self) -> crate::TextureStreamStats {
        self.texture_streaming.stats()
    }

    /// The levels of texture `texture` (its index in the scene file) of the scene at `path`,
    /// when it streams and a spawn draws it: `None` for a texture that loaded whole.
    #[cfg(feature = "world")]
    pub fn streamed_texture_level(
        &self,
        path: &str,
        texture: usize,
    ) -> Option<euc_io::streaming::LevelState> {
        self.texture_streaming.level(path, texture)
    }

    /// Whether a page is waiting for the device that replaces a lost one (RHI-34): the runner
    /// then neither steps the game nor draws. Always false off the web, where recovery is
    /// synchronous.
    pub fn recovering(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        return self.page_recovery.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        false
    }

    /// A renderer still not ready after [`UNREADY_REPORT_NS`] says once which features it waits
    /// for, on the console and a page's loading line (the #908 review's F3). It never draws
    /// anyway: that frame would be partial.
    fn wait_for_renderer(&mut self) {
        let now = now_ns();
        let since = *self.unready_since.get_or_insert(now);
        if self.unready_said || now.saturating_sub(since) < UNREADY_REPORT_NS {
            return;
        }
        self.unready_said = true;
        let mut waiting = self.renderer.pending_features();
        if waiting.is_empty() {
            waiting.clone_from(&self.renderer.last_report().pending_features);
        }
        // A feature drawing with pipelines it is replacing is not held, but settling waits for
        // it too (the #908 review's H1).
        if waiting.is_empty() {
            waiting.clone_from(&self.renderer.last_report().rebuilding_features);
        }
        // A pipeline that failed while it settled stalls the wait: the line names the error.
        let line = match (&self.frame_error, waiting.is_empty()) {
            (Some(error), true) => format!("{}: renderer: {error}", self.program),
            _ => format!(
                "{}: renderer: still compiling pipelines for {}",
                self.program,
                waiting.join(", ")
            ),
        };
        report!("{line}");
        #[cfg(target_arch = "wasm32")]
        crate::web::set_status(&line);
    }

    fn draw(&mut self, camera: &Camera, capture: Option<&Path>) -> Result<(), String> {
        self.frame_checks.poll();
        // On a page the renderer's pipelines settle on a later poll (REND-47): until then no
        // frame is drawn to the window, so a page never shows a partial one, and it keeps its
        // loading line. Once ready, frames are drawn off screen until one holds nothing, since
        // a feature may make pipelines in its first frame. Natively the renderer is settled
        // when made.
        if !self.renderer.settled() {
            self.renderer.device().poll();
            if self.renderer.ready() {
                let (w, h) = self.size();
                let mut warm =
                    View::perspective(OFFSCREEN_VIEW, camera.position, camera.fov_y, w, h);
                warm.rotation = camera.rotation;
                warm.fade = camera.fade;
                warm.lens_shift = camera.shift;
                let result = self.renderer.render(&FrameInput {
                    views: std::slice::from_ref(&warm),
                    time: self.time,
                });
                frame_result(&mut self.frame_error, &self.program, result.map(|_| ()));
            }
            if !self.renderer.settled() {
                self.wait_for_renderer();
                return Ok(());
            }
        }
        self.unready_since = None;
        let (w, h) = self.size();
        let mut view = View::perspective(WINDOW_VIEW, camera.position, camera.fov_y, w, h);
        view.rotation = camera.rotation;
        view.fade = camera.fade;
        view.lens_shift = camera.shift;
        let time = self.time;
        let offscreen = self.offscreen;
        // A picture held smaller than the window is drawn into its own image, which is then
        // enlarged to the window's (POST-40).
        let mut small = None;
        if offscreen || !self.enlarges() {
            self.enlarger = None;
        } else if let Some(parts) = &self.window {
            let format = parts.swapchain.format();
            match smaller_image(&mut self.enlarger, self.renderer.device(), format, [w, h]) {
                Ok(image) => small = Some(image),
                Err(e) => {
                    report!("{}: the picture is drawn at full size: {e}", self.program);
                    self.max_output_height = 0;
                    self.enlarger = None;
                    return Ok(());
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(old) = self.first_image.take() {
            self.renderer.device().destroy_texture(old);
        }
        match self.window.as_mut().filter(|_| !offscreen) {
            Some(parts) => {
                if capture.is_some() {
                    return Err("frames are captured offscreen; open the client offscreen".into());
                }
                // A driver may build a program only when it is first drawn with, and the window's
                // image cannot be shown until then. So a device's first picture goes to an image
                // of its own, and the window keeps what it shows and answers (KERN-61).
                #[cfg(not(target_arch = "wasm32"))]
                if self.frames_on_device == 0 {
                    let target = match small {
                        Some(small) => small,
                        None => *self.first_image.insert(first_image(
                            self.renderer.device(),
                            parts.swapchain.format(),
                            [w, h],
                        )?),
                    };
                    let view = view.with_target(ViewTarget::Texture(target));
                    let result = self.renderer.render(&FrameInput {
                        views: std::slice::from_ref(&view),
                        time,
                    });
                    frame_result(&mut self.frame_error, &self.program, result.map(|_| ()));
                    return Ok(());
                }
                // A page's ratio can change with no resize event for the canvas (a zoom that
                // keeps its device pixels), so the swapchain follows the size each frame.
                if cfg!(target_arch = "wasm32") {
                    let _ = parts.swapchain.resize([w, h]);
                }
                match parts.swapchain.acquire() {
                    Ok(Some(image)) => {
                        let target = small.unwrap_or(image.texture());
                        let view = view.with_target(ViewTarget::Texture(target));
                        self.latency.mark(LatencyPoint::RenderSubmit, now_ns());
                        let result = self.renderer.render(&FrameInput {
                            views: std::slice::from_ref(&view),
                            time,
                        });
                        frame_result(&mut self.frame_error, &self.program, result.map(|_| ()));
                        if let (Some(_), Some(enlarger)) = (small, &self.enlarger) {
                            enlarger.enlarge(image.texture());
                        }
                        #[cfg(feature = "world")]
                        draw_boot_warmup(
                            &self.program,
                            self.renderer.device(),
                            &self.warmup,
                            &mut self.warmup_bar,
                            image.texture(),
                        );
                        self.frame_checks.start(
                            self.renderer.device(),
                            image.texture(),
                            parts.swapchain.readable(),
                        );
                        parts.swapchain.present(image);
                        self.frame_checks.after_present();
                        self.latency.mark(LatencyPoint::Present, now_ns());
                        // The driver survived its cache blob (RHI-19): the marker clears once this
                        // frame's fence completes, and not on a frame that lost the device (RHI-31).
                        self.renderer.device().pipeline_cache().mark_first_frame();
                    }
                    Ok(None) => {}
                    Err(e) => report!("{}: swapchain: {e}", self.program),
                }
                Ok(())
            }
            None => {
                view.id = OFFSCREEN_VIEW;
                // Offscreen frames are submitted but never presented.
                self.latency.mark(LatencyPoint::RenderSubmit, now_ns());
                self.renderer
                    .render(&FrameInput {
                        views: std::slice::from_ref(&view),
                        time,
                    })
                    .map_err(|e| e.to_string())?;
                self.renderer.device().pipeline_cache().mark_first_frame();
                match capture {
                    Some(path) => self.save_capture(path),
                    None => self.take_frame_shot(),
                }
            }
        }
    }

    /// Says which of the lighting's two programs the view got, and what kept it from the short one
    /// (SET-25): once the settings have taken hold, and only when it is not what was said last.
    #[cfg(feature = "world")]
    fn tell_lighting(&mut self) {
        if self.lighting_due.is_none_or(|due| self.frames < due)
            || !self.renderer.last_report().pending_features.is_empty()
        {
            return;
        }
        let Some(world) = &self.features.world else {
            return;
        };
        let stats = world.lighting.stats();
        // No lit view yet, such as behind a menu: look again next frame.
        if stats.froxels == 0 {
            return;
        }
        self.lighting_due = None;
        if self.lighting_told == Some(stats.whole_for) {
            return;
        }
        self.lighting_told = Some(stats.whole_for);
        let reasons = stats.whole_reasons();
        let found = if reasons.is_empty() {
            "the short program".into()
        } else {
            format!("the whole program, for {}", reasons.join(", "))
        };
        report!("{}: lighting: {found}", self.program);
    }

    /// Says once when the materials' own draws alone would slow a computer's CPU (REND-68). Looks
    /// at one frame in 256: a game's steady state is what counts.
    #[cfg(feature = "world")]
    fn warn_of_material_draws(&mut self) {
        if self.told_material_draws || !self.frames.is_multiple_of(256) {
            return;
        }
        let counters = self
            .renderer
            .feature_counters(euc_materials::MaterialFeature::NAME);
        let count = |name| {
            let found = counters.iter().find(|(counter, _)| *counter == name);
            found.map_or(0, |(_, n)| *n)
        };
        let draws = count("raster.draws");
        if draws > MANY_MATERIAL_DRAWS {
            self.told_material_draws = true;
            let advice = if self.pipeline == PipelineKind::VisBuffer {
                "share the masked ones"
            } else {
                "share materials, or use the visbuffer pipeline"
            };
            report!(
                "{}: renderer: {} materials take up to {draws} draws a frame: {advice}",
                self.program,
                count("drawn"),
            );
        }
    }

    /// Asks for the next frame drawn to the window to be read back and the colours at `points`
    /// (window pixels, from the top left, at [`Client::size`]) logged on a later frame, as
    /// `euc: frame check <label> <name>@<x>,<y>=<r>,<g>,<b> ...` (VER-40). Nothing waits, so a
    /// page checks its own frame where a screenshot of a WebGPU canvas is blank. Only a page's
    /// window is checked (its WebGPU canvas copied before the present, its WebGL2 canvas read
    /// after it), and only with [`ClientDesc::frame_checks`]; otherwise the check logs
    /// `euc: frame check <label> failed: ...`.
    /// Offscreen frames are not checked: capture them instead.
    pub fn check_frame(&mut self, label: &str, points: &[(&str, [u32; 2])]) {
        self.frame_checks.ask(label, points);
    }

    /// Whether a frame check asked for has not logged its line yet, after looking for its
    /// colours. A game that stops drawing after the checked frame, to keep it on the canvas, calls
    /// this until it is false; [`Client::render`] looks for them too.
    pub fn frame_check_pending(&mut self) -> bool {
        self.renderer.device().poll();
        self.frame_checks.poll();
        self.frame_checks.pending()
    }

    /// The graphics adapters that could not run the game, so another is in use: the one of
    /// `renderer().device().info()` (KERN-60). Empty on nearly every computer, and always in a
    /// browser. An adapter that failed once and then drew for a while is not in it.
    pub fn failed_adapters(&self) -> Vec<FailedAdapter> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.tries.failed_beside(self.renderer.device().info());
        #[cfg(target_arch = "wasm32")]
        Vec::new()
    }

    /// The device loss the client last recovered from, once: the game reloads its content
    /// when this returns one.
    pub fn take_device_lost(&mut self) -> Option<DeviceLost> {
        self.device_lost.take()
    }

    /// Sends crash reports for a lost device under `base` (`<base>/crashes/<session>/`), or
    /// nowhere. A windowed client starts with the platform's logs folder, an offscreen one with
    /// none.
    pub fn set_crash_base(&mut self, base: Option<PathBuf>) {
        self.crash_base = base;
    }

    /// Writes the lost device's report and replaces the device, renderer, features, swapchain
    /// and low-latency provider. The window keeps its size and settings.
    /// The first half of a recovery: the loss's summary and crash report, or `None` when the
    /// device is not lost.
    fn begin_recovery(&mut self) -> Option<DeviceLost> {
        let old = self.renderer.device();
        let info = old.lost_info()?;
        report!("{}: {}", self.program, info.summary(old.label()));
        let report = match &self.crash_base {
            Some(base) => match old.write_lost_report(&euc_diagnostics::crash_dir(base)) {
                Ok(path) => path,
                Err(e) => {
                    report!("{}: crash report: {e}", self.program);
                    None
                }
            },
            None => None,
        };
        Some(DeviceLost { info, report })
    }

    /// Says which adapter is in use once another one failed.
    #[cfg(not(target_arch = "wasm32"))]
    fn report_adapter(&self) {
        if !self.failed_adapters().is_empty() {
            let used = adapter_name(self.renderer.device().info());
            report!("{}: using {used}", self.program);
        }
    }

    /// Recovers from a lost device off the web: [`Client::begin_recovery`], a new device made
    /// with a blocking wait, then [`Client::finish_recovery`].
    #[cfg(not(target_arch = "wasm32"))]
    fn recover_device(&mut self) -> Result<(), String> {
        let old = self.renderer.device().clone();
        let Some(lost) = self.begin_recovery() else {
            return Ok(());
        };
        // Lost before it drew much: the adapter may not run the game at all, so another goes
        // first. One that drew for a while is asked again first.
        if self.frames_on_device < PROVEN_FRAMES {
            self.tries.fail(old.info(), &lost.info.summary(old.label()));
        }
        drop(old);
        let Some(WindowParts { window, swapchain }) = self.window.take() else {
            // As at start, a headless client keeps its pipelines in memory: two recovering
            // in one process must not share the program's pipeline cache file.
            let device = Device::headless_with(&device_desc(&self.program, None))
                .map_err(|e| format!("GPU device lost and not recreated: {e}"))?;
            let format = self.renderer.output_format();
            return self.finish_recovery(device, format, lost);
        };
        // The old surface goes before the new one is made from the same window.
        drop(swapchain);
        loop {
            let settings = &self.settings;
            let lookup = |k: &str| settings.value(k);
            let ask = DeviceAsk::new(&self.program, &lookup, self.backend, 2)
                .on_adapter(self.adapter.clone());
            let (device, surface) = window_device(&window, &ask, &mut self.tries)
                .map_err(|e| format!("GPU device lost and not recreated: {e}"))?;
            let info = device.info().clone();
            let readable = self.frame_checks.enabled();
            let made = window_swapchain(
                &device,
                surface,
                &window,
                &lookup,
                readable,
                self.plain_output,
            )
            .and_then(|swapchain| {
                self.rebuild(&device, swapchain.format())?;
                if device.is_lost() {
                    return Err(lost_reason(&device));
                }
                Ok(swapchain)
            });
            match made {
                Ok(swapchain) => {
                    self.window = Some(WindowParts { window, swapchain });
                    self.device_lost = Some(lost);
                    self.report_adapter();
                    return Ok(());
                }
                Err(e) => {
                    report!("{}: {}: {e}", self.program, adapter_name(&info));
                    self.tries.fail(&info, &e);
                }
            }
        }
    }

    /// Recovers from a lost device on a page (RHI-34): [`Client::begin_recovery`], then a
    /// task awaits a new device for the same canvas on the lost device's backend (a canvas
    /// that gave a `webgpu` context cannot give a `webgl2` one), and
    /// [`Client::poll_recovery`] finishes once it lands. A second loss before then starts no
    /// second task: nothing draws meanwhile.
    #[cfg(target_arch = "wasm32")]
    fn recover_device(&mut self) -> Result<(), String> {
        if self.page_recovery.is_some() {
            return Ok(());
        }
        let backend = self.renderer.device().info().backend;
        let Some(lost) = self.begin_recovery() else {
            return Ok(());
        };
        let Some(WindowParts { window, swapchain }) = self.window.take() else {
            return Err("GPU device lost on a page with no canvas".into());
        };
        // The old surface goes before the new one is made from the same canvas.
        drop(swapchain);
        let slot = RecoverySlot::default();
        let landed = Arc::clone(&slot);
        let task_window = Arc::clone(&window);
        let desc = device_desc(&self.program, Some(&|k| self.settings.value(k)));
        wasm_bindgen_futures::spawn_local(async move {
            let mut tries = 0;
            let device = loop {
                let made = page_device(&task_window, desc.clone(), page_backend_for(backend))
                    .await
                    .and_then(|(device, surface)| {
                        let got = device.info().backend;
                        if got == backend {
                            Ok((device, surface))
                        } else {
                            Err(format!(
                                "GPU device lost on {} and recreated only on {}",
                                backend.name(),
                                got.name()
                            ))
                        }
                    });
                tries += 1;
                if made.is_ok() || tries >= RECOVERY_TRIES {
                    break made;
                }
                // The page's timer, awaited in this task: nothing blocks the page.
                crate::web::sleep_ms(RECOVERY_RETRY_MS).await;
                crate::web::info(&format!("euc: gpu adapter retry {tries}"));
            };
            if let Ok(mut slot) = landed.lock() {
                *slot = Some(device);
            }
            // Wakes the page's loop, which waits for an event.
            task_window.request_redraw();
        });
        self.page_recovery = Some(PageRecovery { window, lost, slot });
        Ok(())
    }

    /// On a page, finishes a recovery once its task has made the new device (RHI-34): the
    /// swapchain, renderer and features on it, and [`Client::take_device_lost`] then says so.
    /// `Err` when no new device could be made; nothing happens while the task is pending.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn poll_recovery(&mut self) -> Result<(), String> {
        let Some(landed) = self
            .page_recovery
            .as_ref()
            .and_then(|recovery| recovery.slot.lock().ok()?.take())
        else {
            return Ok(());
        };
        let Some(PageRecovery { window, lost, .. }) = self.page_recovery.take() else {
            return Ok(());
        };
        let (device, surface) =
            landed.map_err(|e| format!("GPU device lost and not recreated: {e}"))?;
        let settings = &self.settings;
        let lookup = |k: &str| settings.value(k);
        let readable = self.frame_checks.enabled();
        let swapchain = window_swapchain(
            &device,
            surface,
            &window,
            &lookup,
            readable,
            self.plain_output,
        )?;
        let format = swapchain.format();
        self.window = Some(WindowParts { window, swapchain });
        self.finish_recovery(device, format, lost)?;
        crate::web::info("euc: gpu device recovered");
        // The time away is not one step of play.
        self.restart_clock();
        Ok(())
    }

    /// The second half of a recovery, once the new device exists: [`Client::rebuild`], and the
    /// loss kept for [`Client::take_device_lost`].
    fn finish_recovery(
        &mut self,
        device: Device,
        output_format: euc_rhi::Format,
        lost: DeviceLost,
    ) -> Result<(), String> {
        self.rebuild(&device, output_format)?;
        self.device_lost = Some(lost);
        Ok(())
    }

    /// The renderer and features on a new device, and the canvas's textures uploaded again.
    fn rebuild(&mut self, device: &Device, output_format: euc_rhi::Format) -> Result<(), String> {
        self.enlarger = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.first_image = None;
        }
        let (renderer, features) = built_together(device, || {
            let mut renderer = Renderer::new(
                device,
                RendererDesc {
                    output_format,
                    settings: RendererSettings {
                        pipeline: self.pipeline,
                        ..RendererSettings::default()
                    },
                },
            )
            .map_err(|e| e.to_string())?;
            // The game's canvas handle stays valid: the new feature draws through it, and its
            // textures upload again from their CPU copies.
            let canvas = self.features.canvas.clone();
            let features = Features::add_with(&mut renderer, self.pipeline, self.canvas, canvas)?;
            Ok((renderer, features))
        })?;
        self.features = features;
        // The warm-up's pipelines and its bar belong to the lost device (PKG-19).
        #[cfg(feature = "world")]
        {
            self.warmup = None;
            self.warmup_bar = None;
        }
        if let Some(canvas) = &self.features.canvas {
            canvas.reupload_all();
        }
        self.renderer = renderer;
        let low_latency = Arc::new(FallbackLatency::for_device(device));
        low_latency.set_enabled(self.low_latency.enabled());
        self.latency.set_pacing_hook(Some(low_latency.clone()));
        self.low_latency = low_latency;
        self.quality = None;
        self.apply_settings();
        self.frames_on_device = 0;
        Ok(())
    }

    /// The last offscreen frame, as 8-bit RGBA rows: width, height and pixels.
    pub fn capture(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let image = self
            .renderer
            .capture(OFFSCREEN_VIEW)
            .map_err(|e| e.to_string())?;
        let rgba = image.to_rgba8().ok_or("capture is not 8-bit RGBA")?;
        Ok((image.width, image.height, rgba))
    }

    /// Saves this frame when a frame shot asks for it: once, on the first draw of the frame.
    fn take_frame_shot(&mut self) -> Result<(), String> {
        if self.frames == 0 || self.shots.first().map(|shot| shot.frame) != Some(self.frame_index())
        {
            return Ok(());
        }
        let shot = self.shots.remove(0);
        if let Some(dir) = shot.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        self.save_capture(&shot.path)?;
        println!("shot {} (frame {})", shot.path.display(), shot.frame);
        Ok(())
    }

    fn save_capture(&self, path: &Path) -> Result<(), String> {
        let (width, height, rgba) = self.capture()?;
        let png =
            euc_asset_pipeline::encode_png(width, height, &rgba).map_err(|e| e.to_string())?;
        std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Takes a screenshot of a settled frame, as a cut: waits for every material pipeline,
    /// starts post's history afresh (exposure settled, new TAA history), draws `warm` frames
    /// `dt` apart on [`Client::time`], then draws once more and saves it to `path`. `draw`
    /// draws one frame of the game with [`Client::render`], passing on the capture path it is
    /// given. Prints the shot and its settled exposure on stdout.
    pub fn shot(
        &mut self,
        path: &Path,
        warm: usize,
        dt: f32,
        mut draw: impl FnMut(&mut Client, Option<&Path>) -> Result<(), String>,
    ) -> Result<(), String> {
        if !self.offscreen {
            return Err("screenshots are drawn offscreen; open the client offscreen".into());
        }
        // Frames first, so the temporal passes (AO, GI, TAA) and materials settle.
        self.features.wait_for_materials();
        #[cfg(feature = "world")]
        if let Some(world) = &self.features.world {
            world.post.reset_history();
        }
        for _ in 0..warm {
            self.time += dt;
            self.real_time += dt;
            draw(self, None)?;
        }
        draw(self, Some(path))?;
        self.print_shot(path);
        Ok(())
    }

    /// Prints a saved shot and, with the world features, its settled exposure, for checking the
    /// look without opening the picture.
    fn print_shot(&self, path: &Path) {
        #[cfg(feature = "world")]
        if let Some(world) = &self.features.world
            && let Ok(e) = world.post.exposure(self.renderer.device(), OFFSCREEN_VIEW)
        {
            println!(
                "shot {} (EV100 {:.1}, metered {:.1}, render scale {:.2})",
                path.display(),
                e.ev100,
                e.metered_ev100,
                world.post.render_scale()
            );
            return;
        }
        println!("shot {}", path.display());
    }

    /// The cursor as a pixel of the canvas frame the game submitted last, from `(0, 0)` at its
    /// top left. `None` with no canvas, before the first frame, before the cursor has moved
    /// over the window, or with the cursor in the borders.
    pub fn cursor_canvas(&self) -> Option<[f32; 2]> {
        let cursor = self.input.map().cursor(PLAYER)?;
        let layout = self.features.canvas.as_ref()?.layout()?;
        let (w, h) = self.size();
        layout.window_to_canvas(w, h, [cursor.x, cursor.y])
    }

    /// Draws the canvas the game last submitted, with the UI on top, as [`Client::render`]
    /// does for a 3D game. A 2D client has no camera. A client with both draws the world from
    /// a stand-in camera behind a canvas frame that covers it; to show the world, submit an
    /// overlay frame and call [`Client::render`] with the camera.
    pub fn render_2d(&mut self, capture: Option<&Path>) -> Result<(), String> {
        self.features.canvas()?;
        self.render(&Camera::new(WorldPos::ORIGIN, Quat::IDENTITY, 1.0), capture)
    }

    pub(crate) fn request_redraw(&self) {
        if let Some(window) = self.window() {
            window.request_redraw();
        }
    }
}

/// What the process sets up once before a client's renderer, whatever adapter it ends up on.
pub(crate) struct Process {
    crash_base: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) watchdog: Option<euc_platform::Watchdog>,
}

/// Sends what the engine reports to the game's hook, and a window's to its log file (PLAT-49).
fn start_reports(desc: &ClientDesc, settings: &PlayerSettings) {
    if let Some(hook) = &desc.log_hook {
        euc_platform::set_report_hook(Some(Arc::clone(hook)));
    }
    if cfg!(target_arch = "wasm32") || desc.offscreen || !desc.log_file {
        return;
    }
    let named = settings.value(LOG_DIR_KEY).and_then(|v| match v {
        SettingValue::Text(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => None,
    });
    let Some(dir) = named.or_else(|| known_dir(&desc.program, KnownDir::Logs).ok()) else {
        return;
    };
    let release = running_release().map_or_else(
        || euc_diagnostics::DEV_RELEASE.to_string(),
        |release| release.to_hex(),
    );
    euc_platform::open_report_file(
        &dir.join(format!("{}.log", desc.program)),
        &format!(
            "{} {release} on {} {}",
            desc.program,
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    );
}

/// Crash reports, the hang watchdog, strict maths and the memory budgets.
fn start_process(desc: &ClientDesc, settings: &PlayerSettings) -> Process {
    let program = &desc.program;
    // Before anything can report: crash reports, the hang watchdog and telemetry all name
    // the installed manifest's release (PKG-14).
    if let Some(release) = running_release() {
        euc_diagnostics::set_release_id(release.to_hex());
    }
    let crash_base = if desc.offscreen {
        None
    } else {
        known_dir(program, KnownDir::Logs).ok()
    };
    #[cfg(not(target_arch = "wasm32"))]
    let watchdog = crash_base
        .as_deref()
        .and_then(|base| start_crash_handling(&desc.kernel, base, program));
    // `math.strict` needs a restart, so it is applied once, here, before any simulation.
    euc_math::apply_settings(desc.strict_math);
    configure_memory(program, &desc.budget_profiles, &|k| settings.value(k));
    euc_math::assert_fp_environment();
    Process {
        crash_base,
        #[cfg(not(target_arch = "wasm32"))]
        watchdog,
    }
}

/// The renderer and the standard features `desc` asks for, on `device`.
pub(crate) fn renderer_on(
    device: &Device,
    output_format: euc_rhi::Format,
    desc: &ClientDesc,
) -> Result<(Renderer, Features), String> {
    let mut renderer = Renderer::new(
        device,
        RendererDesc {
            output_format,
            settings: RendererSettings {
                pipeline: desc.pipeline,
                ..RendererSettings::default()
            },
        },
    )
    .map_err(|e| e.to_string())?;
    let features = Features::add(&mut renderer, desc.pipeline, desc.canvas)?;
    // Offscreen shots draw at the shot scale whatever the settings and the GPU's speed.
    #[cfg(feature = "world")]
    if desc.offscreen
        && let Some(world) = &features.world
    {
        world.post.force_render_scale(desc.shot_scale);
    }
    Ok((renderer, features))
}

/// Why `device` was lost, in one line.
pub(crate) fn lost_reason(device: &Device) -> String {
    device.lost_info().map_or_else(
        || "GPU device lost".into(),
        |info| info.summary(device.label()),
    )
}

/// A graphics adapter that could not run the game ([`Client::failed_adapters`]). It prints as its
/// name, its API and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedAdapter {
    pub name: String,
    /// The same card through another graphics API is another adapter.
    pub backend: euc_rhi::BackendKind,
    /// The last failure, as the driver or the engine put it: for a log, not for the player.
    pub error: String,
}

impl std::fmt::Display for FailedAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.name, self.backend.name(), self.error)
    }
}

/// An adapter for the log: its name and API.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn adapter_name(info: &euc_rhi::AdapterInfo) -> String {
    format!("{} ({})", info.name, info.backend.name())
}

/// A device for `window` on the adapter that can draw to it, with the surface it draws to. It
/// waits for the device, which a page cannot do, so it is native only (RHI-34).
///
/// The API is `backend`, or the player's `rhi.api`. An adapter that gives no device is added to
/// `tries` and the next is asked; one that failed `most` times is not asked again (KERN-58).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn window_device(
    window: &Arc<Window>,
    ask: &DeviceAsk,
    tries: &mut Tries,
) -> Result<(Device, euc_rhi::Surface), String> {
    let instance = window_instance()?;
    let surface = instance
        .create_surface(Arc::clone(window))
        .map_err(|e| e.to_string())?;
    let device = ask.pick(&instance, &surface, tries)?;
    Ok((device, surface))
}

/// The instance a window's device is made from, with the adapters it found. It loads every
/// graphics driver, which takes a while.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn window_instance() -> Result<Instance, String> {
    Instance::new(&InstanceDesc::default()).map_err(|e| e.to_string())
}

/// What a window wants of its device.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct DeviceAsk {
    program: String,
    prefer: euc_rhi::BackendPreference,
    desc: DeviceDesc,
    /// [`ClientDesc::adapter`].
    adapter: Option<String>,
    /// How often an adapter may fail before it is left out ([`Tries::order`]).
    most: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl DeviceAsk {
    pub fn new(
        program: &str,
        lookup: SettingLookup<'_>,
        backend: Option<euc_rhi::BackendPreference>,
        most: u32,
    ) -> Self {
        Self {
            program: program.to_string(),
            prefer: backend.unwrap_or_else(|| RhiSettings::from_lookup(lookup).api),
            desc: device_desc(program, Some(lookup)),
            adapter: None,
            most,
        }
    }

    /// Asks for the card `name` names, or a part of its name ([`ClientDesc::adapter`]).
    pub fn on_adapter(self, name: Option<String>) -> Self {
        Self {
            adapter: name,
            ..self
        }
    }

    /// The device of the best adapter that draws to `surface` and makes one. It may be called
    /// from any thread.
    pub fn pick(
        &self,
        instance: &Instance,
        surface: &euc_rhi::Surface,
        tries: &mut Tries,
    ) -> Result<Device, String> {
        let (program, prefer) = (&self.program, self.prefer);
        let mut ranked = instance.adapters_for_surface(surface, prefer);
        report!("{program}: graphics cards: {}", adapter_list(&ranked));
        if let Some(name) = &self.adapter
            && !named_first(&mut ranked, name)
        {
            report!("{program}: no graphics card here is called {name:?}");
        }
        for info in tries.order(ranked, self.most) {
            match instance.create_device(info.id, &self.desc) {
                Ok(device) => {
                    report!("{program}: drawing with {}", adapter_name(&info));
                    // It decides how long a first start takes there (RHI-55).
                    if info.backend == euc_rhi::BackendKind::Dx12 {
                        report!(
                            "{program}: Direct3D 12 shaders are compiled by {}",
                            instance.dx12_compiler()
                        );
                    }
                    if prefer.kind().is_some_and(|kind| kind != info.backend) {
                        report!(
                            "{program}: the graphics API asked for did not start; using {}",
                            adapter_name(&info)
                        );
                    }
                    return Ok(device);
                }
                Err(e) => {
                    report!("{program}: {}: {e}", adapter_name(&info));
                    tries.fail(&info, &e.to_string());
                }
            }
        }
        Err(tries.error())
    }
}

/// The graphics API a page asks for: WebGPU when `navigator.gpu` gives an adapter, WebGL2
/// otherwise. Since RHI-34 nothing in the RHI waits on a page, so WebGPU can be asked for.
#[cfg(target_arch = "wasm32")]
const PAGE_BACKEND: euc_rhi::BackendPreference = euc_rhi::BackendPreference::Auto;

/// How many times a page asks for a new device after a loss, and how long it waits between
/// (about 2 s in all). Chrome gives no WebGPU adapter for a moment after a device is destroyed:
/// `requestAdapter()` resolves to null and logs "A valid external Instance reference no longer
/// exists", and a later request succeeds (RHI-34). Constants, not settings.
#[cfg(target_arch = "wasm32")]
const RECOVERY_TRIES: u32 = 20;
#[cfg(target_arch = "wasm32")]
const RECOVERY_RETRY_MS: i32 = 100;

/// What a page asks for to recover a device lost on `backend`: the same API, never the other
/// one, since a canvas that gave a `webgpu` context cannot give a `webgl2` one (RHI-34 C7).
/// WebGPU is asked for alone, without the detection that would drop it while Chrome has no
/// adapter to give.
#[cfg(target_arch = "wasm32")]
fn page_backend_for(backend: euc_rhi::BackendKind) -> euc_rhi::BackendPreference {
    match backend {
        euc_rhi::BackendKind::Gl => euc_rhi::BackendPreference::Gl,
        _ => euc_rhi::BackendPreference::BrowserWebGpu,
    }
}

/// [`window_device`] on a page: awaits the instance, the adapter and the device, which a
/// browser's WebGPU gives only once its task queue runs (RHI-33).
#[cfg(target_arch = "wasm32")]
async fn window_device_async(
    program: &str,
    window: &Arc<Window>,
    lookup: SettingLookup<'_>,
) -> Result<(Device, euc_rhi::Surface), String> {
    page_device(window, device_desc(program, Some(lookup)), PAGE_BACKEND).await
}

/// A device on `backend` for the page's canvas, awaited, with the surface it draws to.
#[cfg(target_arch = "wasm32")]
async fn page_device(
    window: &Arc<Window>,
    device: DeviceDesc,
    backend: euc_rhi::BackendPreference,
) -> Result<(Device, euc_rhi::Surface), String> {
    let desc = InstanceDesc {
        backend,
        ..InstanceDesc::default()
    };
    let mut instance = Instance::new_async(&desc)
        .await
        .map_err(|e| e.to_string())?;
    let surface = instance
        .create_surface(Arc::clone(window))
        .map_err(|e| e.to_string())?;
    let adapter = instance
        .adapter_for_surface_async(&surface)
        .await
        .ok_or("no GPU adapter can draw to the page's canvas")?;
    let device = instance
        .create_device_async(adapter, &device)
        .await
        .map_err(|e| e.to_string())?;
    Ok((device, surface))
}

/// Draws the boot walk's progress over a frame's `target` until the walk finishes, then lets
/// the bar go (PKG-19, `LaunchWarmup::overlay`).
#[cfg(feature = "world")]
fn draw_boot_warmup(
    program: &str,
    device: &Device,
    warmup: &Option<euc_package::prewarm::LaunchWarmup>,
    bar: &mut Option<euc_package::prewarm::WarmupBar>,
    target: euc_rhi::Texture,
) {
    let Some(warmup) = warmup.as_ref() else {
        *bar = None;
        return;
    };
    if let Err(e) = warmup.overlay(bar, device, target) {
        report!("{program}: warm-up bar: {e}");
    }
}

/// Whether the output keeps the values written as they are ([`UiBlend::Srgb`]). The pixel canvas
/// writes linear values, so a client that has one keeps an sRGB output.
fn plain_output(desc: &ClientDesc) -> bool {
    if desc.ui_blend == UiBlend::Linear {
        return false;
    }
    let canvas = desc.canvas || desc.pipeline == PipelineKind::Forward2d;
    if canvas {
        report!(
            "{}: the UI mixes in linear light: UiBlend::Srgb does not go with the pixel canvas",
            desc.program
        );
    }
    !canvas
}

/// The image a device's first picture is drawn into, which nobody sees.
#[cfg(not(target_arch = "wasm32"))]
fn first_image(device: &Device, format: Format, [w, h]: [u32; 2]) -> Result<Texture, String> {
    use euc_rhi::{TextureDesc, TextureUsage};
    let usage = TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC;
    device
        .create_texture(&TextureDesc::d2(
            "client.first_picture",
            w,
            h,
            format,
            usage,
        ))
        .map_err(|e| e.to_string())
}

/// The image to draw a frame of `size` into when the window's own is larger, from an enlarger made
/// the first time one is needed.
fn smaller_image(
    enlarger: &mut Option<Enlarger>,
    device: &Device,
    format: Format,
    size: [u32; 2],
) -> Result<Texture, RhiError> {
    match enlarger {
        Some(made) => made.image(size),
        None => enlarger.insert(Enlarger::new(device, format)?).image(size),
    }
}

/// How a window first opens: as the player's `saved` display settings say, or as the game keeps
/// it itself ([`ClientDesc::fullscreen`]). `None` is a plain window of the game's size.
fn first_display(desc: &ClientDesc, saved: DisplaySettings) -> Option<DisplaySettings> {
    let with = |mode, from| Some(DisplaySettings { mode, ..from });
    match (desc.display, desc.fullscreen) {
        (true, None) => Some(saved),
        (true, Some(true)) if saved.mode != WindowMode::Windowed => Some(saved),
        (true, Some(true)) => with(WindowMode::Borderless, saved),
        (true, Some(false)) => with(WindowMode::Windowed, saved),
        (false, Some(true)) => with(WindowMode::Borderless, DisplaySettings::default()),
        (false, _) => None,
    }
}

/// The window's swapchain at its drawing size ([`Client::size`]), in the player's present mode,
/// readable on a page when the game checks its frames (`frame_checks`, VER-40).
fn window_swapchain(
    device: &Device,
    surface: euc_rhi::Surface,
    window: &Window,
    lookup: SettingLookup<'_>,
    frame_checks: bool,
    plain: bool,
) -> Result<Swapchain, String> {
    // A page's cap on pixels (`plat.max_pixel_ratio`) reaches the swapchain on its first frame.
    let size = window_drawing_size(window, 0.0, device.caps().max_texture_dimension_2d);
    let mut desc = SwapchainDesc::new(size);
    desc.plain = plain;
    desc.present_mode = RhiSettings::from_lookup(lookup).present_mode;
    // A page reads its own frames back for the browser smoke's frame check (VER-40).
    desc.readable = frame_checks && cfg!(target_arch = "wasm32");
    device
        .create_swapchain(surface, &desc)
        .map_err(|e| e.to_string())
}

/// The frame pacer for `pacing`: its target rate only matters to a frame cap, and every frame
/// reports at most [`MAX_FRAME_S`].
fn pacer(pacing: Pacing) -> FramePacer {
    let hz = match pacing {
        Pacing::FrameCap(hz) if hz > 0.0 => hz,
        _ => 60.0,
    };
    let mut pacer = FramePacer::new(hz);
    pacer.set_max_dt(f64::from(MAX_FRAME_S));
    pacer
}

fn seconds(ns: u64) -> f64 {
    ns as f64 * 1e-9
}

/// Locks the cursor to the window, or confines it where it cannot lock. False when the window
/// system does neither.
#[cfg(not(target_arch = "wasm32"))]
fn grab_cursor(window: &winit::window::Window) -> bool {
    window
        .set_cursor_grab(CursorGrabMode::Locked)
        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        .is_ok()
}

/// How many frames a refused capture is asked for again, once the window has focus.
#[cfg(not(target_arch = "wasm32"))]
const GRAB_TRIES: u32 = 120;

/// Whether the player looks with the mouse now, and not with a pad or a finger: a cursor left
/// near an edge must not turn their view.
fn steers_with_mouse(input: &Input) -> bool {
    input.pointer_kind() == PointerKind::Mouse
        && input.runtime.devices.last_kind(PLAYER) != Some(DeviceKind::Gamepad)
}

/// The mouse motion that turns the view by `turn` degrees a second (right and down) for `dt`
/// seconds, for a mouse that turns it `degrees_per_count` (PLAT-43). `None` when it does not
/// turn.
fn edge_motion(turn: [f32; 2], dt: f32, degrees_per_count: f64) -> Option<RawInputKind> {
    let [dx, dy] = turn.map(|deg_s| (f64::from(deg_s * dt) / degrees_per_count) as f32);
    (dx.is_finite() && dy.is_finite() && (dx != 0.0 || dy != 0.0))
        .then_some(RawInputKind::MouseMove { dx, dy })
}

/// A box of the picture (left, top, width, height) in the window's pixels, of which a pixel of
/// the picture covers `scale` on each axis.
fn on_window([x, y, w, h]: [f32; 4], scale: [f32; 2]) -> [f32; 4] {
    [x * scale[0], y * scale[1], w * scale[0], h * scale[1]]
}

/// A cursor position in the window's pixels before the drawing size is fitted (`inner`), in
/// the pixels of the size frames draw at (`drawing`): the same unless it was fitted to the GPU.
fn cursor_on_drawing(at: [f32; 2], inner: [u32; 2], drawing: [u32; 2]) -> [f32; 2] {
    if inner == drawing {
        return at;
    }
    let scale = |i: usize| drawing[i] as f32 / inner[i].max(1) as f32;
    [at[0] * scale(0), at[1] * scale(1)]
}

/// The device for `program`. With the player's settings (`lookup`), pipelines persist between
/// runs in the file `rhi.pso_cache_path` names (RHI-05) and the staging ring takes
/// `rhi.staging_ring_mb` as its cap (RHI-06); a headless client keeps pipelines in memory and the
/// default cap.
/// Reads one setting by key.
type SettingLookup<'a> = &'a dyn Fn(&str) -> Option<SettingValue>;

fn device_desc(program: &str, lookup: Option<SettingLookup<'_>>) -> DeviceDesc {
    DeviceDesc {
        label: program.into(),
        max_frames_in_flight: 2,
        pso_cache: lookup.and_then(|lookup| euc_rhi::settings::pso_cache_file(lookup, program)),
        dx12_shaders: lookup
            .map(euc_rhi::settings::keep_dx12_shaders)
            .unwrap_or_default(),
        staging: lookup
            .map(|lookup| RhiSettings::from_lookup(lookup).staging_desc())
            .unwrap_or_default(),
        ..DeviceDesc::default()
    }
}

/// What a client does when its page is hidden or shown (PLAT-38).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PageActions {
    /// Mute the sound at once (hidden), or give the player's mix back (shown).
    pub mute: Option<bool>,
    /// Pause the sound output, or play it again.
    pub pause_audio: Option<bool>,
    /// Start the frame clock afresh, so the time the page was hidden is not caught up.
    pub restart_clock: bool,
}

/// The client's rule for a page hidden or shown: nothing for a repeat; hidden mutes, and with
/// pausing on pauses the sound output (the clock holds through [`PagePause::frame_dt`]); shown
/// undoes both and restarts the frame clock.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn page_actions(pause: &mut PagePause, event: PageEvent) -> PageActions {
    let Some(change) = pause.apply(event) else {
        return PageActions::default();
    };
    let hidden = change == PageEvent::Hidden;
    PageActions {
        mute: Some(hidden),
        pause_audio: pause.pauses().then_some(hidden),
        restart_clock: !hidden,
    }
}

/// A power or thermal change as the client logs it.
fn power_line(event: &euc_platform::PowerEvent) -> String {
    match event {
        euc_platform::PowerEvent::Power(state) => {
            let source = if state.on_battery {
                "on battery"
            } else {
                "on mains power"
            };
            let level = state
                .battery_pct
                .map(|pct| format!(", battery {pct}%"))
                .unwrap_or_default();
            let saver = if state.saver { ", power saver on" } else { "" };
            format!("power: {source}{level}{saver}")
        }
        euc_platform::PowerEvent::Thermal(state) => format!("thermal state: {state:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_mouse_does_not_turn_the_view_of_a_player_on_a_pad() {
        let mut input = Input::new(InputDesc::default(), false, |_| None);
        assert!(steers_with_mouse(&input));
        let mut press = |device, kind| {
            let event = RawInputEvent {
                device,
                t_ns: 1,
                kind,
            };
            input.runtime.feed(&[], &[event], 1);
            steers_with_mouse(&input)
        };
        let button = euc_platform::PadButton::South;
        let pressed = true;
        assert!(!press(
            DeviceId::FIRST_PAD,
            RawInputKind::PadButton { button, pressed }
        ));
        let button = euc_platform::MouseButton::Left;
        assert!(press(
            DeviceId::MOUSE,
            RawInputKind::MouseButton { button, pressed }
        ));
    }

    #[test]
    fn an_edge_turns_the_view_as_far_at_any_frame_rate_and_sensitivity() {
        use euc_input::{ActionMap, InputRuntime, LookLatch, MouseSensitivity, PlayerSlot};
        let turned = |fps: u32, cm_per_360: f64| {
            let mouse = MouseSensitivity {
                cm_per_360,
                ..MouseSensitivity::default()
            };
            let look = || {
                let mut runtime = InputRuntime::new(ActionMap::new(&[]));
                let latch = LookLatch::new(PlayerSlot(0), mouse.radians_per_count());
                runtime.look = Some(latch);
                runtime
            };
            let mut runtime = look();
            runtime.recorder.start(0, 0);
            let step = 1_000_000_000 / u64::from(fps);
            for frame in 1..=u64::from(fps) {
                let t_ns = frame * step;
                let kind = edge_motion([90.0, 0.0], 1.0 / fps as f32, mouse.degrees_per_count());
                let event = RawInputEvent {
                    device: DeviceId::MOUSE,
                    t_ns,
                    kind: kind.unwrap(),
                };
                runtime.feed(&[], &[event], t_ns);
            }
            let yaw = runtime.look.as_mut().unwrap().cut().yaw;
            // A recording of it turns a second runtime the same.
            let recording = runtime.recorder.stop().unwrap();
            let mut again = look();
            again.replay(&recording);
            assert_eq!(again.look.as_mut().unwrap().cut().yaw, yaw);
            yaw.to_degrees().abs()
        };
        for (fps, cm) in [(30, 28.0), (240, 28.0), (60, 5.0), (60, 120.0)] {
            let yaw = turned(fps, cm);
            assert!((yaw - 90.0).abs() < 0.05, "{fps} fps, {cm} cm: {yaw}");
        }
        assert_eq!(edge_motion([0.0, 0.0], 0.1, 0.04), None);
        assert_eq!(edge_motion([90.0, 0.0], 0.0, 0.04), None);
        assert_eq!(edge_motion([90.0, 0.0], 0.1, 0.0), None);
    }

    #[test]
    fn hidden_pauses_audio_and_the_clock() {
        let mut page = PagePause::new(true);
        let hidden = page_actions(&mut page, PageEvent::Hidden);
        assert_eq!(
            hidden,
            PageActions {
                mute: Some(true),
                pause_audio: Some(true),
                restart_clock: false,
            }
        );
        assert_eq!(page.frame_dt(0.25), 0.0, "the clock holds");
        // A second hidden event (pagehide after visibilitychange) does nothing more.
        assert_eq!(
            page_actions(&mut page, PageEvent::Hidden),
            PageActions::default()
        );
        // A game that keeps running while hidden is muted, not paused.
        let mut running = PagePause::new(false);
        let hidden = page_actions(&mut running, PageEvent::Hidden);
        assert_eq!((hidden.mute, hidden.pause_audio), (Some(true), None));
        assert_eq!(running.frame_dt(0.25), 0.25);
        assert_eq!(
            page_actions(&mut running, PageEvent::Shown).pause_audio,
            None
        );
    }

    #[test]
    fn shown_does_not_catch_up() {
        let mut page = PagePause::new(true);
        let mut pacer = pacer(Pacing::Vsync);
        let step = pacer.target_dt() as f32;
        let frame = |pacer: &mut FramePacer, page: &PagePause, now: f64| {
            page.frame_dt(pacer.pace(now).dt as f32)
        };
        let mut time = frame(&mut pacer, &page, 10.0);
        time += frame(&mut pacer, &page, 10.0 + f64::from(step));
        let before = time;
        page_actions(&mut page, PageEvent::Hidden);
        // A frame that still runs while hidden adds nothing.
        time += frame(&mut pacer, &page, 20.0);
        assert_eq!(time, before);
        let shown = page_actions(&mut page, PageEvent::Shown);
        assert_eq!(
            shown,
            PageActions {
                mute: Some(false),
                pause_audio: Some(false),
                restart_clock: true,
            }
        );
        if shown.restart_clock {
            pacer.restart();
        }
        // Shown a minute later: the first frame back is one step.
        let first = frame(&mut pacer, &page, 80.0);
        assert_eq!(first, step);
        assert!(frame(&mut pacer, &page, 80.0 + f64::from(step)) <= step + 1e-6);
    }

    #[test]
    fn settings_and_the_kernel_name_the_same_pacing_rows() {
        assert_eq!(euc_kernel::PACING_KEY, euc_settings::PACING_KEY);
        assert_eq!(euc_kernel::PACING_HZ_KEY, euc_settings::PACING_HZ_KEY);
    }

    #[test]
    fn window_cursor_positions_follow_a_fitted_drawing_size() {
        // Drawn at the window's size: the cursor is untouched.
        assert_eq!(
            cursor_on_drawing([100.5, 50.0], [1920, 1080], [1920, 1080]),
            [100.5, 50.0]
        );
        // A 5120 by 2880 canvas drawn at 4096 by 2304: the middle stays the middle.
        let inner = [5120, 2880];
        let drawing = canvas_drawing_size([2560.0, 1440.0], 2.0, 4096);
        assert_eq!(drawing, [4096, 2304]);
        assert_eq!(
            cursor_on_drawing([2560.0, 1440.0], inner, drawing),
            [2048.0, 1152.0]
        );
        assert_eq!(
            cursor_on_drawing([5120.0, 0.0], inner, drawing),
            [4096.0, 0.0]
        );
        // A minimised window (0 by 0, drawn at 1 by 1) does not divide by zero.
        assert_eq!(cursor_on_drawing([3.0, 4.0], [0, 0], [1, 1]), [3.0, 4.0]);
        // And back: a box at 1200 down a picture of 2160 by 1440 is at 1600 on a 2880 by 1920
        // window (POST-40).
        let scale = [2880.0 / 2160.0, 1920.0 / 1440.0];
        let on = on_window([300.0, 1200.0, 600.0, 30.0], scale);
        assert_eq!(on.map(f32::round), [400.0, 1600.0, 800.0, 40.0]);
    }

    #[test]
    fn client_job_pool_follows_kernel_workers() {
        let kernel = |workers| AppDesc {
            workers,
            ..AppDesc::default()
        };
        assert_eq!(job_pool(&kernel(Some(3))).worker_count(), 3);
        let cores = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .saturating_sub(2);
        assert_eq!(job_pool(&kernel(None)).worker_count(), cores);
        let deterministic = AppDesc {
            job_mode: JobMode::Deterministic {
                single_thread: true,
            },
            ..kernel(Some(3))
        };
        assert_eq!(job_pool(&deterministic).mode(), deterministic.job_mode);
        let shuffled = AppDesc {
            job_mode: JobMode::Shuffle { seed: 4 },
            ..kernel(Some(3))
        };
        assert_eq!(
            job_pool(&shuffled).mode(),
            JobMode::Deterministic {
                single_thread: false
            }
        );
    }

    #[test]
    fn device_desc_takes_the_staging_cap() {
        let lookup = |key: &str| (key == "rhi.staging_ring_mb").then_some(SettingValue::Int(64));
        assert_eq!(
            device_desc("game", Some(&lookup)).staging.cap_bytes,
            64 << 20
        );
        assert_eq!(
            device_desc("game", None).staging,
            euc_rhi::StagingDesc::default()
        );
    }

    /// KERN-61: a game's own choice of full screen holds from the first picture, and the
    /// player's display settings fill in the rest.
    #[test]
    fn a_game_that_keeps_full_screen_itself_opens_so() {
        let saved = |mode| DisplaySettings {
            mode,
            monitor: "left".into(),
            ..DisplaySettings::default()
        };
        let opens = |display, fullscreen, mode| {
            let mut desc = ClientDesc::new("Test", "test");
            (desc.display, desc.fullscreen) = (display, fullscreen);
            first_display(&desc, saved(mode)).map(|d| (d.mode, d.monitor))
        };
        use WindowMode::{Borderless, Exclusive, Windowed};
        let left = |mode| Some((mode, "left".to_string()));
        for mode in [Windowed, Borderless, Exclusive] {
            assert_eq!(opens(true, None, mode), left(mode));
            assert_eq!(opens(true, Some(false), mode), left(Windowed));
            assert_eq!(opens(false, None, mode), None);
            assert_eq!(opens(false, Some(false), mode), None);
            assert_eq!(
                opens(false, Some(true), mode),
                Some((Borderless, String::new()))
            );
        }
        assert_eq!(opens(true, Some(true), Windowed), left(Borderless));
        assert_eq!(opens(true, Some(true), Exclusive), left(Exclusive));
    }

    /// POST-40: the first capped frame makes the enlarger, later ones use it, and what a frame
    /// draws into the smaller image fills the window's. It is also how `xtask web-storage` sees
    /// `euc_rhi.enlarge`, since `euc_rhi`'s own tests are outside it.
    #[test]
    fn a_capped_frame_is_drawn_small_and_fills_the_window() {
        use euc_rhi::{ColorAttachment, RenderPassDesc, TextureDesc, TextureUsage};

        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let format = Format::Rgba8Unorm;
        let window = device
            .create_texture(&TextureDesc::d2(
                "client.test.window",
                8,
                6,
                format,
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
            ))
            .unwrap();
        let mut enlarger = None;
        let image = smaller_image(&mut enlarger, &device, format, [4, 3]).unwrap();
        assert_eq!(
            smaller_image(&mut enlarger, &device, format, [4, 3]).unwrap(),
            image
        );
        device.submit_with("client.test.frame", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "client.test.frame".into(),
                color: vec![ColorAttachment::clear(image, [0.0, 1.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            encoder.end_render_pass();
        });
        enlarger.as_ref().unwrap().enlarge(window);
        let rgba = device.read_texture_rgba8(window).unwrap();
        assert_eq!(rgba.len(), 8 * 6 * 4);
        assert!(rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 255, 0, 255]));
        device.destroy_texture(window);
    }
}
