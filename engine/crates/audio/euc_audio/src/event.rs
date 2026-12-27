//! Sound events and banks: the authored data gameplay posts by name.

use serde::{Deserialize, Serialize};

use crate::AudioError;

/// The bank format this build reads.
/// 2 added [`ContainerNode::Blend`]; a bank of version 1 loads as it did.
pub const BANK_VERSION: u16 = 2;

pub use euc_audio_types::{ParamId, SoundEventId, SwitchId};

/// How much a voice matters when voices compete.
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, Serialize, Deserialize,
)]
pub enum VoicePriority {
    Low,
    #[default]
    Normal,
    High,
    /// Competitive cues. Reserved slots come with the competitive mix in phase 3.
    Threat,
    /// Always real: UI and the local player's own sounds.
    Critical,
}

impl VoicePriority {
    /// Weight in the audibility score.
    pub fn weight(self) -> f32 {
        match self {
            VoicePriority::Low => 0.25,
            VoicePriority::Normal => 1.0,
            VoicePriority::High => 4.0,
            VoicePriority::Threat => 16.0,
            VoicePriority::Critical => f32::INFINITY,
        }
    }
}

/// How an event is placed.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum SpatialMode {
    /// Not positioned: straight to the front pair.
    TwoD,
    /// Positioned on its emitter. `spread_deg` widens the image (360 is everywhere).
    ThreeD { spread_deg: f32 },
}

impl Default for SpatialMode {
    fn default() -> Self {
        SpatialMode::ThreeD { spread_deg: 0.0 }
    }
}

/// How gain falls with distance.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum AttenuationShape {
    /// `min / distance` raised to `rolloff`. The usual physical falloff is `rolloff: 1.0`.
    Inverse { rolloff: f32 },
    /// Straight line from 1 at `min_m` to 0 at `max_m`.
    Linear,
    /// `(distance_m, gain)` points, sorted by distance. Linear between points.
    Custom(Vec<[f32; 2]>),
}

/// An authored attenuation curve.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AttenuationCurve {
    /// Full gain inside this distance.
    pub min_m: f32,
    /// Silent beyond this distance.
    pub max_m: f32,
    pub shape: AttenuationShape,
    /// Darkens distant sounds with a low-pass, as air does.
    pub air_absorption: bool,
}

impl Default for AttenuationCurve {
    fn default() -> Self {
        Self {
            min_m: 1.0,
            max_m: 100.0,
            shape: AttenuationShape::Inverse { rolloff: 1.0 },
            air_absorption: true,
        }
    }
}

impl AttenuationCurve {
    /// Gain at `distance_m`, in `0..=1`.
    pub fn gain(&self, distance_m: f32) -> f32 {
        let d = if distance_m.is_finite() {
            distance_m.max(0.0)
        } else {
            return 0.0;
        };
        let min = self.min_m.max(0.0);
        let max = self.max_m.max(min);
        if d >= max && max > 0.0 {
            return 0.0;
        }
        let g = match &self.shape {
            AttenuationShape::Inverse { rolloff } => {
                if d <= min || min <= 0.0 {
                    1.0
                } else {
                    (min / d).powf(rolloff.max(0.0))
                }
            }
            AttenuationShape::Linear => {
                if d <= min {
                    1.0
                } else if max <= min {
                    0.0
                } else {
                    1.0 - (d - min) / (max - min)
                }
            }
            AttenuationShape::Custom(points) => piecewise(points, d, 1.0),
        };
        if g.is_finite() {
            g.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Low-pass cutoff from air absorption at `distance_m`, or `None` when off.
    pub fn air_cutoff_hz(&self, distance_m: f32) -> Option<f32> {
        if !self.air_absorption {
            return None;
        }
        let span = (self.max_m - self.min_m).max(1.0);
        let t = ((distance_m - self.min_m) / span).clamp(0.0, 1.0);
        Some(20_000.0 * (1.0 - t) + 3_000.0 * t)
    }
}

/// Linear interpolation over sorted `(x, y)` points; flat past the ends.
pub(crate) fn piecewise(points: &[[f32; 2]], x: f32, empty: f32) -> f32 {
    let Some(first) = points.first() else {
        return empty;
    };
    if x <= first[0] {
        return first[1];
    }
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if x <= b[0] {
            let span = b[0] - a[0];
            if span <= 0.0 {
                return b[1];
            }
            return a[1] + (b[1] - a[1]) * (x - a[0]) / span;
        }
    }
    points[points.len() - 1][1]
}

/// A directional emitter: full gain inside `inner_deg`, `outer_gain` outside `outer_deg`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct SoundCone {
    pub inner_deg: f32,
    pub outer_deg: f32,
    pub outer_gain: f32,
}

