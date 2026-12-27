//! `euc_audio_types`: the server-safe half of the audio module.
//!
//! Sound event, parameter, switch, music state and stinger ids, and the simulation-side [`GameplayLoudness`] event
//! that NPC hearing and server information rules read. No mixer, voices or device code lives
//! here, so gameplay, VFX, behaviour and dedicated servers name sounds without linking
//! `euc_audio` (README §7.1 rule 5). `euc_audio` re-exports every type.

use euc_ecs::{Component, Entity, Event};
use euc_math::WorldPos;
use serde::{Deserialize, Serialize};

const fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

const fn fold32(hash: u64) -> u32 {
    (hash ^ (hash >> 32)) as u32
}

/// Stable id of a sound event, hashed from its name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct SoundEventId(pub u64);

impl SoundEventId {
    pub const fn from_name(name: &str) -> Self {
        Self(fnv1a64(name.as_bytes()))
    }
}

/// Id of a parameter (RTPC), hashed from its name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct ParamId(pub u32);

impl ParamId {
    pub const fn from_name(name: &str) -> Self {
        Self(fold32(fnv1a64(name.as_bytes())))
    }
}

/// Id of a switch group or a switch value, hashed from its name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct SwitchId(pub u32);

impl SwitchId {
    pub const fn from_name(name: &str) -> Self {
        Self(fold32(fnv1a64(name.as_bytes())))
    }
}

/// Id of a music state ("calm", "battle"), hashed from its name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct MusicStateId(pub u32);

impl MusicStateId {
    pub const fn from_name(name: &str) -> Self {
        Self(fold32(fnv1a64(name.as_bytes())))
    }
}

/// Id of a stinger, a short one-off piece played over the music, hashed from its name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct StingerId(pub u32);

impl StingerId {
    pub const fn from_name(name: &str) -> Self {
        Self(fold32(fnv1a64(name.as_bytes())))
    }
}

/// One post of a sound event, for as long as it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventInstance(pub u64);

impl EventInstance {
    /// Returned when a post plays nothing.
    pub const NONE: Self = Self(0);

    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// An entity that emits sound: events posted on it follow its `WorldTransform`
/// (`euc_audio_world`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioEmitter {
    /// Size of the source; near a large source the image widens.
    pub size_m: f32,
}

impl Component for AudioEmitter {}

/// Where a crate that links no mixer sends its sounds. `euc_audio::AudioEngine` is one.
pub trait SoundSink {
    /// Posts an event on an emitter. [`EventInstance::NONE`] when it is unknown or refused.
    fn post(
        &mut self,
        event: SoundEventId,
        emitter: Entity,
        params: &[(ParamId, f32)],
    ) -> EventInstance;

    /// The same, rising from silence over `fade_in_ms`: a loop that begins in the middle.
    fn post_faded(
        &mut self,
        event: SoundEventId,
        emitter: Entity,
        params: &[(ParamId, f32)],
        fade_in_ms: u16,
    ) -> EventInstance;

    /// Sets a parameter of one instance, reaching `value` over `interp_ms`.
    fn set_param(&mut self, on: EventInstance, param: ParamId, value: f32, interp_ms: u16);

    /// Sets a switch of an emitter, which the next post reads.
    fn set_switch(&mut self, emitter: Entity, group: SwitchId, value: SwitchId);

    fn stop(&mut self, instance: EventInstance, fade_ms: u16);

    fn is_playing(&self, instance: EventInstance) -> bool;
}

/// What made a [`GameplayLoudness`] noise.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum LoudnessKind {
    Footstep,
    Gunshot,
    SuppressedShot,
    Explosion,
    Vehicle,
    Voice,
    Impact,
}

/// Simulation-side loudness, used by NPC hearing and server information rules.
///
/// Gameplay emits it on the fixed tick, independently of the mixer, so it is deterministic and
/// the same on a server as on a client. It is the one NPC-hearing output: behaviour builds its
/// stimulus from it, never from mixed audio.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GameplayLoudness {
    pub pos: WorldPos,
    /// How far away the noise can be heard, in metres.
    pub radius_m: f32,
    pub kind: LoudnessKind,
    /// The entity that made the noise, if any.
    pub source: Option<Entity>,
    /// The fixed tick it was emitted on.
    pub tick: u64,
}

impl Event for GameplayLoudness {}

impl GameplayLoudness {
    /// Whether a listener at `at` is inside the noise's radius.
    pub fn reaches(&self, at: WorldPos) -> bool {
        self.pos.distance(at) <= f64::from(self.radius_m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    #[test]
    fn ids_hash_their_names_as_before() {
        // FNV-1a 64 of "" is the offset basis; the 32-bit ids fold the halves together.
        assert_eq!(SoundEventId::from_name("").0, 0xcbf2_9ce4_8422_2325);
        assert_eq!(SoundEventId::from_name("a").0, 0xaf63_dc4c_8601_ec8c);
        assert_eq!(ParamId::from_name("a").0, 0xaf63_dc4c ^ 0x8601_ec8c);
        assert_eq!(SwitchId::from_name("a").0, ParamId::from_name("a").0);
        assert_eq!(MusicStateId::from_name("a").0, ParamId::from_name("a").0);
        assert_eq!(StingerId::from_name("a").0, ParamId::from_name("a").0);
        assert_ne!(
            SoundEventId::from_name("ui.click"),
            SoundEventId::from_name("ui.back")
        );
    }

    #[test]
    fn ids_round_trip_through_ron() {
        let event = SoundEventId::from_name("weapon.fire");
        let param = ParamId::from_name("speed");
        let switch = SwitchId::from_name("surface");
        let text = ron::to_string(&(event, param, switch)).unwrap();
        let back: (SoundEventId, ParamId, SwitchId) = ron::from_str(&text).unwrap();
        assert_eq!(back, (event, param, switch));
        let kind: LoudnessKind =
            ron::from_str(&ron::to_string(&LoudnessKind::Gunshot).unwrap()).unwrap();
        assert_eq!(kind, LoudnessKind::Gunshot);
    }

    #[test]
    fn loudness_reaches_listeners_inside_its_radius() {
        let noise = GameplayLoudness {
            pos: WorldPos(DVec3::new(10.0, 0.0, 0.0)),
            radius_m: 5.0,
            kind: LoudnessKind::Footstep,
            source: None,
            tick: 12,
        };
        assert!(noise.reaches(WorldPos(DVec3::new(14.0, 0.0, 0.0))));
        assert!(!noise.reaches(WorldPos(DVec3::new(16.0, 0.0, 0.0))));
    }
}
