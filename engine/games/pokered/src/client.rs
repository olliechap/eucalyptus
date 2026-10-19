//! The game in its window, through the engine's game client with both the pixel canvas and
//! the 3D world features: a 160 by 144 canvas scaled up by whole pixels (the classic view),
//! or the voxel view's world with the canvas over it, the fixed tick, input and saves.

use std::path::{Path, PathBuf};

use euc_client::{Client, ClientArgs, ClientDesc, ContentSource, PLAYER};
use euc_gameplay::{DirSaveStorage, SaveStorage};
use euc_platform::{known_dir, KnownDir};
use euc_renderer::CanvasFrame;

use crate::data::GameData;
use crate::gfx::{Textures, SCREEN_H, WIDE_W};
use crate::input::{self, Held, Pad};
use crate::session::{SaveData, Session};
use crate::sound::Sound;
use crate::voxel::VoxelView;
use crate::TICK_HZ;

pub const NAME: &str = "Pokered";
pub const PROGRAM: &str = "pokered";
/// The environment variable naming the data pack folder.
pub const DATA_VAR: &str = "POKERED_DATA";
/// The file in the save folder that remembers where the pack is.
const DATA_PATH_FILE: &str = "data-path.txt";
const SAVE_SLOT: &str = "save";

/// Where the data pack is: `--data`, else `POKERED_DATA`, else the folder remembered from an
/// earlier `--data`, else `pokered-data` beside the program. A path given is remembered.
pub fn data_source(given: Option<&Path>) -> Result<ContentSource, String> {
    let remembered = known_dir(PROGRAM, KnownDir::Saves)
        .ok()
        .map(|d| d.join(DATA_PATH_FILE));
    let found = given
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os(DATA_VAR).map(PathBuf::from))
        .or_else(|| {
            let file = remembered.as_ref()?;
            std::fs::read_to_string(file)
                .ok()
                .map(|s| PathBuf::from(s.trim()))
        })
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.join("pokered-data"))
        });
    let Some(path) = found.filter(|p| p.join(crate::pack::paths::INFO).is_file()) else {
        return Err(format!(
            "no pokered data pack found. Make one with `pokered-import <your pokered clone> <folder>`, \
             then run with `--data <folder>` (it is remembered) or set {DATA_VAR}. See the game's README."
        ));
    };
    if given.is_some() {
        if let Some(file) = &remembered {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(file, path.display().to_string());
        }
    }
    Ok(ContentSource::Folder(path))
}

fn storage() -> Option<DirSaveStorage> {
    known_dir(PROGRAM, KnownDir::Saves)
        .ok()
        .map(DirSaveStorage::new)
}

