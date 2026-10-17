//! Sound through `mer_audio`: the bank in `content/sounds/bank.ron`, its WAV media, and the
//! step from game events to posted sound events.
//!
//! The listener is the camera. Troy's sounds come from Troy, the hoist's from the cage, the
//! splash and the slab from where he landed, and the party and the landing call from the crowd
//! on the pool deck, all through the engine's 3D path. Two global parameters shape the beds:
//! [`HEIGHT`] (Troy's height above the street) brings the wind bed up and opens its filter, and
//! [`DECK_GAP`] (how far he is above or below the party) brings the crowd up as he nears the deck.

use std::collections::BTreeSet;
use std::path::Path;

use mer_asset_pipeline::decode_wav;
use mer_audio::{
    AudioConfig, AudioEngine, ContainerNode, EmitterPose, EventInstance, ListenerPose, ParamId,
    SoundBank, SoundEventId,
};
use mer_ecs::{Entity, World, WorldDesc};
use mer_math::{Quat, Vec3, WorldPos};

use crate::round::Round;
use crate::scene::Surface;
use crate::session::{GameEvent, Session};

/// Troy's height above the street in metres. The wind beds follow it.
pub const HEIGHT: &str = "spd.height";
/// How far Troy is above or below the party on the deck, in metres. The crowd follows it.
pub const DECK_GAP: &str = "spd.deck_gap";
/// How long the beds take to follow a new height, in ms.
const FOLLOW_MS: u16 = 150;
/// The hoist motor, which plays until the cage stops.
const MOTOR: &str = "spd.hoist.motor";
/// From the cage floor up to where the motor and chain sound, in metres.
const CAGE_SOUND_UP_M: f32 = 1.3;
/// The party's spread when there is nobody to measure, in metres.
const DECK_SIZE_M: f32 = 16.0;

/// Where a sound comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Troy: his steps, rungs, clanks, jump and fall.
    Troy,
    /// The hoist cage on the mast.
    Cage,
    /// The party on the pool deck.
    Crowd,
    /// Where Troy last landed.
    Landing,
    /// No position: the wind round Troy and the menus.
    Around,
}

impl Source {
    fn slot(self) -> Option<usize> {
        match self {
            Source::Troy => Some(0),
            Source::Cage => Some(1),
            Source::Crowd => Some(2),
            Source::Landing => Some(3),
            Source::Around => None,
        }
    }
}

/// The sound events a game event posts, in order, and where each comes from.
pub fn cues(event: &GameEvent) -> &'static [(&'static str, Source)] {
    use Source::*;
    match event {
        GameEvent::HoistStarted => &[
            ("spd.hoist.start", Cage),
            ("spd.hoist.chain", Cage),
            (MOTOR, Cage),
        ],
        GameEvent::HoistStopped => &[("spd.hoist.stop", Cage)],
        GameEvent::Footstep(Surface::Slab) => &[("spd.step.concrete", Troy)],
        GameEvent::Footstep(_) => &[("spd.step.steel", Troy)],
        GameEvent::LadderRung => &[("spd.ladder.rung", Troy)],
        GameEvent::CheckpointReached(_) | GameEvent::OnBeam => &[("spd.clank", Troy)],
        GameEvent::Jumped => &[("spd.jump", Troy)],
        GameEvent::FallStarted => &[("spd.fall.whoosh", Troy)],
        GameEvent::GustWarning => &[("spd.gust.warning", Around)],
        GameEvent::GustStarted => &[("spd.gust", Around)],
        GameEvent::Splash(_) => &[("spd.splash", Landing)],
        GameEvent::Slab(_) => &[("spd.slab", Landing)],
        GameEvent::CrowdCheer => &[("spd.crowd.cheer", Crowd)],
        GameEvent::CallTen => &[("spd.crowd.ten", Crowd), ("spd.call.ten", Crowd)],
        _ => &[],
    }
}

/// Where the game's sounds come from this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Places {
    /// Troy's feet.
    pub troy: WorldPos,
    /// The middle of the hoist cage.
    pub cage: WorldPos,
    /// The middle of the party on the pool deck.
    pub crowd: WorldPos,
    /// How wide the party stands. Up close the crowd fills more of the image.
    pub crowd_size_m: f32,
}

