//! Music and sound: the pack's chip songs played through the engine's mixer.
//!
//! The session, overworld and battle push [`SoundCue`]s as things happen; the music follows
//! the scene ([`scene_music`]): the map's song in the overworld, kept across maps that share
//! it, battle music in a battle, and a victory song once the foe faints. [`Sound`] renders
//! each song to looping PCM on a worker thread (songs take a moment to render) and each short
//! sound on the spot, and plays them on the engine's buses, so the player's volume settings
//! apply. Sound effects and cries mix over the music; jingles (healing, levelling up, getting
//! an item) quieten the music while they play, as the original's took over its channels.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};

use euc_audio::{render_song, AudioEngine, BusId, ChipSong, EventInstance, MediaId, RenderedSong};

use crate::data::ron;
use crate::pack::{paths, MusicIndex};
use crate::session::Session;

/// Something to hear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundCue {
    /// A sound effect (`sfx/<name>.ron`) on the effects bus.
    Sfx(&'static str),
    /// A menu sound on the interface bus.
    Ui(&'static str),
    /// A species' cry, by its constant.
    Cry(String),
    /// A short tune (`music/` or `sfx/`) that plays over the music, which goes quiet for it.
    Jingle(&'static str),
    /// A song for the rest of the battle, such as the victory tune.
    Music(&'static str),
}

/// Sound effect names in the pack.
pub mod sfx {
    pub const PRESS_AB: &str = "press_ab";
    pub const START_MENU: &str = "start_menu";
    pub const COLLISION: &str = "collision";
    pub const GO_INSIDE: &str = "go_inside";
    pub const GO_OUTSIDE: &str = "go_outside";
    pub const LEDGE: &str = "ledge";
    pub const BALL_TOSS: &str = "ball_toss";
    pub const BALL_POOF: &str = "ball_poof";
    pub const DAMAGE: &str = "damage";
    pub const SUPER_EFFECTIVE: &str = "super_effective";
    pub const NOT_VERY_EFFECTIVE: &str = "not_very_effective";
    pub const FAINT_FALL: &str = "faint_fall";
    pub const FAINT_THUD: &str = "faint_thud";
    pub const RUN: &str = "run";
    pub const LEVEL_UP: &str = "level_up";
    pub const GET_ITEM: &str = "get_item_1";
    pub const GET_KEY_ITEM: &str = "get_key_item";
    pub const CAUGHT_MON: &str = "caught_mon";
}

/// Song names in the pack.
pub mod music {
    pub const TITLE: &str = "title_screen";
    pub const WILD_BATTLE: &str = "wild_battle";
    pub const TRAINER_BATTLE: &str = "trainer_battle";
    pub const GYM_LEADER_BATTLE: &str = "gym_leader_battle";
    pub const FINAL_BATTLE: &str = "final_battle";
    pub const DEFEATED_WILD_MON: &str = "defeated_wild_mon";
    pub const DEFEATED_TRAINER: &str = "defeated_trainer";
    pub const DEFEATED_GYM_LEADER: &str = "defeated_gym_leader";
    pub const PKMN_HEALED: &str = "pkmn_healed";
}

/// Who a battle is against, for its music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BattleKind {
    Wild,
    Trainer,
    GymLeader,
    /// The champion.
    Final,
}

/// The song a battle plays.
pub fn battle_music(kind: BattleKind) -> &'static str {
    match kind {
        BattleKind::Wild => music::WILD_BATTLE,
        BattleKind::Trainer => music::TRAINER_BATTLE,
        BattleKind::GymLeader => music::GYM_LEADER_BATTLE,
        BattleKind::Final => music::FINAL_BATTLE,
    }
}

/// The song once a battle is won.
pub fn victory_music(kind: BattleKind) -> &'static str {
    match kind {
        BattleKind::Wild => music::DEFEATED_WILD_MON,
        BattleKind::Trainer => music::DEFEATED_TRAINER,
        BattleKind::GymLeader | BattleKind::Final => music::DEFEATED_GYM_LEADER,
    }
}

/// The song the scene plays: the title's, the battle's, or the map's.
pub fn scene_music(session: &Session, index: &MusicIndex) -> Option<String> {
    if session.at_title() {
        return Some(music::TITLE.to_string());
    }
    if let Some(kind) = session.battle_kind() {
        return Some(battle_music(kind).to_string());
    }
    if let Some(song) = &session.music {
        return Some(song.clone());
    }
    let world = session.world.as_ref()?;
    index.maps.get(world.map_name()).cloned()
}