fn read_save() -> Option<SaveData> {
    let bytes = storage()?.read(SAVE_SLOT).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The player's options, kept apart from the save so the title screen has them too.
const OPTIONS_SLOT: &str = "options";

fn read_options() -> Option<crate::menus::Options> {
    let bytes = storage()?.read(OPTIONS_SLOT).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_options(o: &crate::menus::Options) {
    match (storage(), serde_json::to_vec_pretty(o)) {
        (Some(store), Ok(bytes)) => {
            if let Err(e) = store.write(OPTIONS_SLOT, &bytes) {
                eprintln!("{PROGRAM}: options: {e}");
            }
        }
        _ => eprintln!("{PROGRAM}: options: no save folder"),
    }
}

/// The game's client description: room for the widescreen canvas (256 by 144) at four times,
/// over the 3D world features the voxel view draws with.
fn client_desc() -> ClientDesc {
    let mut desc = ClientDesc::new(NAME, PROGRAM).two_d_with_world();
    desc.width = WIDE_W * 4;
    desc.height = SCREEN_H * 4;
    desc
}

/// Frames a voxel-view screenshot settles for, and their step.
const SHOT_WARM: usize = 20;
const SHOT_DT: f32 = 1.0 / 60.0;

/// The game in the client.
pub struct Game {
    session: Session,
    textures: Textures,
    pad: Pad,
    accumulator: f32,
    shot: Option<PathBuf>,
    /// Music and sound, when there is an audio engine and the pack has sound.
    sound: Option<Sound>,
    voxel: VoxelView,
    /// Whether the voxel view is on.
    three_d: bool,
    /// Whether the view button was held last frame.
    view_held: bool,
}

impl Game {
    pub fn new(client: &mut Client, shot: Option<PathBuf>, three_d: bool) -> Result<Self, String> {
        let content = std::mem::replace(&mut client.content, euc_client::Content::empty());
        let data = GameData::load(content)?;
        let save = if shot.is_some() { None } else { read_save() };
        let mut session = Session::new(data, save, 7);
        if shot.is_none() {
            if let Some(o) = read_options() {
                session.options = o;
            }
        }
        if three_d {
            session.options.voxel = true;
        }
        let three_d = session.options.voxel;
        session.apply_options();
        if shot.is_some() {
            session.new_game()?;
        }
        let textures = Textures::new(client.features.canvas()?.clone())?;
        // A screenshot run plays nothing.
        let sound = match (&mut client.audio, &shot) {
            (Some(audio), None) => Sound::new(&session, &mut audio.engine),
            _ => None,
        };
        Ok(Self {
            session,
            textures,
            pad: Pad::idle(),
            accumulator: 0.0,
            shot,
            sound,
            voxel: VoxelView::new(),
            three_d,
            view_held: false,
        })
    }

    fn held(client: &Client) -> Held {
        let map = client.input.map();
        let on = |a: euc_input::InputAction| map.pressed(PLAYER, a.id);
        Held {
            up: on(input::UP),
            down: on(input::DOWN),
            left: on(input::LEFT),
            right: on(input::RIGHT),
            a: on(input::A_BUTTON),
            b: on(input::B),
            start: on(input::START),
            select: on(input::SELECT),
        }
    }

    fn draw(
        &mut self,
        client: &mut Client,
        dt: Option<f32>,
        capture: Option<&Path>,
    ) -> Result<(), String> {
        if self.three_d {
            return self
                .voxel
                .draw(client, &mut self.session, &mut self.textures, dt, capture);
        }
        draw_2d(client, &mut self.session, &mut self.textures, capture)
    }
}

/// One frame of the classic view: the whole canvas.
fn draw_2d(
    client: &mut Client,
    session: &mut Session,
    textures: &mut Textures,
    capture: Option<&Path>,
) -> Result<(), String> {
    let (w, h) = session.screen_size();
    let mut frame = CanvasFrame::new(w, h);
    session.draw(&mut frame, textures)?;
    textures.canvas().submit(frame);
    client.render_2d(capture)
}

impl euc_client::Game for Game {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if let Some(path) = self.shot.take() {
            // A screenshot: a few ticks to settle, then one frame.
            for _ in 0..30 {
                self.session.tick(&Pad::idle())?;
            }
            if self.three_d {
                let (voxel, session, textures) =
                    (&mut self.voxel, &mut self.session, &mut self.textures);
                client.shot(&path, SHOT_WARM, SHOT_DT, |client, capture| {
                    voxel.draw(client, session, textures, Some(SHOT_DT), capture)
                })?;
            } else {
                self.draw(client, None, Some(&path))?;
                println!("shot {}", path.display());
            }
            return Ok(false);
        }
        let dt = client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, input::QUIT.id) {
            return Ok(false);
        }
        let held = Self::held(client);
        // F2 or Select switches views; the session does not see it.
        let view = held.select || client.input.map().pressed(PLAYER, input::VIEW.id);
        if view && !self.view_held {
            self.session.options.voxel = !self.session.options.voxel;
            self.session.options_changed = true;
        }
        self.view_held = view;
        // The OPTION screen switches views too.
        if self.session.options.voxel != self.three_d {
            self.three_d = self.session.options.voxel;
            if !self.three_d {
                self.voxel.hide(client);
            }
        }
        self.accumulator += dt;
        let step = 1.0 / TICK_HZ;
        let mut ticks = 0;
        while self.accumulator >= step && ticks < 6 {
            self.accumulator -= step;
            ticks += 1;
            self.pad = Pad::next(&self.pad, held);
            self.session.tick(&self.pad)?;
        }
        if let (Some(sound), Some(audio)) = (&mut self.sound, &mut client.audio) {
            sound.update(&mut self.session, &mut audio.engine);
        }
        if self.session.options_changed {
            self.session.options_changed = false;
            write_options(&self.session.options);
        }
        if let Some(save) = self.session.saved.take() {
            match (storage(), serde_json::to_vec_pretty(&save)) {
                (Some(store), Ok(bytes)) => {
                    if let Err(e) = store.write(SAVE_SLOT, &bytes) {
                        eprintln!("{PROGRAM}: save: {e}");
                    }
                }
                _ => eprintln!("{PROGRAM}: save: no save folder"),
            }
        }
        self.draw(client, Some(dt), None)?;
        Ok(true)
    }
}