impl Places {
    pub fn of(session: &Session) -> Self {
        let people = &session.crowd.people;
        let (crowd, crowd_size_m) = if people.is_empty() {
            let deck = session
                .scene
                .marker("crowd.pool_edge")
                .or_else(|_| session.scene.marker("pool.centre"))
                .map_or([32.0, 128.0, 0.0], |m| m.pos);
            (crate::scene::pos(deck), DECK_SIZE_M)
        } else {
            let n = people.len() as f64;
            let sum = people
                .iter()
                .fold(mer_math::DVec3::new(0.0, 0.0, 0.0), |a, p| {
                    mer_math::DVec3::new(
                        a.x + p.position.0.x,
                        a.y + p.position.0.y,
                        a.z + p.position.0.z,
                    )
                });
            let centre = WorldPos(mer_math::DVec3::new(sum.x / n, sum.y / n, sum.z / n));
            let reach = people
                .iter()
                .map(|p| {
                    let d = p.position.relative_to(centre);
                    (d.x * d.x + d.z * d.z).sqrt()
                })
                .fold(0.0f32, f32::max);
            (centre, 2.0 * reach)
        };
        Self {
            troy: session.feet(),
            cage: session.cage_feet().offset(Vec3::UP * CAGE_SOUND_UP_M),
            crowd,
            crowd_size_m,
        }
    }

    /// Troy's height above the street: what the wind bed follows.
    pub fn height_m(&self) -> f32 {
        self.troy.0.y as f32
    }

    /// How far Troy is above or below the party: what the crowd follows.
    pub fn deck_gap_m(&self) -> f32 {
        (self.troy.0.y - self.crowd.0.y).abs() as f32
    }

    /// Where a landing event's splash or thud comes from.
    pub fn landing(&self, event: &GameEvent) -> Option<WorldPos> {
        match event {
            GameEvent::Splash(_) => Some(self.troy),
            GameEvent::Slab(miss) => Some(miss.at),
            _ => None,
        }
    }
}

/// The listener for a camera at `position` turned by `rotation`.
pub fn listener(position: WorldPos, rotation: Quat) -> ListenerPose {
    ListenerPose {
        position,
        forward: rotation.rotate(Vec3::FORWARD),
        up: rotation.rotate(Vec3::UP),
        velocity: Vec3::ZERO,
    }
}

fn media_of(node: &ContainerNode, out: &mut BTreeSet<String>) {
    match node {
        ContainerNode::Sample { media, .. } => {
            out.insert(media.clone());
        }
        ContainerNode::Random { children, .. }
        | ContainerNode::Sequence { children }
        | ContainerNode::Layer { children } => {
            for child in children {
                media_of(child, out);
            }
        }
        ContainerNode::Switch { cases, default, .. } => {
            for (_, child) in cases {
                media_of(child, out);
            }
            if let Some(child) = default {
                media_of(child, out);
            }
        }
        #[allow(unreachable_patterns)]
        _ => {}
    }
}

/// The game's sound: an engine on the output device (or headless when there is none) and the
/// loops it keeps running.
pub struct Sound {
    engine: AudioEngine,
    pub device: Option<String>,
    motor: EventInstance,
    wind: EventInstance,
    murmur: EventInstance,
    /// Emitters for Troy, the cage, the crowd and the landing, in [`Source`] slot order.
    emitters: [Entity; 4],
}

fn id(name: &str) -> SoundEventId {
    SoundEventId::from_name(name)
}

