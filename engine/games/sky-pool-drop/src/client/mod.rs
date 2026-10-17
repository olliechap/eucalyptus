//! The windowed client: a winit window through `mer_platform`, the deferred renderer with
//! materials, lighting, the analytic sky and haze, post (auto exposure, TAA, bloom, AgX) and the
//! UI pass, input through `mer_input`, sound through `mer_audio`, and the menus and HUD.
//! `--shots DIR` lets the bot play every round and saves screenshots of each round's key
//! moments.

pub mod anim;
pub mod controls;
pub mod effects;
pub mod figure;
pub mod hud;
pub mod rumble;
pub mod settings;
pub mod sound;
pub mod world_view;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use mer_char_render::CharacterFeature;
use mer_env_render::EnvironmentFeature;
use mer_gameplay::{DirSaveStorage, MemorySaveStorage, SaveStorage};
use mer_input::PlayerSlot;
use mer_lighting::{GiMethod, LightingDebug, LightingFeature, LightingHandle};
use mer_materials::{
    standard_material, MaterialDomain, MaterialFeature, MaterialRuntime, MaterialSettings,
};
use mer_math::{Quat, Vec3, WorldPos};
use mer_platform::{
    known_dir, monitors, now_ns, raw_from_device_event, raw_from_window_event, window_attributes,
    DisplaySettings, KnownDir, MonitorInfo, Side, WindowDesc, WindowMode,
};
use mer_post::PostFeature;
use mer_reflect::settings::Tier;
use mer_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId, ViewTarget};
use mer_rhi::{DeviceDesc, Instance, InstanceDesc, Swapchain, SwapchainDesc};
use mer_settings::{source_strings, Page};
use mer_ui::{UiFeature, UiFrameHandle, UiFrameInput};
use mer_vfx::VfxFeature;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::bot::{Bot, BOT_YAW};
use crate::progress::Progress;
use crate::round::{Phase, Round};
use crate::session::{GameEvent, Session, SessionDesc, Start};
use controls::{Controls, INTERACT, JUMP, MOVE};
use effects::Effects;
use hud::{hud_frame, Hud, HudInput, MenuCommand, Screen};
use rumble::Rumble;
use settings::{adapter_facts, quality_tier, Settings};
use sound::Sound;
use world_view::{Look, WorldView};

/// How the client starts.
#[derive(Clone, Debug)]
pub struct ClientOptions {
    pub width: u32,
    pub height: u32,
    /// Start straight into this round.
    pub round: Option<Round>,
    /// Let the bot play every round and save screenshots here, then exit.
    pub shots: Option<PathBuf>,
    /// No sound device.
    pub silent: bool,
    pub seed: u64,
    pub workers: usize,
    /// Open the window as the player's display settings say. False keeps a window of `width`
    /// by `height` (`--size` and the screenshot run).
    pub display: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            round: None,
            shots: None,
            silent: false,
            seed: 7,
            workers: 2,
            display: true,
        }
    }
}

/// The game's content folder: `SPD_CONTENT` when set; else beside the executable as packaged on
/// Windows and Linux (`<exe dir>/content`), or in a macOS bundle's `Contents/Resources/content`;
/// else the crate's own `content/` when run with cargo.
pub fn content_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SPD_CONTENT") {
        return PathBuf::from(dir);
    }
    let packaged = std::env::current_exe().ok().and_then(|exe| {
        let dir = exe.parent()?.to_path_buf();
        [dir.join("content"), dir.join("../Resources/content")]
            .into_iter()
            .find(|d| d.join("scenes").is_dir())
    });
    packaged.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("content"))
}

/// `SPD_LIGHT_DEBUG` shows one lighting term for checking screenshots: `ao`, `indirect`,
/// `shadow`, or `baked` for sky-only ambient instead of screen-space GI.
fn light_debug(lighting: &LightingHandle) {
    let Ok(mode) = std::env::var("SPD_LIGHT_DEBUG") else {
        return;
    };
    match mode.as_str() {
        "ao" => lighting.set_debug(LightingDebug::Ao),
        "indirect" => lighting.set_debug(LightingDebug::DiffuseIndirect),
        "shadow" => lighting.set_debug(LightingDebug::SunShadow),
        "baked" => {
            let mut settings = lighting.settings();
            settings.gi_method = GiMethod::Baked;
            lighting.set_settings(settings);
        }
        other => eprintln!("sky-pool-drop: unknown SPD_LIGHT_DEBUG {other}"),
    }
}

