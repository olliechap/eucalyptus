//! Camera sequences played from data: shots on a timeline, with checkpoints to skip to;
//! dialogue in text boxes ([`dialogue`]); spoken conversations, barks and subtitles
//! ([`conversation`]); and missions, objectives and their journal ([`quest`]), saved with the
//! game ([`save`]). Sequences carry animation, sound, music, subtitle and gameplay tracks and
//! spline camera rails ([`tracks`]). [`net`] replicates the journal to clients. [`runner`]
//! plays a mission headless with a bot; the `tools` feature adds the `narrative_*` agent
//! surface. [`challenge`] holds races and challenges as data with their evaluator and results,
//! `race` (the feature `race`) puts pawns and vehicles through them,
//! and [`stream`] makes a sequence a streaming source so its cells load before its cuts.

#![forbid(unsafe_code)]

pub mod challenge;
pub mod conversation;
pub mod dialogue;
pub mod mission;
pub mod net;
pub mod quest;
#[cfg(feature = "race")]
pub mod race;
pub mod runner;
pub mod save;
pub mod scene;
pub mod stream;
pub mod tracks;

#[cfg(feature = "tools")]
pub mod agent_surface;
#[cfg(feature = "tools")]
pub use agent_surface::{NarrativeSurface, NARRATIVE_CONTENT_DIR};

use std::sync::Arc;

use euc_math::{Spline, Vec3};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The sequence format this build reads. Version 2 added tracks and rails, version 3 the scene
/// overrides that hold while it plays; older files have none and still load.
pub const SEQUENCE_VERSION: u16 = 3;

#[derive(Debug, Error, Clone, PartialEq)]
pub enum NarrativeError {
    #[error("narrative data parse: {0}")]
    Parse(String),
    #[error("narrative data version {0} is newer than this build reads")]
    BadVersion(u16),
    #[error("bad narrative data: {0}")]
    Invalid(String),
    #[error("quest graph has a cycle through node {0}")]
    Cycle(u32),
}

/// One camera key on a sequence timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraShot {
    pub start_s: f64,
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    #[serde(default = "default_fov")]
    pub fov_deg: f32,
    /// A hard cut into this shot. Otherwise the camera blends here from the previous shot.
    #[serde(default)]
    pub cut: bool,
}

pub(crate) fn default_fov() -> f32 {
    60.0
}

/// A cinematic timeline: camera shots and rails, and tracks of keys beside them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    pub version: u16,
    pub name: String,
    pub length_s: f64,
    pub shots: Vec<CameraShot>,
    /// Times `skip_to_checkpoint` jumps to, in seconds.
    #[serde(default)]
    pub checkpoints: Vec<f64>,
    /// Spline cameras that replace the shots while they run.
    #[serde(default)]
    pub rails: Vec<tracks::CameraRail>,
    #[serde(default)]
    pub tracks: Vec<tracks::Track>,
    /// Named scene overrides ([`scene`]) that hold while it plays (version 3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<quest::QuestKey>,
}

impl Sequence {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError> {
        let seq: Self =
            euc_reflect::from_ron(text).map_err(|e| NarrativeError::Parse(e.to_string()))?;
        seq.validate()?;
        Ok(seq)
    }