impl SoundCone {
    /// Gain for a listener `angle_deg` off the emitter's forward axis.
    pub fn gain(&self, angle_deg: f32) -> f32 {
        let inner = self.inner_deg.max(0.0) * 0.5;
        let outer = self.outer_deg.max(self.inner_deg).max(0.0) * 0.5;
        let a = angle_deg.abs();
        let outer_gain = self.outer_gain.clamp(0.0, 1.0);
        if a <= inner {
            1.0
        } else if a >= outer || outer <= inner {
            outer_gain
        } else {
            1.0 + (outer_gain - 1.0) * (a - inner) / (outer - inner)
        }
    }
}

/// The tree an event plays from.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ContainerNode {
    /// One piece of media from the bank.
    Sample {
        media: String,
        #[serde(default)]
        volume_db: f32,
        #[serde(default)]
        pitch_semitones: f32,
        #[serde(default)]
        looping: bool,
    },
    /// One child at random, with optional jitter. `avoid_repeat` never picks the last one twice.
    Random {
        children: Vec<ContainerNode>,
        #[serde(default)]
        avoid_repeat: bool,
        #[serde(default)]
        volume_jitter_db: f32,
        #[serde(default)]
        pitch_jitter_semitones: f32,
    },
    /// The next child each time the event is posted, wrapping round.
    Sequence { children: Vec<ContainerNode> },
    /// Every child at once.
    Layer { children: Vec<ContainerNode> },
    /// The child for the emitter's (or the global) value of a switch group.
    Switch {
        group: String,
        cases: Vec<(String, ContainerNode)>,
        #[serde(default)]
        default: Option<Box<ContainerNode>>,
    },
    /// Every child at once, each at its place on a parameter: heard are the two on either side of
    /// the parameter's value, at equal power, and beyond the ends the first or the last alone. An
    /// engine is loops recorded at rising rpm. Blends nest: load over rpm.
    ///
    /// Equal power suits loops that are not copies of each other; two that are in step rise by up
    /// to 3 dB half way. A child that is not heard keeps its time and takes no real voice.
    Blend {
        param: String,
        /// `(place, child)`, the places rising.
        children: Vec<(f32, ContainerNode)>,
        /// Also pitches each child by the parameter over its place, from half to twice.
        #[serde(default)]
        follow_pitch: bool,
    },
}

impl ContainerNode {
    /// What is wrong with the blends under this node. `declared` are the event's parameters, and
    /// `followed` those that a blend above already follows in pitch.
    fn check(&self, declared: &[ParamDesc], followed: &mut Vec<String>) -> Result<(), String> {
        match self {
            Self::Sample { .. } => Ok(()),
            Self::Random { children, .. }
            | Self::Sequence { children }
            | Self::Layer { children } => children
                .iter()
                .try_for_each(|c| c.check(declared, followed)),
            Self::Switch { cases, default, .. } => cases
                .iter()
                .map(|(_, c)| c)
                .chain(default.as_deref())
                .try_for_each(|c| c.check(declared, followed)),
            Self::Blend {
                param,
                children,
                follow_pitch,
            } => {
                let places = || children.iter().map(|(at, _)| *at);
                let problem = if children.is_empty() {
                    "has no children"
                } else if !declared.iter().any(|p| p.name == *param) {
                    "goes by a parameter the event does not declare"
                } else if !declared.iter().all(|p| p.default.is_finite()) {
                    "needs parameters whose defaults are finite"
                } else if !places().all(f32::is_finite)
                    || !places().zip(places().skip(1)).all(|(a, b)| a < b)
                {
                    "needs places that are finite and rise"
                } else if *follow_pitch && !places().all(|at| at > 0.0) {
                    "needs places over 0 to follow in pitch"
                } else if *follow_pitch && followed.contains(param) {
                    "follows a parameter in pitch that a blend above follows"
                } else {
                    ""
                };
                if !problem.is_empty() {
                    return Err(format!("the blend by {param} {problem}"));
                }
                if *follow_pitch {
                    followed.push(param.clone());
                }
                let checked = children
                    .iter()
                    .try_for_each(|(_, c)| c.check(declared, followed));
                if *follow_pitch {
                    followed.pop();
                }
                checked
            }
        }
    }
}