/// Opens the window and runs the game until the player quits.
pub fn run(options: ClientOptions) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        options,
        game: None,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop: {e}"))?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct App {
    options: ClientOptions,
    game: Option<Game>,
    error: Option<String>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.game.is_some() {
            return;
        }
        match Game::new(event_loop, &self.options) {
            Ok(game) => self.game = Some(game),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(game) = self.game.as_mut() else {
            return;
        };
        if let Some(raw) = raw_from_window_event(&event, now_ns()) {
            game.controls.push(raw);
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                let _ = game
                    .swapchain
                    .resize([size.width.max(1), size.height.max(1)]);
            }
            WindowEvent::Focused(focused) => {
                if let Some(sound) = &mut game.sound {
                    sound.set_focused(focused);
                }
                if !focused && game.screen == Screen::Playing {
                    game.set_screen(Screen::Paused);
                }
            }
            WindowEvent::RedrawRequested => match game.frame() {
                Ok(true) => {}
                Ok(false) => event_loop.exit(),
                Err(e) => {
                    self.error = Some(e);
                    event_loop.exit();
                }
            },
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        let Some(game) = self.game.as_mut() else {
            return;
        };
        if game.screen == Screen::Playing {
            if let Some(raw) = raw_from_device_event(&event, now_ns()) {
                game.controls.push(raw);
            }
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(game) = &self.game {
            game.window.request_redraw();
        }
    }
}

/// Frames drawn before each screenshot.
const SHOT_WARM_FRAMES: usize = 10;

/// One screenshot to take when its tick comes.
struct Shot {
    tick: u64,
    name: String,
}

/// The bot's screenshot run.
struct ShotRun {
    dir: PathBuf,
    bot: Option<Bot>,
    queue: Vec<Shot>,
    rounds: Vec<Round>,
    taken: Vec<String>,
    step: u32,
    round_ticks: u64,
    /// Tier one first plays a deliberate miss for the dust shot.
    missing: bool,
    missed: bool,
}

struct Game {
    window: Arc<Window>,
    swapchain: Swapchain,
    renderer: Renderer,
    look: Look,
    ui_frame: UiFrameHandle,
    effects: Effects,
    view: WorldView,
    hud: Hud,
    controls: Controls,
    sound: Option<Sound>,
    rumble: Rumble,
    /// The player's settings, the screen Settings goes back to, the quality tier the renderer
    /// has, and the monitors the display rows offer.
    settings: Settings,
    settings_back: Screen,
    quality: Option<Tier>,
    monitors: Vec<MonitorInfo>,
    session: Session,
    screen: Screen,
    last: Instant,
    accumulator: f32,
    events: Vec<GameEvent>,
    time: f32,
    shots: Option<ShotRun>,
    /// Draw offscreen (the screenshot run) instead of to the window.
    offscreen: bool,
    grabbed: bool,
}

fn save_storage(shots: bool) -> Box<dyn SaveStorage> {
    if shots {
        return Box::new(MemorySaveStorage::new());
    }
    match known_dir("sky-pool-drop", KnownDir::Saves) {
        Ok(dir) => Box::new(DirSaveStorage::new(dir)),
        Err(_) => Box::new(MemorySaveStorage::new()),
    }
}

struct BoxedStorage(Box<dyn SaveStorage>);

impl SaveStorage for BoxedStorage {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), mer_gameplay::SaveError> {
        self.0.write(slot, bytes)
    }
    fn read(&self, slot: &str) -> Result<Vec<u8>, mer_gameplay::SaveError> {
        self.0.read(slot)
    }
}