    pub fn to_ron(&self) -> Result<String, NarrativeError> {
        euc_reflect::to_ron(self).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    /// Checks the version, times and numbers.
    pub fn validate(&self) -> Result<(), NarrativeError> {
        if self.version > SEQUENCE_VERSION {
            return Err(NarrativeError::BadVersion(self.version));
        }
        if self.version < 3 && !self.overrides.is_empty() {
            return Err(NarrativeError::Invalid(format!(
                "{}: scene overrides need sequence version 3",
                self.name
            )));
        }
        if !(self.length_s.is_finite() && self.length_s >= 0.0) {
            return Err(NarrativeError::Invalid("length must be finite".into()));
        }
        if self.shots.is_empty() {
            return Err(NarrativeError::Invalid("no camera shots".into()));
        }
        let mut last = f64::NEG_INFINITY;
        for (i, shot) in self.shots.iter().enumerate() {
            let finite = shot.start_s.is_finite()
                && shot.fov_deg.is_finite()
                && shot
                    .position
                    .iter()
                    .chain(&shot.look_at)
                    .all(|v| v.is_finite());
            if !finite || shot.start_s < last || !(1.0..=170.0).contains(&shot.fov_deg) {
                return Err(NarrativeError::Invalid(format!("shot {i}")));
            }
            last = shot.start_s;
        }
        if self.checkpoints.iter().any(|c| !c.is_finite()) {
            return Err(NarrativeError::Invalid(
                "checkpoint times must be finite".into(),
            ));
        }
        for (i, rail) in self.rails.iter().enumerate() {
            rail.validate(i, self.length_s)?;
        }
        for (i, track) in self.tracks.iter().enumerate() {
            track.validate(i, self.length_s)?;
        }
        Ok(())
    }

    /// The rails' curves, in rail order.
    pub fn rail_splines(&self) -> Result<Vec<Spline>, NarrativeError> {
        self.rails.iter().map(tracks::CameraRail::spline).collect()
    }

    /// The rail driving the camera at `t`, if any.
    pub fn rail_at(&self, t: f64) -> Option<usize> {
        self.rails.iter().rposition(|r| r.active(t))
    }

    /// The camera at `t` seconds. Builds the rails' curves each call; a [`Sequencer`] keeps
    /// them.
    pub fn camera_at(&self, t: f64) -> CinematicCamera {
        let splines = self.rail_splines().unwrap_or_default();
        self.camera_on(t, &splines)
    }

    fn camera_on(&self, t: f64, splines: &[Spline]) -> CinematicCamera {
        if let Some((i, spline)) = self.rail_at(t).and_then(|i| splines.get(i).map(|s| (i, s))) {
            let rail = &self.rails[i];
            let mut camera = rail.camera(spline, t);
            camera.cut = rail.cut && t == rail.start_s;
            return camera;
        }
        self.shot_camera_at(t)
    }

    fn shot_camera_at(&self, t: f64) -> CinematicCamera {
        let next = self.shots.partition_point(|s| s.start_s <= t);
        let i = next.saturating_sub(1);
        let shot = &self.shots[i];
        let mut camera = CinematicCamera::from_shot(shot);
        if let Some(to) = self.shots.get(next).filter(|s| !s.cut && next > 0) {
            let span = to.start_s - shot.start_s;
            if span > 0.0 {
                let a = ((t - shot.start_s) / span).clamp(0.0, 1.0) as f32;
                let b = CinematicCamera::from_shot(to);
                camera.position = camera.position.lerp(b.position, a);
                camera.look_at = camera.look_at.lerp(b.look_at, a);
                camera.fov_deg += (b.fov_deg - camera.fov_deg) * a;
            }
        }
        camera.cut = shot.cut && next > 0 && t == shot.start_s;
        camera
    }
}

/// The camera a sequence drives this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CinematicCamera {
    pub position: Vec3,
    pub look_at: Vec3,
    pub fov_deg: f32,
    /// True on the tick of a hard cut.
    pub cut: bool,
}

impl CinematicCamera {
    fn from_shot(shot: &CameraShot) -> Self {
        let v = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
        Self {
            position: v(shot.position),
            look_at: v(shot.look_at),
            fov_deg: shot.fov_deg,
            cut: shot.cut,
        }
    }
}

/// Plays one sequence on the fixed tick, firing its tracks' keys as it goes.
#[derive(Clone, Debug, Default)]
pub struct Sequencer {
    sequence: Option<Arc<Sequence>>,
    splines: Vec<Spline>,
    time_s: f64,
    /// Keys at or before this time have fired.
    fired_to: f64,
    camera: Option<CinematicCamera>,
    rail: Option<usize>,
    state: tracks::SequenceState,
    events: Vec<tracks::SequenceEvent>,
    scratch: Vec<(f64, u32, u32)>,
}

