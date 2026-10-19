//! The game in its window, through the engine's game client on the `forward2d` pipeline: a
//! 160 by 144 pixel canvas scaled up by whole pixels, the fixed tick, input and saves.

use std::path::{Path, PathBuf};

use euc_client::{Client, ClientArgs, ClientDesc, ContentSource, PLAYER};
use euc_gameplay::{DirSaveStorage, SaveStorage};
use euc_platform::{known_dir, KnownDir};
use euc_renderer::CanvasFrame;

use crate::data::GameData;
use crate::gfx::{Textures, SCREEN_H, SCREEN_W};
use crate::input::{self, Held, Pad};
use crate::session::{SaveData, Session};
use crate::sound::Sound;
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

/// The game in the client.
pub struct Game {
    session: Session,
    textures: Textures,
    pad: Pad,
    accumulator: f32,
    shot: Option<PathBuf>,
    /// Music and sound, when there is an audio engine and the pack has sound.
    sound: Option<Sound>,
}

impl Game {
    pub fn new(client: &mut Client, shot: Option<PathBuf>) -> Result<Self, String> {
        let content = std::mem::replace(&mut client.content, euc_client::Content::empty());
        let data = GameData::load(content)?;
        let save = if shot.is_some() { None } else { read_save() };
        let mut session = Session::new(data, save, 7);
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

    fn draw(&mut self, client: &mut Client, capture: Option<&Path>) -> Result<(), String> {
        let mut frame = CanvasFrame::new(SCREEN_W, SCREEN_H);
        self.session.draw(&mut frame, &mut self.textures)?;
        self.textures.canvas().submit(frame);
        client.render_2d(capture)
    }
}

impl euc_client::Game for Game {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        if let Some(path) = self.shot.take() {
            // A screenshot: a few ticks to settle, then one frame.
            for _ in 0..30 {
                self.session.tick(&Pad::idle())?;
            }
            self.draw(client, Some(&path))?;
            println!("shot {}", path.display());
            return Ok(false);
        }
        let dt = client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, input::QUIT.id) {
            return Ok(false);
        }
        let held = Self::held(client);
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
        self.draw(client, None)?;
        Ok(true)
    }
}

/// Plays the slice with the bot on a headless client and saves a screenshot at each of its
/// marks into `dir`. Prints each shot and what happened.
pub fn bot_shots(dir: &Path, data: Option<&Path>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut desc = ClientDesc::new(NAME, PROGRAM).two_d();
    desc.width = SCREEN_W * 4;
    desc.height = SCREEN_H * 4;
    desc.content = Some(data_source(data)?);
    let mut client = Client::headless(desc)?;
    let content = std::mem::replace(&mut client.content, euc_client::Content::empty());
    let mut session = Session::new(GameData::load(content)?, None, 7);
    session.new_game()?;
    let mut textures = Textures::new(client.features.canvas()?.clone())?;
    let mut bot = crate::bot::Bot::new(crate::bot::slice_plan());
    let ticks = crate::bot::run(&mut session, &mut bot, 60 * 60 * 20, |name, session| {
        let mut frame = CanvasFrame::new(SCREEN_W, SCREEN_H);
        session.draw(&mut frame, &mut textures)?;
        textures.canvas().submit(frame);
        let path = dir.join(format!("{name}.png"));
        client.render_2d(Some(&path))?;
        println!("shot {}", path.display());
        Ok(())
    })?;
    let lead = session
        .party
        .first()
        .map(|m| format!("{} lv{} {}hp", m.nick, m.level, m.hp));
    println!(
        "done in {ticks} ticks ({:.0} s of play): party {:?}, {} battles, {} steps",
        ticks as f32 / TICK_HZ,
        lead,
        session.battles,
        session.steps
    );
    Ok(())
}

/// Opens the window and plays until the player quits.
pub fn run(args: &ClientArgs, data: Option<&Path>) -> Result<(), String> {
    let mut desc = ClientDesc::new(NAME, PROGRAM).two_d();
    desc.width = SCREEN_W * 4;
    desc.height = SCREEN_H * 4;
    desc.input = input::input_desc();
    desc.content = Some(data_source(data)?);
    args.apply(&mut desc);
    let shot = args.shot.clone();
    euc_client::run(desc, |client| Game::new(client, shot))
}
