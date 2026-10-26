//! Sequence tracks beside the camera (NARR-05): animation parameters, sounds and music states,
//! subtitles and gameplay effects keyed on the sequence timeline, and spline cameras on rails.
//!
//! The [`Sequencer`](crate::Sequencer) fires every key whose time falls in the window a tick
//! advanced over, in time order (then track, then key order), as [`SequenceEvent`]s. A skip fires
//! the same window as latent state instead: every gameplay effect in order, then the last value
//! of each animation parameter and the music state it changed, and the subtitle up at the new
//! time; one-shot sounds are dropped. Either way [`SequenceState`] ends the same.

use std::collections::BTreeMap;

use euc_audio_types::SoundEventId;
use euc_math::{Spline, SplineKind, Vec3};
use euc_reflect::LocKey;
use serde::{Deserialize, Serialize};

use crate::conversation::{SpeakerId, SubtitleLine};
use crate::quest::{QuestEffect, QuestKey};
use crate::{CinematicCamera, NarrativeError};

/// An animation graph parameter set on an actor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimKey {
    pub t: f64,
    pub param: QuestKey,
    pub value: f32,
}

/// A sound event posted on the actor's emitter, or a 2D sound with none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundKey {
    pub t: f64,
    pub sound: SoundEventId,
}

/// A music state request, by id, for the game's audio bridge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicKey {
    pub t: f64,
    pub state: QuestKey,
}

/// A subtitle up from `t` for `duration_s`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubtitleKey {
    pub t: f64,
    pub line: u32,
    pub speaker: SpeakerId,
    pub text: LocKey,
    pub duration_s: f32,
}

/// A gameplay effect, the same closed enum quest nodes raise.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectKey {
    pub t: f64,
    pub effect: QuestEffect,
}

/// One track of a sequence. Keys are in time order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Track {
    Animation {
        actor: QuestKey,
        keys: Vec<AnimKey>,
    },
    Sound {
        #[serde(default)]
        actor: Option<QuestKey>,
        keys: Vec<SoundKey>,
    },
    Music {
        keys: Vec<MusicKey>,
    },
    Subtitles {
        keys: Vec<SubtitleKey>,
    },
    Events {
        keys: Vec<EffectKey>,
    },
}

impl Track {
    fn times(&self) -> Vec<f64> {
        match self {
            Track::Animation { keys, .. } => keys.iter().map(|k| k.t).collect(),
            Track::Sound { keys, .. } => keys.iter().map(|k| k.t).collect(),
            Track::Music { keys } => keys.iter().map(|k| k.t).collect(),
            Track::Subtitles { keys } => keys.iter().map(|k| k.t).collect(),
            Track::Events { keys } => keys.iter().map(|k| k.t).collect(),
        }
    }

    fn key_count(&self) -> usize {
        match self {
            Track::Animation { keys, .. } => keys.len(),
            Track::Sound { keys, .. } => keys.len(),
            Track::Music { keys } => keys.len(),
            Track::Subtitles { keys } => keys.len(),
            Track::Events { keys } => keys.len(),
        }
    }

    fn time(&self, k: usize) -> f64 {
        match self {
            Track::Animation { keys, .. } => keys[k].t,
            Track::Sound { keys, .. } => keys[k].t,
            Track::Music { keys } => keys[k].t,
            Track::Subtitles { keys } => keys[k].t,
            Track::Events { keys } => keys[k].t,
        }
    }

    pub(crate) fn validate(&self, i: usize, length_s: f64) -> Result<(), NarrativeError> {
        let mut last = 0.0;
        for t in self.times() {
            if !t.is_finite() || t < last || t > length_s {
                return Err(NarrativeError::Invalid(format!("track {i}: key at {t}")));
            }
            last = t;
        }
        let ok = match self {
            Track::Animation { keys, .. } => keys.iter().all(|k| k.value.is_finite()),
            Track::Subtitles { keys } => keys
                .iter()
                .all(|k| k.duration_s.is_finite() && k.duration_s > 0.0),
            _ => true,
        };
        if !ok {
            return Err(NarrativeError::Invalid(format!("track {i}: bad key value")));
        }
        Ok(())
    }
}