/// A parameter an event reads, with its range and smoothing.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ParamDesc {
    pub name: String,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub default: f32,
    /// Time a new value takes to arrive when the poster gives none, in ms.
    #[serde(default)]
    pub interp_ms: u16,
}

fn one() -> f32 {
    1.0
}

/// What a parameter drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ParamTarget {
    /// Added to the volume, in dB.
    VolumeDb,
    /// Added to the pitch, in semitones.
    PitchSemitones,
    /// A low-pass cutoff in Hz. The lowest cutoff wins.
    LowpassHz,
}

/// A parameter mapped through a curve onto a target. This is how game values such as height
/// drive volumes and filters.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ParamBinding {
    pub param: String,
    pub target: ParamTarget,
    /// `(param value, target value)` points, sorted by param value.
    pub curve: Vec<[f32; 2]>,
}

impl ParamBinding {
    pub fn eval(&self, value: f32) -> f32 {
        piecewise(&self.curve, value, 0.0)
    }
}

/// What to do when a new instance would go over a limit.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum StealPolicy {
    /// Stop the oldest instance.
    #[default]
    Oldest,
    /// Stop the quietest instance.
    Quietest,
    /// Refuse the new instance.
    Refuse,
}

/// Instance limits, applied when an event is posted, before voices compete.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceLimits {
    /// Live instances of this event. 0 is no limit.
    pub max_instances: u16,
    /// Live instances of this event on one emitter. 0 is no limit.
    pub per_emitter: u16,
    pub steal: StealPolicy,
    /// A post within this many ms of the last one is dropped.
    pub cooldown_ms: u16,
}

/// An authored event (`.msnd` RON): what plays, how it moves through space, and its limits.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct SoundEvent {
    pub name: String,
    pub root: ContainerNode,
    #[serde(default)]
    pub params: Vec<ParamDesc>,
    #[serde(default)]
    pub bindings: Vec<ParamBinding>,
    #[serde(default)]
    pub limits: InstanceLimits,
    /// Bus name, such as `sfx` or `ambience`.
    #[serde(default = "sfx")]
    pub bus: String,
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub attenuation: AttenuationCurve,
    #[serde(default)]
    pub priority: VoicePriority,
    #[serde(default)]
    pub spatial: SpatialMode,
    /// Doppler amount. 0 is off, 1 is physical.
    #[serde(default)]
    pub doppler: f32,
    #[serde(default)]
    pub cone: Option<SoundCone>,
    /// Caption key and importance.
    #[serde(default)]
    pub caption: Option<(String, u8)>,
}

fn sfx() -> String {
    "sfx".to_string()
}

impl SoundEvent {
    /// The id gameplay posts.
    pub fn id(&self) -> SoundEventId {
        SoundEventId::from_name(&self.name)
    }

    /// What is wrong with the event's blends.
    pub(crate) fn check(&self) -> Result<(), String> {
        self.root.check(&self.params, &mut Vec::new())
    }

    /// A 2D one-shot of one media item on `bus`.
    pub fn simple(name: &str, media: &str, bus: &str) -> Self {
        Self {
            name: name.to_string(),
            root: ContainerNode::Sample {
                media: media.to_string(),
                volume_db: 0.0,
                pitch_semitones: 0.0,
                looping: false,
            },
            params: Vec::new(),
            bindings: Vec::new(),
            limits: InstanceLimits::default(),
            bus: bus.to_string(),
            volume_db: 0.0,
            attenuation: AttenuationCurve::default(),
            priority: VoicePriority::Normal,
            spatial: SpatialMode::TwoD,
            doppler: 0.0,
            cone: None,
            caption: None,
        }
    }
}

/// A set of events, loaded together. Media are named here and loaded by the game as PCM.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct SoundBank {
    pub version: u16,
    pub name: String,
    #[serde(default)]
    pub events: Vec<SoundEvent>,
}