/// Marks the bot's run also takes in the voxel view, as `<mark>-3d`.
pub const VOXEL_SHOTS: [&str; 4] = ["pallet", "oak-walks", "route1", "pewter"];

/// Plays the slice with the bot on a headless client and saves a screenshot at each of its
/// marks into `dir`, and a voxel-view one at each of [`VOXEL_SHOTS`]. Prints each shot, each
/// voxel map build, and what happened.
pub fn bot_shots(dir: &Path, data: Option<&Path>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut desc = client_desc();
    desc.content = Some(data_source(data)?);
    let mut client = Client::headless(desc)?;
    client.apply_settings();
    let content = std::mem::replace(&mut client.content, euc_client::Content::empty());
    // From the title, as a player starts.
    let mut session = Session::new(GameData::load(content)?, None, 7);
    let mut textures = Textures::new(client.features.canvas()?.clone())?;
    let mut voxel = VoxelView::new();
    let mut bot =
        crate::bot::Bot::new(crate::bot::story_plan()).watching(crate::bot::story_watchers());
    let ticks = crate::bot::run(
        &mut session,
        &mut bot,
        crate::bot::STORY_TICKS,
        |name, session| {
            let path = dir.join(format!("{name}.png"));
            draw_2d(&mut client, session, &mut textures, Some(&path))?;
            println!("shot {}", path.display());
            if VOXEL_SHOTS.contains(&name) {
                let path = dir.join(format!("{name}-3d.png"));
                client.shot(&path, SHOT_WARM, SHOT_DT, |client, capture| {
                    voxel.draw(client, session, &mut textures, Some(SHOT_DT), capture)
                })?;
                if let Some(b) = voxel.last_build.take() {
                    println!(
                    "voxel {}: {} vertices, {} triangles, {} buildings, {}x{} texture, built in {:.1} ms",
                    b.map, b.vertices, b.triangles, b.buildings, b.texture.0, b.texture.1, b.millis
                );
                }
                voxel.hide(&mut client);
            }
            Ok(())
        },
    )?;
    let lead = session
        .party
        .first()
        .map(|m| format!("{} lv{} {}hp", m.nick, m.level, m.hp));
    println!(
        "done in {ticks} ticks ({:.0} s of play): party {:?}, {} battles ({} won, {} lost), {} steps, badges {:?}",
        ticks as f32 / TICK_HZ,
        lead,
        session.battles,
        bot.won,
        bot.lost,
        session.steps,
        session.badges
    );
    Ok(())
}

/// Opens the window and plays until the player quits; `three_d` starts in the voxel view.
pub fn run(args: &ClientArgs, data: Option<&Path>, three_d: bool) -> Result<(), String> {
    let mut desc = client_desc();
    desc.input = input::input_desc();
    desc.content = Some(data_source(data)?);
    args.apply(&mut desc);
    let shot = args.shot.clone();
    euc_client::run(desc, |client| Game::new(client, shot, three_d))
}