/// How a rail's points make a curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RailKind {
    /// Through every point (centripetal Catmull-Rom).
    #[default]
    Through,
    /// Cubic Bézier: on-curve points with two handles between each pair (3n + 1 points).
    Bezier,
}

/// A spline camera: from `start_s` to `end_s` the camera moves along the curve at a steady
/// speed, looking at `look_at` or, without one, along the curve. While a rail is active it
/// replaces the shots; the latest-listed active rail wins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraRail {
    pub start_s: f64,
    pub end_s: f64,
    #[serde(default)]
    pub kind: RailKind,
    pub points: Vec<[f32; 3]>,
    #[serde(default)]
    pub look_at: Option<[f32; 3]>,
    #[serde(default = "crate::default_fov")]
    pub fov_deg: f32,
    /// Cut onto the rail. Rails always cut: there is no blend into or out of one.
    #[serde(default = "yes")]
    pub cut: bool,
}

fn yes() -> bool {
    true
}

impl CameraRail {
    pub fn spline(&self) -> Result<Spline, NarrativeError> {
        let kind = match self.kind {
            RailKind::Through => SplineKind::CatmullRomCentripetal,
            RailKind::Bezier => SplineKind::Bezier,
        };
        let points = self
            .points
            .iter()
            .map(|p| Vec3::new(p[0], p[1], p[2]))
            .collect();
        Spline::new(kind, points).map_err(|e| NarrativeError::Invalid(format!("rail: {e:?}")))
    }

    pub(crate) fn validate(&self, i: usize, length_s: f64) -> Result<(), NarrativeError> {
        let finite = self.start_s.is_finite()
            && self.end_s.is_finite()
            && self.fov_deg.is_finite()
            && self
                .points
                .iter()
                .chain(self.look_at.iter())
                .flatten()
                .all(|v| v.is_finite());
        if !finite
            || self.start_s < 0.0
            || self.end_s <= self.start_s
            || self.end_s > length_s
            || !(1.0..=170.0).contains(&self.fov_deg)
        {
            return Err(NarrativeError::Invalid(format!("rail {i}")));
        }
        self.spline().map(|_| ())
    }

    /// Whether the rail drives the camera at `t`.
    pub fn active(&self, t: f64) -> bool {
        self.start_s <= t && t < self.end_s
    }

    /// The camera at `t` on `spline` (this rail's curve).
    pub fn camera(&self, spline: &Spline, t: f64) -> CinematicCamera {
        let a = ((t - self.start_s) / (self.end_s - self.start_s)).clamp(0.0, 1.0) as f32;
        let u = spline.t_at_distance(spline.length() * a);
        let position = spline.sample(u);
        let look_at = match self.look_at {
            Some(p) => Vec3::new(p[0], p[1], p[2]),
            None => position + spline.tangent(u),
        };
        CinematicCamera {
            position,
            look_at,
            fov_deg: self.fov_deg,
            cut: false,
        }
    }
}

/// What a sequence tells the game, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum SequenceEvent {
    AnimParam {
        actor: QuestKey,
        param: QuestKey,
        value: f32,
    },
    Sound {
        actor: Option<QuestKey>,
        sound: SoundEventId,
    },
    Music(QuestKey),
    /// A subtitle comes up, for the time it has left.
    Subtitle(SubtitleLine),
    SubtitleCleared,
    Effect(QuestEffect),
    /// The sequence reached its end, or a skip passed its last checkpoint.
    Ended,
}