impl Sequencer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts `seq` from its beginning and fires its keys at time 0.
    pub fn play(&mut self, seq: Arc<Sequence>) {
        self.splines = seq.rail_splines().unwrap_or_default();
        self.time_s = 0.0;
        self.fired_to = f64::NEG_INFINITY;
        self.state = tracks::SequenceState::default();
        self.rail = None;
        self.sequence = Some(seq);
        self.advance(0.0, tracks::Window::Play);
    }

    /// Advances by `dt` seconds. Returns false once the sequence has ended.
    pub fn tick(&mut self, dt: f64) -> bool {
        let Some(seq) = &self.sequence else {
            return false;
        };
        if dt.is_finite() && dt > 0.0 {
            self.time_s += dt;
        }
        if self.time_s >= seq.length_s {
            let end = seq.length_s;
            self.advance(end, tracks::Window::Play);
            self.end();
            return false;
        }
        self.advance(self.time_s, tracks::Window::Play);
        true
    }

    /// Jumps to the next checkpoint, or ends the sequence when there is none. Every gameplay
    /// effect keyed in between fires once, in order; animation parameters, music and the
    /// subtitle land where playing through would have left them; sounds in between are dropped.
    pub fn skip_to_checkpoint(&mut self) {
        let Some(seq) = &self.sequence else {
            return;
        };
        let next = seq
            .checkpoints
            .iter()
            .copied()
            .filter(|c| *c > self.time_s && *c < seq.length_s)
            .fold(None, |best: Option<f64>, c| {
                Some(best.map_or(c, |b| b.min(c)))
            });
        match next {
            Some(t) => {
                self.time_s = t;
                self.advance(t, tracks::Window::Skip);
            }
            None => {
                let end = seq.length_s;
                self.advance(end, tracks::Window::Skip);
                self.end();
            }
        }
    }

    fn advance(&mut self, to: f64, window: tracks::Window) {
        let Some(seq) = &self.sequence else {
            return;
        };
        tracks::fire(
            &seq.tracks,
            self.fired_to,
            to,
            window,
            &mut self.state,
            &mut self.scratch,
            &mut self.events,
        );
        self.fired_to = to;
        let rail = seq.rail_at(to);
        let mut camera = seq.camera_on(to, &self.splines);
        if rail.is_some() || self.rail.is_some() {
            // Onto, between and off rails is always a cut.
            camera.cut = rail != self.rail
                && rail.is_none_or(|i| seq.rails[i].cut)
                && self.rail.is_none_or(|i| seq.rails[i].cut);
        }
        self.rail = rail;
        self.camera = Some(camera);
    }

    fn end(&mut self) {
        self.events.push(tracks::SequenceEvent::Ended);
        self.stop();
    }

    /// Stops without firing anything more. Undrained events stay until drained.
    pub fn stop(&mut self) {
        self.sequence = None;
        self.camera = None;
        self.rail = None;
    }

    /// Moves the events fired so far into `out`.
    pub fn drain_events(&mut self, out: &mut Vec<tracks::SequenceEvent>) {
        out.append(&mut self.events);
    }

    /// What the tracks have set so far.
    pub fn state(&self) -> &tracks::SequenceState {
        &self.state
    }

    pub fn camera(&self) -> Option<&CinematicCamera> {
        self.camera.as_ref()
    }

    pub fn is_playing(&self) -> bool {
        self.sequence.is_some()
    }

    /// The sequence playing.
    pub fn sequence(&self) -> Option<&Arc<Sequence>> {
        self.sequence.as_ref()
    }

    pub fn time_s(&self) -> f64 {
        self.time_s
    }
}

/// A single held shot looking at a point: the simplest camera beat.
#[derive(Clone, Debug)]
pub struct CameraBeat {
    pub name: String,
    pub hold_secs: f32,
    pub look_at: Vec3,
}