impl Game {
    fn new(event_loop: &ActiveEventLoop, options: &ClientOptions) -> Result<Self, String> {
        let content = content_dir();
        let shots = options.shots.is_some();
        // The player's settings live in the save folder; the screenshot run keeps the defaults.
        let settings_dir = if shots {
            None
        } else {
            known_dir("sky-pool-drop", KnownDir::Saves).ok()
        };
        let (mut settings, report) = Settings::open(settings_dir.as_deref());
        let desc = WindowDesc {
            title: "Sky Pool Drop".into(),
            width: options.width,
            height: options.height,
        };
        let display = settings.display();
        let attributes = if options.display {
            display.window_attributes(&desc)
        } else {
            window_attributes(&desc)
        };
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| format!("could not open a window: {e}"))?;
        let window = Arc::new(window);
        if options.display && display.mode == WindowMode::Exclusive {
            if let Err(e) = display.apply(&window) {
                eprintln!("sky-pool-drop: display: {e}");
            }
        }
        let size = window.inner_size();
        let instance = Instance::new(&InstanceDesc::default()).map_err(|e| e.to_string())?;
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| e.to_string())?;
        let adapter = instance
            .adapter_for_surface(&surface)
            .ok_or("no GPU adapter can draw to the window")?;
        let device = instance
            .create_device(
                adapter,
                &DeviceDesc {
                    label: "sky-pool-drop".into(),
                    max_frames_in_flight: 2,
                },
            )
            .map_err(|e| e.to_string())?;
        // The first launch of a package warms its PSO payload (`mer_package::prewarm`).
        mer_package::prewarm::warm_pipelines("sky-pool-drop", &device);
        if report.first_launch {
            settings.first_launch(adapter_facts(&device).as_ref());
        }
        let swapchain = device
            .create_swapchain(
                surface,
                &SwapchainDesc::new([size.width.max(1), size.height.max(1)]),
            )
            .map_err(|e| e.to_string())?;
        let mut renderer = Renderer::new(
            &device,
            RendererDesc {
                output_format: swapchain.format(),
                ..RendererDesc::default()
            },
        )
        .map_err(|e| e.to_string())?;
        // Skinned characters draw into the G-buffer after the deferred feature clears it.
        let character_feature = CharacterFeature::new();
        let characters = character_feature.characters();
        renderer
            .add_feature(Box::new(character_feature))
            .map_err(|e| e.to_string())?;
        let mut materials = MaterialRuntime::new(&device, MaterialSettings::default())
            .map_err(|e| e.to_string())?;
        materials
            .add_material(standard_material(MaterialDomain::Surface))
            .map_err(|e| e.to_string())?;
        let runtime = materials.shared();
        renderer
            .add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .map_err(|e| e.to_string())?;
        let lighting_feature = LightingFeature::new();
        let lighting = lighting_feature.handle();
        // The analytic sky and height fog go on the lit image, so they come after lighting.
        let environment_feature = EnvironmentFeature::new().with_lighting(lighting.clone());
        let environment = environment_feature.handle();
        renderer
            .add_feature(Box::new(lighting_feature))
            .map_err(|e| e.to_string())?;
        renderer
            .add_feature(Box::new(environment_feature))
            .map_err(|e| e.to_string())?;
        let vfx_feature = VfxFeature::new();
        let vfx = vfx_feature.vfx();
        renderer
            .add_feature(Box::new(vfx_feature))
            .map_err(|e| e.to_string())?;
        // Auto exposure, TAA, bloom and the AgX tonemap, from the lit image to the screen.
        let post_feature = PostFeature::new();
        let post = post_feature.handle();
        renderer
            .add_feature(Box::new(post_feature))
            .map_err(|e| e.to_string())?;
        let ui_feature = UiFeature::new();
        let ui_frame = ui_feature.handle();
        renderer
            .add_feature(Box::new(ui_feature))
            .map_err(|e| e.to_string())?;

        let desc =
            SessionDesc::shipped(options.workers, options.seed).map_err(|e| e.to_string())?;
        let mut session =
            Session::new(desc, BoxedStorage(save_storage(shots))).map_err(|e| e.to_string())?;
        if shots {
            session.world.insert_resource(Progress {
                unlocked: [true; 4],
                ..Progress::default()
            });
        } else if let Err(e) = session.load_progress() {
            // A first run has no profile yet.
            let _ = e;
        }
        let view = WorldView::new(&mut renderer, runtime, Some(characters), &session, &content)?;
        // Troy's graph runs in the session, so his pose follows the fixed tick.
        if let Some(graph) = view.troy_graph() {
            if let Err(e) = session.animate(graph) {
                eprintln!("sky-pool-drop: Troy does not animate ({e})");
            }
        }
        let water_y = session
            .scene
            .marker("pool.centre")
            .map_or(127.7, |m| m.pos[1]);
        let hud = Hud::new(
            &content,
            size.width as f32,
            size.height as f32,
            window.scale_factor() as f32,
            &source_strings(settings.store.catalogue()),
        )
        .map_err(|e| format!("UI: {e}"))?;
        let controls = Controls::new(!shots);
        if let Some(e) = controls.pad_error() {
            eprintln!("sky-pool-drop: gamepads are off ({e})");
        }
        let sound = match Sound::new(&content.join("sounds"), options.silent || shots) {
            Ok(sound) => Some(sound),
            Err(e) => {
                eprintln!("sky-pool-drop: sound did not start: {e}");
                None
            }
        };
        let mut game = Self {
            window,
            swapchain,
            renderer,
            look: Look {
                lighting,
                environment,
                post,
            },
            ui_frame,
            effects: Effects::new(vfx, &content.join("vfx"), water_y),
            view,
            hud,
            controls,
            sound,
            rumble: Rumble::new(),
            settings,
            settings_back: Screen::Title,
            quality: None,
            monitors: Vec::new(),
            session,
            screen: Screen::Title,
            last: Instant::now(),
            accumulator: 0.0,
            events: Vec::new(),
            time: 0.0,
            shots: None,
            offscreen: shots,
            grabbed: false,
        };
        game.apply_settings();
        light_debug(&game.look.lighting);
        if let Some(dir) = &options.shots {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            game.shots = Some(ShotRun {
                dir: dir.clone(),
                bot: None,
                queue: Vec::new(),
                rounds: options
                    .round
                    .map_or_else(|| Round::ALL.to_vec(), |r| vec![r]),
                taken: Vec::new(),
                step: 0,
                round_ticks: 0,
                missing: false,
                missed: false,
            });
        } else if let Some(round) = options.round {
            game.start(round, Start::Hoist);
        }
        Ok(game)
    }

    fn set_screen(&mut self, screen: Screen) {
        self.screen = screen;
        if self.screen == Screen::Paused {
            self.rumble.stop(&mut self.controls.runtime.haptics);
        }
        let grab = self.screen == Screen::Playing && !self.offscreen;
        if grab != self.grabbed {
            self.grabbed = grab;
            if grab {
                let _ = self
                    .window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined));
            } else {
                let _ = self.window.set_cursor_grab(CursorGrabMode::None);
            }
            self.window.set_cursor_visible(!grab);
        }
    }

    /// Applies the player's settings: the preset's tier and the rows the renderer reads, the
    /// mixer's volumes, and input's dead zones, look and rumble strength. The HUD reads its
    /// scale and subtitles each frame.
    fn apply_settings(&mut self) {
        let tier = self.settings.quality();
        if self.quality != Some(tier) {
            self.renderer.set_quality(quality_tier(tier));
            self.quality = Some(tier);
        }
        let settings = &self.settings;
        self.renderer.apply_settings(&|k| settings.value(k));
        if let Some(sound) = &mut self.sound {
            sound.set_mix(settings.mix());
        }
        self.settings.apply_input(&mut self.controls.runtime);
    }

    fn apply_display(&mut self, display: &DisplaySettings) {
        if let Err(e) = display.apply(&self.window) {
            eprintln!("sky-pool-drop: display: {e}");
        }
    }

    /// One row of the open Settings page changed.
    fn edit_setting(&mut self, index: usize, input: settings::Input) {
        let Screen::Settings(page) = self.screen else {
            return;
        };
        let view = self.settings.view(Some(page), &self.monitors);
        let Some(row) = view.rows.get(index) else {
            return;
        };
        match self.settings.edit(row, input) {
            Ok(Some(display)) => self.apply_display(&display),
            Ok(None) => self.apply_settings(),
            Err(e) => eprintln!("sky-pool-drop: settings: {e}"),
        }
    }

    /// Leaves Settings for the screen it was opened from. A display mode not kept goes back.
    fn leave_settings(&mut self) {
        if let Some(display) = self.settings.revert_display() {
            self.apply_display(&display);
        }
        let back = std::mem::replace(&mut self.settings_back, Screen::Title);
        self.set_screen(back);
    }

    fn start(&mut self, round: Round, start: Start) {
        match self.session.start_round(round, start) {
            Ok(()) => {
                self.events.append(&mut self.session.events);
                if let Some(sound) = &mut self.sound {
                    sound.set_round(Some(round));
                }
                self.controls.look_yaw = BOT_YAW;
                self.controls.look_pitch = -0.2;
                self.accumulator = 0.0;
                self.set_screen(Screen::Playing);
            }
            Err(e) => eprintln!("sky-pool-drop: {e}"),
        }
    }

    fn end_round(&mut self) {
        self.session.quit_round();
        if let Some(sound) = &mut self.sound {
            sound.set_round(None);
        }
    }

    fn command(&mut self, c: MenuCommand) -> bool {
        if let Some(sound) = &mut self.sound {
            match c {
                MenuCommand::Back | MenuCommand::RevertDisplay => sound.ui_back(),
                MenuCommand::Setting(..) | MenuCommand::SettingsPage(_) => sound.ui_click(),
                _ => sound.ui_confirm(),
            }
        }
        match c {
            MenuCommand::Play => self.set_screen(Screen::Rounds),
            MenuCommand::Quit => return false,
            MenuCommand::Start(round, start) => self.start(round, start),
            MenuCommand::Resume => self.set_screen(Screen::Playing),
            MenuCommand::Checkpoint => {
                if let Some(round) = self.session.round {
                    let start = if self.session.checkpoint_reached {
                        Start::Checkpoint
                    } else {
                        Start::Hoist
                    };
                    self.start(round, start);
                }
            }
            MenuCommand::Restart => {
                if let Some(round) = self.session.round {
                    self.start(round, Start::Hoist);
                }
            }
            MenuCommand::RoundSelect => {
                self.end_round();
                self.set_screen(Screen::Rounds);
            }
            MenuCommand::TitleScreen => {
                self.end_round();
                self.set_screen(Screen::Title);
            }
            MenuCommand::Settings => {
                self.settings_back = self.screen.clone();
                self.monitors = monitors(&self.window);
                self.set_screen(Screen::Settings(Page::Display));
            }
            MenuCommand::SettingsPage(page) => self.set_screen(Screen::Settings(page)),
            MenuCommand::Setting(index, input) => self.edit_setting(index, input),
            MenuCommand::KeepDisplay => {
                if let Err(e) = self.settings.keep_display() {
                    eprintln!("sky-pool-drop: settings: {e}");
                }
            }
            MenuCommand::RevertDisplay => {
                if let Some(display) = self.settings.revert_display() {
                    self.apply_display(&display);
                }
            }
            MenuCommand::Back => match self.screen {
                Screen::Paused => self.set_screen(Screen::Playing),
                Screen::Rounds => self.set_screen(Screen::Title),
                Screen::Result(_) => self.set_screen(Screen::Rounds),
                Screen::Settings(_) => self.leave_settings(),
                _ => {}
            },
        }
        true
    }

    /// Steps the session once with `input` and keeps its events for the frame.
    fn tick(&mut self, input: crate::troy::SpdInput) {
        self.session.step(input);
        self.events.extend(self.session.events.iter().cloned());
        if self.session.phase == Phase::Over && self.session.round.is_some() {
            if let Some(result) = self.session.results.last().cloned() {
                let _ = self.session.save_progress_now();
                self.end_round();
                self.set_screen(Screen::Result(Box::new(result)));
            }
        }
    }

    /// The camera this frame.
    fn camera(&self) -> (WorldPos, Quat, f32) {
        let s = &self.session;
        let in_round = s.round.is_some();
        if in_round {
            if let Some(cam) = s.camera_view() {
                return (cam.position, cam.rotation, cam.fov_deg.to_radians());
            }
        }
        // Menus: a slow orbit round the crane and the pool.
        let t = self.time * 0.05;
        let target = Vec3::new(16.0, 135.0, 0.0);
        let eye = Vec3::new(16.0 + 70.0 * t.cos(), 150.0, 70.0 * t.sin());
        let pos = WorldPos(mer_math::DVec3::new(
            eye.x as f64,
            eye.y as f64,
            eye.z as f64,
        ));
        let view = View::perspective(ViewId(0), pos, 1.0, 1, 1).looking_at(WorldPos(
            mer_math::DVec3::new(target.x as f64, target.y as f64, target.z as f64),
        ));
        (pos, view.rotation, 60f32.to_radians())
    }

    fn heading_deg(&self) -> f32 {
        let yaw = if self.offscreen {
            BOT_YAW
        } else {
            self.controls.look_yaw
        };
        (-yaw).to_degrees().rem_euclid(360.0)
    }

    /// Updates the HUD and draws one frame, into the window or into `capture`.
    fn draw(
        &mut self,
        ui_input: &UiFrameInput,
        dt: f32,
        capture: Option<&Path>,
    ) -> Result<bool, String> {
        let lit = self.screen.lit_round(self.session.round);
        self.view.set_round(&self.look, lit, &self.session);
        self.view.sync(&mut self.renderer, &self.session);
        let size = self.window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let view = match self.screen {
            Screen::Settings(page) => Some(self.settings.view(Some(page), &self.monitors)),
            _ => None,
        };
        let map = self.controls.map();
        let sticks = [Side::Left, Side::Right].map(|side| {
            self.settings
                .stick(side, map.raw_stick(PlayerSlot(0), side))
        });
        let input = HudInput {
            screen: &self.screen,
            events: &self.events,
            heading_deg: self.heading_deg(),
            interact: self.controls.label(INTERACT),
            jump: self.controls.label(JUMP),
            moving: self.controls.label(MOVE),
            dt,
            width: w as f32,
            height: h as f32,
            scale: self.window.scale_factor() as f32 * self.settings.ui_scale(),
            settings: view.as_ref(),
            confirm_s: self.settings.confirm_left_s(),
            sticks,
            subtitles: self.settings.subtitles(),
        };
        let commands = hud_frame(&mut self.hud, &self.session, &input, ui_input);
        self.effects.play(
            &self.events,
            self.session.round,
            self.session.feet(),
            self.session.tick,
        );
        self.events.clear();
        self.ui_frame.submit(&self.hud.ui);
        let mut keep_going = true;
        for c in commands {
            keep_going &= self.command(c);
        }
        let (pos, rot, fov) = self.camera();
        let troy = self.session.round.is_some().then(|| self.session.feet());
        let falling = self.session.phase == Phase::Falling;
        self.view
            .clear_lattice(&mut self.renderer, pos, troy, falling);
        let c = &self.session.tuning.camera;
        self.view.fade_troy(pos, troy, c.fade_near_m, c.fade_gone_m);
        let mut view = View::perspective(ViewId(0), pos, fov, w, h);
        view.rotation = rot;
        if self.offscreen {
            // The screenshot run draws offscreen, so the temporal passes keep one view's history.
            view.id = ViewId(1);
            self.renderer
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: self.time,
                })
                .map_err(|e| e.to_string())?;
            if let Some(path) = capture {
                let image = self.renderer.capture(view.id).map_err(|e| e.to_string())?;
                let rgba = image.to_rgba8().ok_or("capture is not 8-bit RGBA")?;
                let png = mer_asset_pipeline::encode_png(image.width, image.height, &rgba)
                    .map_err(|e| e.to_string())?;
                std::fs::write(path, png).map_err(|e| e.to_string())?;
            }
            return Ok(keep_going);
        }
        match self.swapchain.acquire() {
            Ok(Some(image)) => {
                let view = view.with_target(ViewTarget::Texture(image.texture()));
                if let Err(e) = self.renderer.render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: self.time,
                }) {
                    eprintln!("sky-pool-drop: frame: {e}");
                }
                self.swapchain.present(image);
            }
            Ok(None) => {}
            Err(e) => eprintln!("sky-pool-drop: swapchain: {e}"),
        }
        Ok(keep_going)
    }

    /// One frame of play. Returns false when the player quit.
    fn frame(&mut self) -> Result<bool, String> {
        if self.shots.is_some() {
            return self.shot_frame();
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.time += dt;
        // A display mode the player did not keep goes back when its countdown runs out.
        if let Some(display) = self.settings.tick(dt) {
            self.apply_display(&display);
        }
        let menu_open = self.screen != Screen::Playing;
        self.controls.sample(menu_open);
        let ui_input = if menu_open {
            self.controls.ui_frame(dt)
        } else {
            UiFrameInput::default()
        };
        if self.screen == Screen::Playing {
            if self.controls.pause_pressed() {
                self.set_screen(Screen::Paused);
            } else {
                let input = self.controls.play_input(dt);
                self.accumulator += dt;
                let step = self.session.dt;
                let mut steps = 0;
                while self.accumulator >= step && steps < 6 {
                    self.accumulator -= step;
                    steps += 1;
                    self.tick(input);
                    if self.screen != Screen::Playing {
                        break;
                    }
                }
            }
        } else {
            // Keep the pause edge fresh so Escape does not reopen the menu at once.
            let _ = self.controls.pause_pressed();
        }
        if self.sound.is_some() {
            let places = sound::Places::of(&self.session);
            let (pos, rot, _) = self.camera();
            if let Some(sound) = &mut self.sound {
                sound.follow(&places, sound::listener(pos, rot));
                sound.play(&self.events, &places);
                sound.idle((dt * 48_000.0) as usize);
            }
        }
        // Rumble goes out with input's next sample.
        let grip = self
            .session
            .round
            .and(self.session.movement().map(|m| m.stamina));
        self.rumble.play(
            &self.events,
            grip,
            &self.session.tuning,
            &mut self.controls.runtime.haptics,
            now_ns(),
        );
        self.draw(&ui_input, dt, None)
    }

    /// The screenshot run: the bot plays; frames are drawn only around the shots.
    fn shot_frame(&mut self) -> Result<bool, String> {
        let dt = self.session.dt;
        let Some(mut run) = self.shots.take() else {
            return Ok(false);
        };
        let result = self.shot_step(&mut run, dt);
        self.shots = Some(run);
        result
    }

    fn shot(&mut self, run: &mut ShotRun, name: &str) -> Result<(), String> {
        // Frames first, so the temporal passes (AO, GI, TAA) and materials settle. Effects run
        // on game time, so particles age between shots as they would in play.
        self.view.wait_for_materials();
        self.time = self.time.max(self.session.tick as f32 * self.session.dt);
        // Each shot is a cut: exposure starts settled and TAA builds fresh history.
        self.look.post.reset_history();
        for _ in 0..SHOT_WARM_FRAMES {
            self.time += self.session.dt;
            self.draw(&UiFrameInput::default(), self.session.dt, None)?;
        }
        let path = run.dir.join(format!("{name}.png"));
        self.draw(&UiFrameInput::default(), self.session.dt, Some(&path))?;
        run.taken.push(name.to_string());
        // The settled exposure, for checking the look without opening the picture.
        match self.look.post.exposure(self.renderer.device(), ViewId(1)) {
            Ok(e) => println!(
                "shot {} (EV100 {:.1}, metered {:.1})",
                path.display(),
                e.ev100,
                e.metered_ev100
            ),
            Err(_) => println!("shot {}", path.display()),
        }
        Ok(())
    }

    fn shot_step(&mut self, run: &mut ShotRun, dt: f32) -> Result<bool, String> {
        match run.step {
            0 => {
                self.set_screen(Screen::Title);
                self.shot(run, "00-title")?;
                self.set_screen(Screen::Rounds);
                self.shot(run, "01-rounds")?;
                self.set_screen(Screen::Settings(Page::Audio));
                self.shot(run, "02-settings-audio")?;
                self.set_screen(Screen::Settings(Page::Controls));
                self.shot(run, "03-settings-controls")?;
                run.step = 1;
                return Ok(true);
            }
            1 => {
                let Some(round) = run.rounds.first().copied() else {
                    println!("shots: {} taken in {}", run.taken.len(), run.dir.display());
                    return Ok(false);
                };
                run.missing = round == Round::TierOne && !run.missed;
                if run.missing {
                    // Off the end of the tie-in onto the deck, short of the pool.
                    self.start(round, Start::Checkpoint);
                    run.bot = Some(
                        Bot::new(round, Start::Checkpoint)
                            .aiming_at(crate::scene::pos([23.0, 127.7, 0.0])),
                    );
                    run.queue.clear();
                } else {
                    self.start(round, Start::Hoist);
                    run.bot = Some(Bot::new(round, Start::Hoist));
                    run.queue = vec![Shot {
                        tick: self.session.tick + 20,
                        name: format!("r{}-a-cage", round.index() + 1),
                    }];
                }
                run.round_ticks = 0;
                run.step = 2;
                return Ok(true);
            }
            _ => {}
        }
        let round = run.rounds[0];
        let r = round.index() + 1;
        // Run ticks until a shot is due or the round ends.
        for _ in 0..240 {
            if run.queue.iter().any(|s| s.tick <= self.session.tick) {
                break;
            }
            let Some(bot) = run.bot.as_mut() else { break };
            let input = bot.act(&self.session);
            let before = self.events.len();
            self.tick(input);
            run.round_ticks += 1;
            let tick = self.session.tick;
            let mut add = |after: u64, what: &str| {
                run.queue.push(Shot {
                    tick: tick + after,
                    name: format!("r{r}-{what}"),
                })
            };
            let missing = run.missing;
            for event in self.events[before..].iter().cloned() {
                match event {
                    GameEvent::Slab(_) => add(14, "m-slab-dust"),
                    _ if missing => {}
                    GameEvent::HoistStarted => add(150, "b-hoist"),
                    GameEvent::HoistStopped => add(40, "c-landing"),
                    GameEvent::Hanging => add(20, "d-hang"),
                    GameEvent::CheckpointReached(_) => add(15, "e-checkpoint"),
                    GameEvent::CameraBeatStarted => add(90, "f-camera-beat"),
                    GameEvent::OnBeam => add(150, "g-beam"),
                    GameEvent::Jumped => add(8, "h-jump"),
                    GameEvent::FallStarted => add(45, "i-fall"),
                    GameEvent::Splash(_) => {
                        add(12, "j-splash");
                        add(70, "k-card");
                    }
                    _ => {}
                }
            }
            if r == 1 && run.round_ticks == 1300 && !run.missing {
                self.set_screen(Screen::Paused);
                self.shot(run, "r1-pause")?;
                self.set_screen(Screen::Playing);
            }
            if let Screen::Result(_) = self.screen {
                self.shot(run, &format!("r{r}-l-result"))?;
                run.rounds.remove(0);
                run.step = 1;
                return Ok(true);
            }
            if run.round_ticks > 60 * 240 {
                println!("shots: {} did not finish", round.title());
                run.rounds.remove(0);
                run.step = 1;
                return Ok(true);
            }
        }
        let due: Vec<String> = run
            .queue
            .iter()
            .filter(|s| s.tick <= self.session.tick)
            .map(|s| s.name.clone())
            .collect();
        run.queue.retain(|s| s.tick > self.session.tick);
        for name in due {
            if !run.taken.contains(&name) {
                self.shot(run, &name)?;
            }
        }
        if run.missing && run.taken.iter().any(|n| n.ends_with("m-slab-dust")) {
            run.missing = false;
            run.missed = true;
            self.end_round();
            run.step = 1;
        }
        let _ = dt;
        Ok(true)
    }
}