/// What the tracks have set so far: the state a skip must land on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SequenceState {
    /// The last value of each `(actor, parameter)`.
    pub anim: BTreeMap<(QuestKey, QuestKey), f32>,
    pub music: Option<QuestKey>,
    /// The subtitle up, as `(track, key)`.
    pub subtitle: Option<(u32, u32)>,
}

/// Fires keys over a window of a sequence's tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Window {
    Play,
    Skip,
}

/// Every key with `from < t <= to`, in time, track then key order.
pub(crate) fn fire(
    tracks: &[Track],
    from: f64,
    to: f64,
    window: Window,
    state: &mut SequenceState,
    scratch: &mut Vec<(f64, u32, u32)>,
    out: &mut Vec<SequenceEvent>,
) {
    scratch.clear();
    for (ti, track) in tracks.iter().enumerate() {
        let n = track.key_count();
        let first = (0..n).position(|k| track.time(k) > from).unwrap_or(n);
        for k in first..n {
            let t = track.time(k);
            if t > to {
                break;
            }
            scratch.push((t, ti as u32, k as u32));
        }
    }
    scratch.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let music_before = state.music;
    let mut touched: Vec<(QuestKey, QuestKey)> = Vec::new();
    for &(_, ti, k) in scratch.iter() {
        match &tracks[ti as usize] {
            Track::Animation { actor, keys } => {
                let key = keys[k as usize];
                state.anim.insert((*actor, key.param), key.value);
                match window {
                    Window::Play => out.push(SequenceEvent::AnimParam {
                        actor: *actor,
                        param: key.param,
                        value: key.value,
                    }),
                    Window::Skip => touched.push((*actor, key.param)),
                }
            }
            Track::Sound { actor, keys } => {
                if window == Window::Play {
                    out.push(SequenceEvent::Sound {
                        actor: *actor,
                        sound: keys[k as usize].sound,
                    });
                }
            }
            Track::Music { keys } => {
                let s = keys[k as usize].state;
                state.music = Some(s);
                if window == Window::Play {
                    out.push(SequenceEvent::Music(s));
                }
            }
            Track::Events { keys } => out.push(SequenceEvent::Effect(keys[k as usize].effect)),
            Track::Subtitles { .. } => {}
        }
    }
    if window == Window::Skip {
        touched.sort_unstable();
        touched.dedup();
        for (actor, param) in touched {
            out.push(SequenceEvent::AnimParam {
                actor,
                param,
                value: state.anim[&(actor, param)],
            });
        }
        if state.music != music_before
            && let Some(s) = state.music
        {
            out.push(SequenceEvent::Music(s));
        }
    }
    let up = subtitle_at(tracks, to);
    if up != state.subtitle {
        state.subtitle = up;
        out.push(match up {
            Some((ti, k)) => {
                let Track::Subtitles { keys } = &tracks[ti as usize] else {
                    unreachable!("subtitle_at only names subtitle tracks")
                };
                let key = keys[k as usize];
                SequenceEvent::Subtitle(SubtitleLine {
                    line: key.line,
                    speaker: key.speaker,
                    entity: None,
                    text: key.text,
                    duration_s: (key.t + f64::from(key.duration_s) - to) as f32,
                    bark: false,
                })
            }
            None => SequenceEvent::SubtitleCleared,
        });
    }
}

/// The subtitle up at `t`: the latest-starting key still showing, the later track on a tie.
fn subtitle_at(tracks: &[Track], t: f64) -> Option<(u32, u32)> {
    let mut best: Option<(f64, u32, u32)> = None;
    for (ti, track) in tracks.iter().enumerate() {
        let Track::Subtitles { keys } = track else {
            continue;
        };
        for (k, key) in keys.iter().enumerate() {
            let showing = key.t <= t && t < key.t + f64::from(key.duration_s);
            if showing && best.is_none_or(|b| key.t >= b.0) {
                best = Some((key.t, ti as u32, k as u32));
            }
        }
    }
    best.map(|(_, ti, k)| (ti, k))
}