impl CameraBeat {
    /// The beat as a one-shot sequence seen from `position`.
    pub fn to_sequence(&self, position: Vec3) -> Sequence {
        Sequence {
            version: SEQUENCE_VERSION,
            name: self.name.clone(),
            length_s: f64::from(self.hold_secs.max(0.0)),
            shots: vec![CameraShot {
                start_s: 0.0,
                position: [position.x, position.y, position.z],
                look_at: [self.look_at.x, self.look_at.y, self.look_at.z],
                fov_deg: default_fov(),
                cut: true,
            }],
            checkpoints: Vec::new(),
            rails: Vec::new(),
            tracks: Vec::new(),
            overrides: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BeatPlayer {
    pub beat: CameraBeat,
    pub elapsed: f32,
}

impl BeatPlayer {
    pub fn start(beat: CameraBeat) -> Self {
        Self { beat, elapsed: 0.0 }
    }

    /// Returns true while the beat is still holding.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.elapsed += dt.max(0.0);
        self.elapsed < self.beat.hold_secs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEAT: &str = r#"(
        version: 1,
        name: "before_the_jump",
        length_s: 3.0,
        shots: [
            (start_s: 0.0, position: (0.0, 40.0, 10.0), look_at: (0.0, 38.0, 0.0), cut: true),
            (start_s: 2.0, position: (0.0, 42.0, 6.0), look_at: (0.0, 0.0, 0.0), fov_deg: 40.0),
        ],
        checkpoints: [2.5],
    )"#;

    #[test]
    fn beat_holds_then_ends() {
        let mut player = BeatPlayer::start(CameraBeat {
            name: "look".into(),
            hold_secs: 1.0,
            look_at: Vec3::new(0.0, 2.0, 0.0),
        });
        assert!(player.tick(0.4));
        assert!(!player.tick(0.7));
        assert_eq!(player.beat.look_at.y, 2.0);
    }

    #[test]
    fn sequence_plays_from_data_and_blends() {
        let seq = Arc::new(Sequence::from_ron(BEAT).unwrap());
        let mut sequencer = Sequencer::new();
        sequencer.play(Arc::clone(&seq));
        assert!(sequencer.camera().unwrap().cut);
        assert_eq!(sequencer.camera().unwrap().fov_deg, 60.0);
        // 60 ticks at 60 Hz: halfway into the blend toward the second shot.
        for _ in 0..60 {
            assert!(sequencer.tick(1.0 / 60.0));
        }
        let camera = *sequencer.camera().unwrap();
        assert!((camera.fov_deg - 50.0).abs() < 0.1, "{camera:?}");
        assert!((camera.position.y - 41.0).abs() < 0.01);
        assert!(!camera.cut);
        sequencer.skip_to_checkpoint();
        assert!((sequencer.time_s() - 2.5).abs() < 1e-9);
        assert_eq!(sequencer.camera().unwrap().fov_deg, 40.0);
        sequencer.skip_to_checkpoint();
        assert!(!sequencer.is_playing() && sequencer.camera().is_none());
        assert_eq!(Sequence::from_ron(&seq.to_ron().unwrap()).unwrap(), *seq);
    }

    #[test]
    fn bad_sequences_are_refused() {
        assert!(matches!(
            Sequence::from_ron("("),
            Err(NarrativeError::Parse(_))
        ));
        let newer = BEAT.replace("version: 1", "version: 7");
        assert_eq!(
            Sequence::from_ron(&newer),
            Err(NarrativeError::BadVersion(7))
        );
        let backwards = BEAT.replace("start_s: 2.0", "start_s: -1.0");
        assert!(matches!(
            Sequence::from_ron(&backwards),
            Err(NarrativeError::Invalid(_))
        ));
        let beat = CameraBeat {
            name: "b".into(),
            hold_secs: 0.5,
            look_at: Vec3::ZERO,
        };
        let mut sequencer = Sequencer::new();
        sequencer.play(Arc::new(beat.to_sequence(Vec3::new(0.0, 1.0, 5.0))));
        assert!(sequencer.tick(0.25));
        assert!(!sequencer.tick(0.25));
    }
}
