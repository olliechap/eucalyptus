//! The windowed client. The engine's game client (`mer_client`) opens the window and runs it:
//! the GPU, the deferred renderer with materials, lighting, the analytic sky and haze, post (auto
//! exposure, TAA, bloom, AgX) and the UI pass, the player's settings, input through `mer_input`
//! and sound through `mer_audio`. This module is the game's side of it: the session, the
//! greybox, the menus and HUD, the camera, the game's sounds and its rumble. `--shots DIR` lets
//! the bot play every round and saves screenshots of each round's key moments.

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

use mer_client::{
    Camera, Client, ClientDesc, Content, ContentSource, SettingsStep, WorldFeatures,
    SHOT_WARM_FRAMES,
};
use mer_gameplay::{DirSaveStorage, MemorySaveStorage, SaveStorage};
use mer_math::{DVec3, WorldPos};
use mer_platform::{known_dir, now_ns, KnownDir};
use mer_settings::{Page, ScreenCommand};
use mer_ui::UiFrameInput;

use crate::bot::{Bot, BOT_YAW};
use crate::pie::NAME;
use crate::progress::Progress;
use crate::round::{Phase, Round};
use crate::session::{GameEvent, Session, SessionDesc, Start};
use controls::{Controls, INTERACT, JUMP, MOVE};
use effects::Effects;
use hud::{hud_frame, Hud, HudInput, MenuCommand, Screen};
use rumble::Rumble;
use sound::Sound;
use world_view::WorldView;

/// The program's name: the save folder, the package's warm-up and what messages start with.
pub const PROGRAM: &str = "sky-pool-drop";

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

/// The crate's own `content/`, which a cargo run reads.
pub fn dev_content_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("content")
}

/// Where the game's content comes from: `SPD_CONTENT` when set (the cook's `content.mpak`, a
/// folder holding it, or a content folder); else the cooked package beside the executable as
/// packaged on Windows and Linux (`<exe dir>/content/content.mpak`), or in a macOS bundle's
/// `Contents/Resources/content`; else the crate's own `content/` when run with cargo.
pub fn content_source() -> ContentSource {
    mer_client::content_source("SPD_CONTENT", dev_content_dir())
}

/// The crate's own content folder, opened, for tests and tools.
pub fn dev_content() -> Content {
    Content::open(ContentSource::Folder(dev_content_dir())).expect("the crate's content folder")
}

/// `SPD_LIGHT_DEBUG` shows one lighting term for checking screenshots: `ao`, `indirect`,
/// `shadow`, or `baked` for sky-only ambient instead of screen-space GI.
fn light_debug(features: &WorldFeatures) {
    let Ok(mode) = std::env::var("SPD_LIGHT_DEBUG") else {
        return;
    };
    if let Err(e) = features.light_debug(&mode) {
        eprintln!("{PROGRAM}: SPD_LIGHT_DEBUG: {e}");
    }
}

/// The client the game opens: its window, the Settings rows it honours and its actions. The
/// screenshot run draws offscreen with the default settings, no gamepads and no sound device.
pub fn client_desc(options: &ClientOptions) -> ClientDesc {
    let mut desc = ClientDesc::new(NAME, PROGRAM);
    desc.width = options.width;
    desc.height = options.height;
    desc.display = options.display;
    desc.offscreen = options.shots.is_some();
    desc.silent = options.silent;
    desc.settings = settings::desc();
    desc.input = controls::input_desc();
    desc.content = Some(content_source());
    desc
}

/// Opens the window and runs the game until the player quits.
pub fn run(options: ClientOptions) -> Result<(), String> {
    mer_client::run(client_desc(&options), |client| {
        SkyPoolDrop::new(client, options)
    })
}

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

/// The game in the client's window.
struct SkyPoolDrop {
    options: ClientOptions,
    effects: Effects,
    view: WorldView,
    hud: Hud,
    controls: Controls,
    /// `None` when the client has no audio engine or the bank did not load.
    sound: Option<Sound>,
    rumble: Rumble,
    /// The screen Settings goes back to.
    settings_back: Screen,
    session: Session,
    screen: Screen,
    accumulator: f32,
    events: Vec<GameEvent>,
    shots: Option<ShotRun>,
}