impl SoundBank {
    pub fn from_ron(text: &str) -> Result<Self, AudioError> {
        let bank: Self = euc_reflect::from_ron(text)
            .map_err(|err| AudioError::BankLoad("?".into(), err.to_string()))?;
        if bank.version > BANK_VERSION {
            return Err(AudioError::BankLoad(
                bank.name.clone(),
                format!(
                    "bank version {} is newer than this build reads",
                    bank.version
                ),
            ));
        }
        Ok(bank)
    }

    /// Every media name the bank's events play, sorted.
    pub fn media(&self) -> std::collections::BTreeSet<String> {
        fn walk(node: &ContainerNode, out: &mut std::collections::BTreeSet<String>) {
            match node {
                ContainerNode::Sample { media, .. } => {
                    out.insert(media.clone());
                }
                ContainerNode::Random { children, .. }
                | ContainerNode::Sequence { children }
                | ContainerNode::Layer { children } => {
                    for child in children {
                        walk(child, out);
                    }
                }
                ContainerNode::Switch { cases, default, .. } => {
                    for (_, child) in cases {
                        walk(child, out);
                    }
                    if let Some(child) = default {
                        walk(child, out);
                    }
                }
                ContainerNode::Blend { children, .. } => {
                    for (_, child) in children {
                        walk(child, out);
                    }
                }
            }
        }
        let mut out = std::collections::BTreeSet::new();
        for event in &self.events {
            walk(&event.root, &mut out);
        }
        out
    }

    pub fn to_ron(&self) -> Result<String, AudioError> {
        euc_reflect::to_ron(self)
            .map_err(|err| AudioError::BankLoad(self.name.clone(), err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attenuation_curves() {
        let inverse = AttenuationCurve {
            min_m: 2.0,
            max_m: 50.0,
            shape: AttenuationShape::Inverse { rolloff: 1.0 },
            air_absorption: true,
        };
        assert_eq!(inverse.gain(1.0), 1.0);
        assert!((inverse.gain(4.0) - 0.5).abs() < 1e-6);
        assert!((inverse.gain(8.0) - 0.25).abs() < 1e-6);
        assert_eq!(inverse.gain(60.0), 0.0);
        assert_eq!(inverse.gain(f32::NAN), 0.0);
        let linear = AttenuationCurve {
            shape: AttenuationShape::Linear,
            min_m: 0.0,
            max_m: 10.0,
            air_absorption: false,
        };
        assert!((linear.gain(5.0) - 0.5).abs() < 1e-6);
        assert_eq!(linear.air_cutoff_hz(5.0), None);
        let custom = AttenuationCurve {
            shape: AttenuationShape::Custom(vec![[0.0, 1.0], [10.0, 0.8], [20.0, 0.0]]),
            max_m: 30.0,
            ..linear.clone()
        };
        assert!((custom.gain(15.0) - 0.4).abs() < 1e-6);
        assert!(inverse.air_cutoff_hz(40.0).unwrap() < inverse.air_cutoff_hz(3.0).unwrap());
        let cone = SoundCone {
            inner_deg: 60.0,
            outer_deg: 180.0,
            outer_gain: 0.2,
        };
        assert_eq!(cone.gain(10.0), 1.0);
        assert_eq!(cone.gain(120.0), 0.2);
        assert!((cone.gain(60.0) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn bank_round_trips() {
        let mut call = SoundEvent::simple("call", "call_a", "dialogue");
        call.root = ContainerNode::Random {
            children: vec![
                ContainerNode::Sample {
                    media: "call_a".into(),
                    volume_db: 0.0,
                    pitch_semitones: 0.0,
                    looping: false,
                },
                ContainerNode::Sample {
                    media: "call_b".into(),
                    volume_db: -2.0,
                    pitch_semitones: 1.0,
                    looping: false,
                },
            ],
            avoid_repeat: true,
            volume_jitter_db: 1.0,
            pitch_jitter_semitones: 0.5,
        };
        let bank = SoundBank {
            version: BANK_VERSION,
            name: "test".into(),
            events: vec![call],
        };
        let text = bank.to_ron().unwrap();
        assert_eq!(SoundBank::from_ron(&text).unwrap(), bank);
        assert!(SoundBank::from_ron("(version: 9, name: \"x\")").is_err());
        assert_eq!(
            SoundEventId::from_name("call"),
            bank.events[0].id(),
            "ids hash the name"
        );
    }
}