impl Sound {
    /// Opens the output device and loads the bank and its media from `sounds`.
    pub fn new(sounds: &Path, silent: bool) -> Result<Self, String> {
        let config = AudioConfig::default();
        let (engine, device) = if silent {
            (AudioEngine::new(config).map_err(|e| e.to_string())?, None)
        } else {
            match AudioEngine::open_device(config.clone()) {
                Ok(engine) => {
                    let name = engine.output_device().ok().map(|o| o.device.clone());
                    (engine, name)
                }
                Err(e) => {
                    eprintln!("sky-pool-drop: no sound output ({e}); playing silently");
                    (AudioEngine::new(config).map_err(|e| e.to_string())?, None)
                }
            }
        };
        // The emitters only need ids of their own; nothing else lives in this world.
        let mut ids = World::new(WorldDesc::default());
        let emitters = [ids.spawn(), ids.spawn(), ids.spawn(), ids.spawn()];
        let mut sound = Self {
            engine,
            device,
            motor: EventInstance::NONE,
            wind: EventInstance::NONE,
            murmur: EventInstance::NONE,
            emitters,
        };
        let text = std::fs::read_to_string(sounds.join("bank.ron")).map_err(|e| e.to_string())?;
        let bank = SoundBank::from_ron(&text).map_err(|e| e.to_string())?;
        let mut media = BTreeSet::new();
        for event in &bank.events {
            media_of(&event.root, &mut media);
        }
        for name in media {
            let path = sounds.join(format!("{name}.wav"));
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let wav = decode_wav(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            sound
                .engine
                .load_media(
                    &name,
                    &wav.samples,
                    usize::from(wav.channels),
                    wav.sample_rate,
                )
                .map_err(|e| format!("{name}: {e}"))?;
        }
        sound.engine.load_bank(&bank).map_err(|e| e.to_string())?;
        Ok(sound)
    }

    fn post(&mut self, name: &str) -> EventInstance {
        self.post_from(name, Source::Around)
    }

    fn emitter(&self, source: Source) -> Option<Entity> {
        source.slot().map(|i| self.emitters[i])
    }

    fn post_from(&mut self, name: &str, source: Source) -> EventInstance {
        let emitter = self.emitter(source);
        self.engine.post(id(name), emitter, &[])
    }

    /// Moves the listener to the camera and the emitters to `places`, and sets the height
    /// parameters the beds follow. Once a frame, before [`Sound::play`].
    pub fn follow(&mut self, places: &Places, listener: ListenerPose) {
        self.engine.set_listener(listener);
        let [troy, cage, crowd, _] = self.emitters;
        self.engine.set_emitter(troy, EmitterPose::at(places.troy));
        self.engine.set_emitter(
            cage,
            EmitterPose {
                size_m: 2.0,
                ..EmitterPose::at(places.cage)
            },
        );
        self.engine.set_emitter(
            crowd,
            EmitterPose {
                size_m: places.crowd_size_m,
                ..EmitterPose::at(places.crowd)
            },
        );
        self.engine
            .set_global_param_over(ParamId::from_name(HEIGHT), places.height_m(), FOLLOW_MS);
        self.engine.set_global_param_over(
            ParamId::from_name(DECK_GAP),
            places.deck_gap_m(),
            FOLLOW_MS,
        );
    }

    fn stop(&mut self, which: EventInstance, fade_ms: u16) {
        if !which.is_none() {
            self.engine.stop(which, fade_ms);
        }
    }

    /// The player's volumes, mono, night mode and mute on focus loss.
    pub fn set_mix(&mut self, mix: mer_audio::MixSettings) {
        self.engine.set_mix_settings(mix);
    }

    /// Whether the window has focus, for mute on focus loss.
    pub fn set_focused(&mut self, focused: bool) {
        self.engine.set_focused(focused);
    }

    pub fn ui_click(&mut self) {
        self.post("spd.ui.click");
    }

    pub fn ui_confirm(&mut self) {
        self.post("spd.ui.confirm");
    }

    pub fn ui_back(&mut self) {
        self.post("spd.ui.back");
    }

    /// Starts the round's wind bed and the party's murmur, or stops them with `None`.
    pub fn set_round(&mut self, round: Option<Round>) {
        let (wind, murmur) = (self.wind, self.murmur);
        self.stop(wind, 600);
        self.stop(murmur, 600);
        self.wind = EventInstance::NONE;
        self.murmur = EventInstance::NONE;
        let motor = self.motor;
        self.stop(motor, 100);
        self.motor = EventInstance::NONE;
        let Some(round) = round else {
            return;
        };
        let bed = match round {
            Round::TierOne => "spd.wind.light",
            Round::TierTwo | Round::NightRun => "spd.wind.moderate",
            Round::TierThree => "spd.wind.strong",
        };
        self.wind = self.post(bed);
        self.murmur = self.post_from("spd.crowd.murmur", Source::Crowd);
    }

    /// Plays what this frame's game events sound like, each from where it happens.
    pub fn play(&mut self, events: &[GameEvent], places: &Places) {
        for event in events {
            if matches!(event, GameEvent::HoistStopped) {
                let motor = self.motor;
                self.stop(motor, 150);
                self.motor = EventInstance::NONE;
            }
            if let (Some(at), Some(landing)) =
                (places.landing(event), self.emitter(Source::Landing))
            {
                self.engine.set_emitter(landing, EmitterPose::at(at));
            }
            for &(name, source) in cues(event) {
                let instance = self.post_from(name, source);
                if name == MOTOR {
                    self.motor = instance;
                }
            }
        }
        self.engine.update();
    }

    /// Mixes `frames` when there is no device, so voices still advance and end.
    pub fn idle(&mut self, frames: usize) {
        if self.device.is_none() {
            let _ = self.engine.mix(frames);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use mer_audio::{ParamTarget, SpatialMode};
    use mer_gameplay::MemorySaveStorage;
    use mer_math::DVec3;

    use super::*;
    use crate::round::Phase;
    use crate::session::{Miss, SessionDesc, Start};
    use crate::troy::SpdInput;

    fn sounds() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("content/sounds")
    }

    fn bank() -> SoundBank {
        SoundBank::from_ron(&std::fs::read_to_string(sounds().join("bank.ron")).unwrap()).unwrap()
    }

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    /// Well past every event's reach, so whatever is there is silent.
    fn far() -> WorldPos {
        at(0.0, 0.0, 10_000.0)
    }

    /// Everything far away but Troy.
    fn troy_at(troy: WorldPos) -> Places {
        Places {
            troy,
            cage: far(),
            crowd: far(),
            crowd_size_m: 0.0,
        }
    }

    /// RMS of the left and right channels of interleaved stereo.
    fn rms(out: &[f32]) -> (f32, f32) {
        let side = |c: usize| {
            let n = out.len() / 2;
            (out.iter().skip(c).step_by(2).map(|s| s * s).sum::<f32>() / n as f32).sqrt()
        };
        (side(0), side(1))
    }

    /// How much of the left channel is high: the RMS of its sample-to-sample change over its RMS.
    fn brightness(out: &[f32]) -> f32 {
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let diff = left.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>();
        let level = left.iter().map(|s| s * s).sum::<f32>();
        (diff / level.max(1e-12)).sqrt()
    }

    fn quiet() -> Sound {
        Sound::new(&sounds(), true).unwrap()
    }

    /// The listener at `position`, facing -z, so +x is to its right.
    fn ears(position: WorldPos) -> ListenerPose {
        listener(position, Quat::IDENTITY)
    }

    fn samples() -> Vec<GameEvent> {
        let miss = Miss {
            at: at(30.0, 128.0, 6.0),
            distance_m: 3.0,
            speed_m_s: 20.0,
            surface: Some(Surface::Slab),
        };
        vec![
            GameEvent::HoistStarted,
            GameEvent::HoistStopped,
            GameEvent::Footstep(Surface::Slab),
            GameEvent::Footstep(Surface::Mast),
            GameEvent::LadderRung,
            GameEvent::CheckpointReached(1),
            GameEvent::OnBeam,
            GameEvent::Jumped,
            GameEvent::FallStarted,
            GameEvent::GustWarning,
            GameEvent::GustStarted,
            GameEvent::Slab(miss),
            GameEvent::CrowdCheer,
            GameEvent::CallTen,
        ]
    }

    #[test]
    fn placed_cues_are_3d_and_the_rest_are_not() {
        let bank = bank();
        let mut placed = 0;
        for event in samples() {
            assert!(!cues(&event).is_empty(), "{event:?} is silent");
            for &(name, source) in cues(&event) {
                let e = bank
                    .events
                    .iter()
                    .find(|e| e.name == name)
                    .unwrap_or_else(|| panic!("{name} is not in the bank"));
                let three_d = matches!(e.spatial, SpatialMode::ThreeD { .. });
                assert_eq!(three_d, source != Source::Around, "{name} from {source:?}");
                placed += usize::from(three_d);
            }
        }
        assert!(placed >= 12);
        for e in bank.events.iter().filter(|e| e.name.starts_with("spd.ui.")) {
            assert_eq!(e.spatial, SpatialMode::TwoD, "{}", e.name);
        }
        let murmur = bank.events.iter().find(|e| e.name == "spd.crowd.murmur");
        assert!(matches!(
            murmur.map(|e| e.spatial),
            Some(SpatialMode::ThreeD { .. })
        ));
    }

    #[test]
    fn places_follow_troy_the_cage_and_the_party() {
        let desc = SessionDesc::shipped(0, 7).unwrap();
        let mut s = Session::new(desc, MemorySaveStorage::new()).unwrap();
        s.start_round(Round::TierOne, Start::Hoist).unwrap();
        s.step(SpdInput {
            interact: true,
            ..SpdInput::default()
        });
        for _ in 0..240 {
            s.step(SpdInput::default());
        }
        assert_eq!(s.phase, Phase::Riding);
        let places = Places::of(&s);
        assert_eq!(places.troy, s.feet());
        assert!(places.height_m() > 5.0, "the cage rose");
        // The cage sounds from just above Troy's feet, where he rides.
        let cage = places.cage.relative_to(places.troy);
        assert!(cage.x.abs() < 0.1 && cage.z.abs() < 0.1, "{cage:?}");
        assert!((cage.y - CAGE_SOUND_UP_M).abs() < 0.1, "{cage:?}");
        // The party stands on the deck round the pool, at 128 m.
        let crowd = places.crowd.0;
        assert!((crowd.y - 128.0).abs() < 0.5, "{crowd:?}");
        assert!((22.0..=44.0).contains(&crowd.x), "{crowd:?}");
        assert!((-10.0..=10.0).contains(&crowd.z), "{crowd:?}");
        assert!(places.crowd_size_m > 2.0);
        let gap = places.deck_gap_m();
        assert!((gap - (crowd.y - places.troy.0.y).abs() as f32).abs() < 1e-3);
        // A splash comes from Troy; a slab from where he hit.
        let miss = Miss {
            at: at(30.0, 128.0, 6.0),
            distance_m: 3.0,
            speed_m_s: 20.0,
            surface: Some(Surface::Slab),
        };
        assert_eq!(places.landing(&GameEvent::Slab(miss)), Some(miss.at));
        let card = crate::score::ScoreCard {
            score: 8.0,
            line_loss: 0.5,
            speed_loss: 1.0,
            tilt_loss: 0.5,
            ten: false,
            offset_m: 0.4,
            speed_m_s: 20.0,
            tilt_deg: 10.0,
        };
        assert_eq!(places.landing(&GameEvent::Splash(card)), Some(places.troy));
        assert_eq!(places.landing(&GameEvent::Jumped), None);
    }

    #[test]
    fn a_sound_comes_from_where_it_happens() {
        // A step with Troy to the listener's right is louder on the right.
        let mut sound = quiet();
        let places = troy_at(at(6.0, 0.0, 0.0));
        sound.follow(&places, ears(WorldPos::ORIGIN));
        sound.play(&[GameEvent::Footstep(Surface::Mast)], &places);
        let (left, right) = rms(&sound.engine.mix(9_600));
        assert!(right > 2.0 * left, "left {left} right {right}");
        let near = left + right;
        // The same step 80 m off is quieter.
        let mut sound = quiet();
        let places = troy_at(at(80.0, 0.0, 0.0));
        sound.follow(&places, ears(WorldPos::ORIGIN));
        sound.play(&[GameEvent::Footstep(Surface::Mast)], &places);
        let (left, right) = rms(&sound.engine.mix(9_600));
        assert!(
            left + right < 0.3 * near,
            "near {near} far {}",
            left + right
        );
        // A slab comes from where Troy hit, to the left, even with Troy to the right.
        let mut sound = quiet();
        let places = troy_at(at(6.0, 0.0, 0.0));
        let miss = Miss {
            at: at(-8.0, 0.0, 0.0),
            distance_m: 3.0,
            speed_m_s: 20.0,
            surface: Some(Surface::Slab),
        };
        sound.follow(&places, ears(WorldPos::ORIGIN));
        sound.play(&[GameEvent::Slab(miss)], &places);
        let (left, right) = rms(&sound.engine.mix(9_600));
        assert!(left > 2.0 * right, "left {left} right {right}");
        // The landing call comes from the party, ahead and to the right.
        let mut sound = quiet();
        let mut places = troy_at(at(0.0, 0.0, 0.0));
        places.crowd = at(30.0, 0.0, -10.0);
        places.crowd_size_m = 4.0;
        sound.follow(&places, ears(WorldPos::ORIGIN));
        sound.play(&[GameEvent::CallTen], &places);
        let (left, right) = rms(&sound.engine.mix(24_000));
        assert!(right > 1.5 * left, "left {left} right {right}");
    }

    #[test]
    fn the_hoist_motor_runs_from_the_cage_until_it_stops() {
        let mut sound = quiet();
        let mut places = troy_at(far());
        places.cage = at(-5.0, 0.0, 0.0);
        sound.follow(&places, ears(WorldPos::ORIGIN));
        sound.play(&[GameEvent::HoistStarted], &places);
        let _ = sound.engine.mix(48_000);
        let motor = sound.motor;
        assert!(sound.engine.is_playing(motor));
        let (left, right) = rms(&sound.engine.mix(9_600));
        assert!(left > 2.0 * right, "left {left} right {right}");
        sound.play(&[GameEvent::HoistStopped], &places);
        let _ = sound.engine.mix(48_000);
        // The next update hears that the voice ended.
        sound.engine.update();
        assert!(!sound.engine.is_playing(motor));
        assert!(sound.motor.is_none());
    }

    /// The tier three wind bed with Troy at `height`, alone: level and brightness.
    fn wind_at(height: f64) -> (f32, f32) {
        let mut sound = quiet();
        let places = troy_at(at(0.0, height, 0.0));
        sound.follow(&places, ears(at(0.0, height, 5.0)));
        sound.set_round(Some(Round::TierThree));
        sound.play(&[], &places);
        let _ = sound.engine.mix(24_000);
        let out = sound.engine.mix(48_000);
        let (left, right) = rms(&out);
        (left + right, brightness(&out))
    }

    #[test]
    fn the_wind_bed_is_louder_and_brighter_higher_up() {
        let street = wind_at(0.0);
        let deck = wind_at(128.0);
        let jib = wind_at(171.0);
        assert!(street.0 > 0.0);
        assert!(
            street.0 < deck.0 && deck.0 < jib.0,
            "{street:?} {deck:?} {jib:?}"
        );
        assert!(jib.0 > 2.0 * street.0, "{street:?} {jib:?}");
        assert!(
            street.1 < deck.1 && deck.1 < jib.1,
            "{street:?} {deck:?} {jib:?}"
        );
    }

    /// The murmur alone with Troy `gap` metres above the party, which stays put.
    fn murmur_at(gap: f64) -> f32 {
        let mut sound = quiet();
        let places = Places {
            troy: at(0.0, 128.0 + gap, 0.0),
            cage: far(),
            crowd: at(0.0, 128.0, -20.0),
            crowd_size_m: 10.0,
        };
        sound.follow(&places, ears(at(0.0, 128.0, 0.0)));
        sound.post_from("spd.crowd.murmur", Source::Crowd);
        let _ = sound.engine.mix(24_000);
        let (left, right) = rms(&sound.engine.mix(48_000));
        left + right
    }

    #[test]
    fn the_crowd_is_louder_as_troy_nears_the_deck() {
        let (jib, walk, deck) = (murmur_at(43.0), murmur_at(13.0), murmur_at(0.0));
        assert!(jib > 0.0);
        assert!(jib < walk && walk < deck, "{jib} {walk} {deck}");
        assert!(deck > 2.0 * jib, "{jib} {deck}");
    }

    #[test]
    fn height_curves_only_rise_with_height_and_fall_with_the_gap() {
        let bank = bank();
        let curve = |event: &str, param: &str, target: ParamTarget| {
            let e = bank.events.iter().find(|e| e.name == event).unwrap();
            e.bindings
                .iter()
                .find(|b| b.param == param && b.target == target)
                .unwrap_or_else(|| panic!("{event} has no {param} {target:?} curve"))
                .clone()
        };
        let heights: Vec<f32> = (0..=40).map(|i| i as f32 * 5.0).collect();
        for bed in ["spd.wind.light", "spd.wind.moderate", "spd.wind.strong"] {
            for target in [ParamTarget::VolumeDb, ParamTarget::LowpassHz] {
                let c = curve(bed, HEIGHT, target);
                let values: Vec<f32> = heights.iter().map(|&h| c.eval(h)).collect();
                assert!(values.windows(2).all(|w| w[1] >= w[0]), "{bed} {target:?}");
                assert!(values[values.len() - 1] > values[0], "{bed} {target:?}");
            }
        }
        for crowd in ["spd.crowd.murmur", "spd.crowd.cheer", "spd.crowd.ten"] {
            let c = curve(crowd, DECK_GAP, ParamTarget::VolumeDb);
            let values: Vec<f32> = heights.iter().map(|&h| c.eval(h)).collect();
            assert!(values.windows(2).all(|w| w[1] <= w[0]), "{crowd}");
            assert_eq!(c.eval(0.0), 0.0, "{crowd} is as authored on the deck");
        }
    }
}