fn save_storage(shots: bool) -> Box<dyn SaveStorage> {
    if shots {
        return Box::new(MemorySaveStorage::new());
    }
    match known_dir(PROGRAM, KnownDir::Saves) {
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

impl mer_client::Game for SkyPoolDrop {
    /// Lighting's debug view, then the screenshot run or the round the command line asks for,
    /// once the client has applied the player's settings.
    fn start(&mut self, client: &mut Client) -> Result<(), String> {
        light_debug(client.features.world()?);
        if let Some(dir) = self.options.shots.clone() {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            self.shots = Some(ShotRun {
                dir,
                bot: None,
                queue: Vec::new(),
                rounds: self
                    .options
                    .round
                    .map_or_else(|| Round::ALL.to_vec(), |r| vec![r]),
                taken: Vec::new(),
                step: 0,
                round_ticks: 0,
                missing: false,
                missed: false,
            });
        } else if let Some(round) = self.options.round {
            self.begin_round(client, round, Start::Hoist);
        }
        Ok(())
    }

    /// One frame of play, or of the screenshot run. Returns false when the player quit.
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if self.shots.is_some() {
            return self.shot_frame(client);
        }
        let dt = client.begin_frame();
        let menu_open = self.screen != Screen::Playing;
        client.input.sample(menu_open);
        let ui_input = if menu_open {
            client.input.ui_frame(dt)
        } else {
            UiFrameInput::default()
        };
        if self.screen == Screen::Playing {
            if self.controls.pause_pressed(&client.input) {
                self.set_screen(client, Screen::Paused);
            } else {
                let input = self.controls.play_input(&client.input, dt);
                self.accumulator += dt;
                let step = self.session.dt;
                let mut steps = 0;
                while self.accumulator >= step && steps < 6 {
                    self.accumulator -= step;
                    steps += 1;
                    self.tick(client, input);
                    if self.screen != Screen::Playing {
                        break;
                    }
                }
            }
        } else {
            // Keep the pause edge fresh so Escape does not reopen the menu at once.
            let _ = self.controls.pause_pressed(&client.input);
        }
        if let (Some(sound), Some(audio)) = (&mut self.sound, &mut client.audio) {
            let places = sound::Places::of(&self.session);
            let camera = Self::camera(&self.session, client.time);
            let ears = sound::listener(camera.position, camera.rotation);
            sound.follow(&mut audio.engine, &places, ears);
            sound.play(&mut audio.engine, &self.events, &places);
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
            &mut client.input.runtime.haptics,
            now_ns(),
        );
        self.draw(client, &ui_input, dt, None)
    }

    /// Losing focus mid-round pauses.
    fn focus(&mut self, client: &mut Client, focused: bool) {
        if !focused && self.screen == Screen::Playing {
            self.set_screen(client, Screen::Paused);
        }
    }
}

impl SkyPoolDrop {
    /// The session and everything the game draws, in the client's renderer.
    fn new(client: &mut Client, options: ClientOptions) -> Result<Self, String> {
        let shots = options.shots.is_some();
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
        let world = client.features.world()?.clone();
        let materials = world.materials.clone();
        let characters = world.characters.clone();
        let view = WorldView::new(
            &mut client.renderer,
            materials,
            Some(characters),
            &session,
            &client.content,
        )?;
        // Troy's graph runs in the session, so his pose follows the fixed tick.
        if let Some(graph) = view.troy_graph() {
            if let Err(e) = session.animate(graph) {
                eprintln!("{PROGRAM}: Troy does not animate ({e})");
            }
        }
        let water_y = session
            .scene
            .marker("pool.centre")
            .map_or(127.7, |m| m.pos[1]);
        let (width, height) = client.size();
        let hud = Hud::new(
            &client.content,
            width as f32,
            height as f32,
            client.scale_factor(),
            &client.settings.strings(),
        )
        .map_err(|e| format!("UI: {e}"))?;
        let content = &client.content;
        let sound = client.audio.as_mut().and_then(|audio| {
            Sound::new(audio, content)
                .map_err(|e| eprintln!("{PROGRAM}: sound did not start: {e}"))
                .ok()
        });
        let effects = Effects::new(world.vfx.clone(), content, water_y);
        Ok(Self {
            options,
            effects,
            view,
            hud,
            controls: Controls::default(),
            sound,
            rumble: Rumble::new(),
            settings_back: Screen::Title,
            session,
            screen: Screen::Title,
            accumulator: 0.0,
            events: Vec::new(),
            shots: None,
        })
    }

    /// Shows `screen`. Play captures the cursor for mouse look; pausing stops the rumble.
    fn set_screen(&mut self, client: &mut Client, screen: Screen) {
        self.screen = screen;
        if self.screen == Screen::Paused {
            self.rumble.stop(&mut client.input.runtime.haptics);
        }
        client.capture_cursor(self.screen == Screen::Playing);
    }

    /// What the player did on the open Settings page: the client carries it out and applies
    /// what changed. Leaving goes back to the screen Settings was opened from.
    fn settings_command(&mut self, client: &mut Client, command: ScreenCommand) {
        let Screen::Settings(page) = self.screen else {
            return;
        };
        match client.run_settings(command, page) {
            SettingsStep::Stay => {}
            SettingsStep::Page(page) => self.set_screen(client, Screen::Settings(page)),
            SettingsStep::Leave => {
                let back = std::mem::replace(&mut self.settings_back, Screen::Title);
                self.set_screen(client, back);
            }
        }
    }

    fn begin_round(&mut self, client: &mut Client, round: Round, start: Start) {
        match self.session.start_round(round, start) {
            Ok(()) => {
                self.events.append(&mut self.session.events);
                if let (Some(sound), Some(audio)) = (&mut self.sound, &mut client.audio) {
                    sound.set_round(&mut audio.engine, Some(round));
                }
                self.controls.look_yaw = BOT_YAW;
                self.controls.look_pitch = -0.2;
                self.accumulator = 0.0;
                self.set_screen(client, Screen::Playing);
            }
            Err(e) => eprintln!("{PROGRAM}: {e}"),
        }
    }

    fn end_round(&mut self, client: &mut Client) {
        self.session.quit_round();
        if let (Some(sound), Some(audio)) = (&mut self.sound, &mut client.audio) {
            sound.set_round(&mut audio.engine, None);
        }
    }

    fn command(&mut self, client: &mut Client, c: MenuCommand) -> bool {
        if let (Some(sound), Some(audio)) = (&self.sound, &mut client.audio) {
            let engine = &mut audio.engine;
            match c {
                MenuCommand::Back
                | MenuCommand::Settings(ScreenCommand::Back | ScreenCommand::RevertDisplay) => {
                    sound.ui_back(engine)
                }
                MenuCommand::Settings(ScreenCommand::Edit { .. } | ScreenCommand::Page(_)) => {
                    sound.ui_click(engine)
                }
                _ => sound.ui_confirm(engine),
            }
        }
        match c {
            MenuCommand::Play => self.set_screen(client, Screen::Rounds),
            MenuCommand::Quit => return false,
            MenuCommand::Start(round, start) => self.begin_round(client, round, start),
            MenuCommand::Resume => self.set_screen(client, Screen::Playing),
            MenuCommand::Checkpoint => {
                if let Some(round) = self.session.round {
                    let start = if self.session.checkpoint_reached {
                        Start::Checkpoint
                    } else {
                        Start::Hoist
                    };
                    self.begin_round(client, round, start);
                }
            }
            MenuCommand::Restart => {
                if let Some(round) = self.session.round {
                    self.begin_round(client, round, Start::Hoist);
                }
            }
            MenuCommand::RoundSelect => {
                self.end_round(client);
                self.set_screen(client, Screen::Rounds);
            }
            MenuCommand::TitleScreen => {
                self.end_round(client);
                self.set_screen(client, Screen::Title);
            }
            MenuCommand::OpenSettings => {
                self.settings_back = self.screen.clone();
                client.refresh_monitors();
                self.set_screen(client, Screen::Settings(Page::Display));
            }
            MenuCommand::Settings(command) => self.settings_command(client, command),
            MenuCommand::Back => match self.screen {
                Screen::Paused => self.set_screen(client, Screen::Playing),
                Screen::Rounds => self.set_screen(client, Screen::Title),
                Screen::Result(_) => self.set_screen(client, Screen::Rounds),
                Screen::Settings(_) => self.settings_command(client, ScreenCommand::Back),
                _ => {}
            },
        }
        true
    }

    /// Steps the session once with `input` and keeps its events for the frame.
    fn tick(&mut self, client: &mut Client, input: crate::troy::SpdInput) {
        self.session.step(input);
        self.events.extend(self.session.events.iter().cloned());
        if self.session.phase == Phase::Over && self.session.round.is_some() {
            if let Some(result) = self.session.results.last().cloned() {
                let _ = self.session.save_progress_now();
                self.end_round(client);
                self.set_screen(client, Screen::Result(Box::new(result)));
            }
        }
    }

    /// The camera at `time`: the session's in a round, else a slow orbit round the crane and
    /// the pool behind the menus.
    fn camera(session: &Session, time: f32) -> Camera {
        if session.round.is_some() {
            if let Some(cam) = session.camera_view() {
                return Camera::new(cam.position, cam.rotation, cam.fov_deg.to_radians());
            }
        }
        let t = time * 0.05;
        let eye = [16.0 + 70.0 * t.cos(), 150.0, 70.0 * t.sin()];
        let at = |p: [f32; 3]| WorldPos(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64));
        Camera::looking_at(at(eye), at([16.0, 135.0, 0.0]), 60f32.to_radians())
    }

    fn heading_deg(&self, client: &Client) -> f32 {
        let yaw = if client.offscreen() {
            BOT_YAW
        } else {
            self.controls.look_yaw
        };
        (-yaw).to_degrees().rem_euclid(360.0)
    }

    /// Updates the HUD and draws one frame, into the window or, offscreen, into `capture`.
    fn draw(
        &mut self,
        client: &mut Client,
        ui_input: &UiFrameInput,
        dt: f32,
        capture: Option<&Path>,
    ) -> Result<bool, String> {
        let lit = self.screen.lit_round(self.session.round);
        if let Some(world) = &client.features.world {
            self.view.set_round(world, lit, &self.session);
        }
        self.view.sync(&mut client.renderer, &self.session);
        let (w, h) = client.size();
        let state = match self.screen {
            Screen::Settings(page) => Some(client.settings_screen(page)),
            _ => None,
        };
        let input = HudInput {
            screen: &self.screen,
            events: &self.events,
            heading_deg: self.heading_deg(client),
            interact: client.input.label(INTERACT),
            jump: client.input.label(JUMP),
            moving: client.input.label(MOVE),
            dt,
            width: w as f32,
            height: h as f32,
            scale: client.scale_factor() * client.settings.ui_scale(),
            settings: state.as_ref(),
            subtitles: client.settings.subtitles(),
        };
        let commands = hud_frame(&mut self.hud, &self.session, &input, ui_input);
        self.effects.play(
            &self.events,
            self.session.round,
            self.session.feet(),
            self.session.tick,
        );
        self.events.clear();
        client.features.ui.submit(&self.hud.ui);
        let mut keep_going = true;
        for c in commands {
            keep_going &= self.command(client, c);
        }
        let camera = Self::camera(&self.session, client.time);
        let troy = self.session.round.is_some().then(|| self.session.feet());
        let falling = self.session.phase == Phase::Falling;
        self.view
            .clear_lattice(&mut client.renderer, camera.position, troy, falling);
        let c = &self.session.tuning.camera;
        self.view
            .fade_troy(camera.position, troy, c.fade_near_m, c.fade_gone_m);
        client.render(&camera, capture)?;
        Ok(keep_going)
    }

    /// The screenshot run: the bot plays; frames are drawn only around the shots.
    fn shot_frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let Some(mut run) = self.shots.take() else {
            return Ok(false);
        };
        let result = self.shot_step(client, &mut run);
        self.shots = Some(run);
        result
    }

    fn shot(&mut self, client: &mut Client, run: &mut ShotRun, name: &str) -> Result<(), String> {
        // Effects run on game time, so particles age between shots as they would in play.
        let dt = self.session.dt;
        client.time = client.time.max(self.session.tick as f32 * dt);
        // Each shot is a cut that the client settles: materials, exposure and TAA history.
        let path = run.dir.join(format!("{name}.png"));
        client.shot(&path, SHOT_WARM_FRAMES, dt, |client, capture| {
            self.draw(client, &UiFrameInput::default(), dt, capture)
                .map(|_| ())
        })?;
        run.taken.push(name.to_string());
        Ok(())
    }

    fn shot_step(&mut self, client: &mut Client, run: &mut ShotRun) -> Result<bool, String> {
        match run.step {
            0 => {
                self.set_screen(client, Screen::Title);
                self.shot(client, run, "00-title")?;
                self.set_screen(client, Screen::Rounds);
                self.shot(client, run, "01-rounds")?;
                self.set_screen(client, Screen::Settings(Page::Audio));
                self.shot(client, run, "02-settings-audio")?;
                self.set_screen(client, Screen::Settings(Page::Controls));
                self.shot(client, run, "03-settings-controls")?;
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
                    self.begin_round(client, round, Start::Checkpoint);
                    run.bot = Some(
                        Bot::new(round, Start::Checkpoint)
                            .aiming_at(crate::scene::pos([23.0, 127.7, 0.0])),
                    );
                    run.queue.clear();
                } else {
                    self.begin_round(client, round, Start::Hoist);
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
            self.tick(client, input);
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
                self.set_screen(client, Screen::Paused);
                self.shot(client, run, "r1-pause")?;
                self.set_screen(client, Screen::Playing);
            }
            if let Screen::Result(_) = self.screen {
                self.shot(client, run, &format!("r{r}-l-result"))?;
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
                self.shot(client, run, &name)?;
            }
        }
        if run.missing && run.taken.iter().any(|n| n.ends_with("m-slab-dust")) {
            run.missing = false;
            run.missed = true;
            self.end_round(client);
            run.step = 1;
        }
        Ok(true)
    }
}