/// Music fades out over this when the song changes.
const FADE_MS: u16 = 250;
/// How far the music falls while a jingle or a cry plays, in dB.
const JINGLE_DUCK_DB: f32 = -60.0;
const CRY_DUCK_DB: f32 = -8.0;
/// How fast the music's level moves, in dB a frame.
const DUCK_STEP_DB: f32 = 6.0;
/// Rendered songs kept loaded.
const SONGS_KEPT: usize = 6;

/// Music and sound for a session, on an [`AudioEngine`].
pub struct Sound {
    index: MusicIndex,
    /// The bus songs play on, under the music bus, so jingles can quieten it alone.
    songs: BusId,
    music: BusId,
    sfx: BusId,
    ui: BusId,
    loaded: HashMap<String, (MediaId, bool)>,
    /// Song names loaded, oldest first.
    song_order: Vec<String>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    jobs: Sender<(String, ChipSong)>,
    done: Receiver<(String, Result<RenderedSong, String>)>,
    current: Option<(String, Option<EventInstance>)>,
    battle_song: Option<&'static str>,
    jingle: Option<EventInstance>,
    cry: Option<EventInstance>,
    duck_db: f32,
}

impl Sound {
    /// Sound for the pack in `session`, or `None` (with a note on stderr) when the pack has no
    /// sound or the engine has no music bus.
    pub fn new(session: &Session, engine: &mut AudioEngine) -> Option<Self> {
        let index: MusicIndex = match ron(&session.data.content, paths::MUSIC_INDEX) {
            Ok(index) => index,
            Err(_) => {
                eprintln!(
                    "pokered: this pack has no sound; make it again with this build's pokered-import"
                );
                return None;
            }
        };
        let music = engine.bus_named("music")?;
        let sfx = engine.bus_named("sfx")?;
        let ui = engine.bus_named("ui")?;
        let songs = match engine.bus_named("chip_music") {
            Some(id) => id,
            None => engine.add_named_bus("chip_music", Some(music), 0.0).ok()?,
        };
        let rate = engine.config().sample_rate;
        let (jobs, inbox) = channel::<(String, ChipSong)>();
        let (outbox, done) = channel();
        std::thread::Builder::new()
            .name("pokered-music".into())
            .spawn(move || {
                while let Ok((name, song)) = inbox.recv() {
                    let result = render_song(&song, rate).map_err(|e| e.to_string());
                    if outbox.send((name, result)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        let mut sound = Self {
            index,
            songs,
            music,
            sfx,
            ui,
            loaded: HashMap::new(),
            song_order: Vec::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            jobs,
            done,
            current: None,
            battle_song: None,
            jingle: None,
            cry: None,
            duck_db: 0.0,
        };
        // Battles should start with their music at once.
        for name in [music::WILD_BATTLE, music::DEFEATED_WILD_MON] {
            sound.request(session, name);
        }
        Some(sound)
    }

    /// The song playing, or waiting to render.
    pub fn playing(&self) -> Option<&str> {
        self.current.as_ref().map(|(name, _)| name.as_str())
    }

    /// Sounds that would not load or render, by path or song name.
    pub fn failed(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self.failed.iter().map(String::as_str).collect();
        out.sort();
        out
    }

    /// Whether a song has rendered and loaded.
    pub fn is_loaded(&self, song: &str) -> bool {
        self.loaded.contains_key(&format!("music/{song}"))
    }

    /// Once a frame: plays the session's cues and keeps the music on the scene's song.
    pub fn update(&mut self, session: &mut Session, engine: &mut AudioEngine) {
        while let Ok((name, result)) = self.done.try_recv() {
            self.pending.remove(&name);
            match result.and_then(|song| {
                engine
                    .load_rendered(&format!("music/{name}"), &song)
                    .map_err(|e| e.to_string())
            }) {
                Ok(media) => {
                    self.loaded.insert(format!("music/{name}"), media);
                    self.song_order.push(name);
                    self.trim_songs(engine);
                }
                Err(e) => {
                    eprintln!("pokered: music {name}: {e}");
                    self.failed.insert(name);
                }
            }
        }
        for cue in session.take_sounds() {
            self.cue(session, engine, cue);
        }
        if !session.in_battle() {
            self.battle_song = None;
        }
        let wanted = match self.battle_song {
            Some(song) => Some(song.to_string()),
            None => scene_music(session, &self.index),
        };
        self.follow(session, engine, wanted);
        // The music falls away under a jingle, and a little under a cry.
        let jingle = self.jingle.is_some_and(|j| engine.is_playing(j));
        let cry = self.cry.is_some_and(|c| engine.is_playing(c));
        let target = if jingle {
            JINGLE_DUCK_DB
        } else if cry {
            CRY_DUCK_DB
        } else {
            0.0
        };
        if self.duck_db != target {
            let step = (target - self.duck_db).clamp(-DUCK_STEP_DB, DUCK_STEP_DB);
            self.duck_db += step;
            let _ = engine.set_bus_volume_db(self.songs, self.duck_db);
        }
        engine.update();
    }

    /// Plays one cue. [Sound::update] plays the session's; tests and tools can call this.
    pub fn cue(&mut self, session: &Session, engine: &mut AudioEngine, cue: SoundCue) {
        match cue {
            SoundCue::Sfx(name) => {
                self.play_short(session, engine, &paths::sfx(name), self.sfx);
            }
            SoundCue::Ui(name) => {
                self.play_short(session, engine, &paths::sfx(name), self.ui);
            }
            SoundCue::Cry(species) => {
                self.cry = self.play_short(session, engine, &paths::cry(&species), self.sfx);
            }
            SoundCue::Jingle(name) => {
                if let Some(j) = self.jingle.take() {
                    engine.stop(j, 20);
                }
                let path = if self.index.songs.iter().any(|s| s == name) {
                    paths::music(name)
                } else {
                    paths::sfx(name)
                };
                self.jingle = self.play_short(session, engine, &path, self.music);
            }
            SoundCue::Music(name) => {
                if session.in_battle() {
                    self.battle_song = Some(name);
                }
            }
        }
    }

    /// Renders (once) and plays a short sound at `path` on `bus`.
    fn play_short(
        &mut self,
        session: &Session,
        engine: &mut AudioEngine,
        path: &str,
        bus: BusId,
    ) -> Option<EventInstance> {
        if self.failed.contains(path) {
            return None;
        }
        let media = match self.loaded.get(path) {
            Some((media, _)) => *media,
            None => {
                let loaded = ron::<ChipSong>(&session.data.content, path).and_then(|song| {
                    song.validate().map_err(|e| e.to_string())?;
                    engine
                        .load_chip_song(path, &song)
                        .map_err(|e| e.to_string())
                });
                match loaded {
                    Ok(media) => {
                        self.loaded.insert(path.to_string(), media);
                        media.0
                    }
                    Err(e) => {
                        eprintln!("pokered: {e}");
                        self.failed.insert(path.to_string());
                        return None;
                    }
                }
            }
        };
        engine.play_media(media, bus, 1.0, false).ok()
    }

    /// Asks the worker to render a song, once.
    fn request(&mut self, session: &Session, name: &str) {
        let key = format!("music/{name}");
        if self.loaded.contains_key(&key)
            || self.pending.contains(name)
            || self.failed.contains(name)
        {
            return;
        }
        match ron::<ChipSong>(&session.data.content, &paths::music(name)) {
            Ok(song) => {
                if self.jobs.send((name.to_string(), song)).is_ok() {
                    self.pending.insert(name.to_string());
                }
            }
            Err(e) => {
                eprintln!("pokered: {e}");
                self.failed.insert(name.to_string());
            }
        }
    }

    /// Keeps the music on `wanted`: a new song fades the old one out and starts as soon as it
    /// has rendered; the same song carries on.
    fn follow(&mut self, session: &Session, engine: &mut AudioEngine, wanted: Option<String>) {
        let same = match (&self.current, &wanted) {
            (Some((now, _)), Some(want)) => now == want,
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some((_, Some(instance))) = self.current.take() {
                engine.stop(instance, FADE_MS);
            }
            self.current = wanted.map(|name| (name, None));
        }
        let Some((name, instance)) = &mut self.current else {
            return;
        };
        if instance.is_some() {
            return;
        }
        let name = name.clone();
        match self.loaded.get(&format!("music/{name}")).copied() {
            Some((media, loops)) => {
                if let Ok(i) = engine.play_media(media, self.songs, 1.0, loops) {
                    if let Some((_, slot)) = &mut self.current {
                        *slot = Some(i);
                    }
                    // Most recently used last.
                    self.song_order.retain(|s| *s != name);
                    self.song_order.push(name);
                }
            }
            None => self.request(session, &name),
        }
    }

    /// Unloads the oldest songs past [`SONGS_KEPT`], never the one playing.
    fn trim_songs(&mut self, engine: &mut AudioEngine) {
        while self.song_order.len() > SONGS_KEPT {
            let playing = self.playing().map(str::to_string);
            let Some(pos) = self
                .song_order
                .iter()
                .position(|s| Some(s) != playing.as_ref())
            else {
                return;
            };
            let name = self.song_order.remove(pos);
            if let Some((media, _)) = self.loaded.remove(&format!("music/{name}")) {
                engine.unload_media(media);
            }
        }
    }
}
