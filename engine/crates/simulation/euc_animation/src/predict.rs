//! Predicted animation (ANIM-20a): the logic state a predicted character's graph carries
//! from one tick to the next beyond its [`AnimNetState`], as plain data, and its grids.
//!
//! A predicted character's graph steps in the prediction step, not in `anim.evaluate`
//! ([`AnimExternalStep`]). Each predicted tick loads the stored state into the instance
//! ([`crate::AnimGraphInstance::load_predicted`]), steps the logic
//! ([`crate::AnimGraphInstance::advance_logic`]) and stores the result
//! ([`crate::AnimGraphInstance::predicted_state`]). Rollback restores the stored data, never
//! the instance (`reviews/p4m-b5-pr695-review-b.md` R12 to R14).
//!
//! Everything here is on a grid both sides share, so the store is lossless: phases on the
//! net state's unit grid, the fade, time in state and montage blends as whole ticks (`u16`,
//! saturating), and the tick's root motion on a 2^-14 m and 2^-16 rad grid
//! ([`NetRootDelta`]). An instance in predicted mode keeps itself on those grids after every
//! [`crate::AnimGraphInstance::advance_logic`], so storing and loading it changes nothing.
//!
//! The mirror that replicates this lives in gameplay (`NetAnimMotion`); [`AnimNetMotion::BITS`]
//! is the encoded size it is held to.

use euc_ecs::Component;
use serde::{Deserialize, Serialize};

use crate::clip::RootMotionDelta;
use crate::net::NET_MACHINES;

/// On an entity with an [`crate::AnimGraphInstance`]: something else (gameplay's prediction
/// step) advances the graph's logic. `anim.evaluate` only poses it, at Full, from its current
/// logic state, then runs foot IK, the previous pose and sockets as usual; it writes no
/// [`RootMotionDelta`] and sends no notifies for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnimExternalStep;

impl Component for AnimExternalStep {}

/// Most states a machine of a networked graph may have, and most transitions: the predicted
/// state carries a state or transition index in 8 bits.
pub const MAX_NET_STATES: usize = 256;
pub const MAX_NET_TRANSITIONS: usize = 256;

/// The root delta's translation grid, metres: 2^-14, so a tick's delta spans −2 to
/// 2 − 2^-14 m per axis in 16 bits.
pub const ROOT_TRANSLATION_STEP_M: f32 = 1.0 / 16384.0;
/// The root delta's yaw grid, radians: 2^-16, so a tick's turn spans −0.5 to 0.5 − 2^-16 rad.
pub const ROOT_YAW_STEP_RAD: f32 = 1.0 / 65536.0;

/// A machine's logic state that [`crate::AnimNetState`] does not carry. All zero, with no
/// previous state and no transition, when no crossfade is running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NetMachineMotion {
    /// The state fading out, when the fade is from a live state.
    pub previous: Option<u16>,
    /// That state's phase on the unit grid: it still advances, and gives root motion.
    pub previous_phase: u16,
    /// The transition the running fade began with, so its length is the graph's exact value.
    /// `None` exactly when no fade is running.
    pub transition: Option<u16>,
    /// The fade is out of a frozen pose (it interrupted another).
    pub from_frozen: bool,
    /// Ticks into the fade.
    pub fade_ticks: u16,
    /// Ticks in the current state.
    pub state_ticks: u16,
}

/// The slot's montage's blends. All zero with no montage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NetMontageMotion {
    /// Ticks since it started, for the blend in.
    pub blend_in_ticks: u16,
    /// The blend out's length once it has begun (at least 1), else 0.
    pub out_len_ticks: u16,
    /// Ticks into the blend out.
    pub out_ticks: u16,
    pub stopped: bool,
    pub from_frozen: bool,
}

/// A tick's root motion on its grid, in the character's frame: translation in steps of
/// [`ROOT_TRANSLATION_STEP_M`], yaw in steps of [`ROOT_YAW_STEP_RAD`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NetRootDelta {
    pub translation: [i16; 3],
    pub yaw: i16,
}

fn quantise(v: f32, scale: f32) -> (i16, bool) {
    if !v.is_finite() {
        return (0, true);
    }
    let r = (v * scale).round();
    if r < i16::MIN as f32 {
        (i16::MIN, true)
    } else if r > i16::MAX as f32 {
        (i16::MAX, true)
    } else {
        (r as i16, false)
    }
}

impl NetRootDelta {
    /// `delta` on the grid, and whether any part was out of range (or not finite) and clamped.
    pub fn quantise(delta: &RootMotionDelta) -> (Self, bool) {
        let mut clamped = false;
        let mut q = |v: f32, scale: f32| {
            let (q, c) = quantise(v, scale);
            clamped |= c;
            q
        };
        let t = delta.translation_m;
        let out = Self {
            translation: [
                q(t[0], 1.0 / ROOT_TRANSLATION_STEP_M),
                q(t[1], 1.0 / ROOT_TRANSLATION_STEP_M),
                q(t[2], 1.0 / ROOT_TRANSLATION_STEP_M),
            ],
            yaw: q(delta.yaw_rad, 1.0 / ROOT_YAW_STEP_RAD),
        };
        (out, clamped)
    }

    /// The delta it carries (exact: the grids are powers of two).
    pub fn delta(&self) -> RootMotionDelta {
        RootMotionDelta {
            translation_m: self.translation.map(|v| v as f32 * ROOT_TRANSLATION_STEP_M),
            yaw_rad: self.yaw as f32 * ROOT_YAW_STEP_RAD,
        }
    }
}

/// What a predicted instance carries between ticks beside its [`crate::AnimNetState`]
/// (`reviews/p4m-b5-pr695-review-b.md` R13), and the root delta its last tick made (R14).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AnimNetMotion {
    pub machines: [NetMachineMotion; NET_MACHINES],
    pub montage: NetMontageMotion,
    pub root: NetRootDelta,
}

impl AnimNetMotion {
    /// Bits a machine takes encoded: the fade's kind (none, from a live state, from a frozen
    /// pose) 2, the previous state 8, its phase 16, the transition 8, the fade's ticks 16 and
    /// the ticks in state 16.
    pub const MACHINE_BITS: u32 = 2 + 8 + 16 + 8 + 16 + 16;
    /// Bits the montage's blends take: three tick counts and two flags.
    pub const MONTAGE_BITS: u32 = 3 * 16 + 2;
    /// Bits the root delta takes.
    pub const ROOT_BITS: u32 = 4 * 16;
    /// The whole, encoded: at most 32 bytes (R13).
    pub const BITS: u32 =
        NET_MACHINES as u32 * Self::MACHINE_BITS + Self::MONTAGE_BITS + Self::ROOT_BITS;
}

const _: () = assert!(AnimNetMotion::BITS <= 32 * 8);

/// Seconds as whole ticks of `dt`, saturating at `u16::MAX`.
pub(crate) fn ticks(s: f32, dt: f32) -> u16 {
    if !dt.is_finite() || dt <= 0.0 {
        return 0;
    }
    let n = (s / dt).round();
    if n.is_nan() || n <= 0.0 {
        0
    } else if n >= u16::MAX as f32 {
        u16::MAX
    } else {
        n as u16
    }
}

/// `n` ticks of `dt`, in seconds.
pub(crate) fn seconds(n: u16, dt: f32) -> f32 {
    n as f32 * dt
}

/// Seconds put on the tick grid.
pub(crate) fn snap_ticks(s: f32, dt: f32) -> f32 {
    seconds(ticks(s, dt), dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_grid_is_lossless_and_clamps() {
        let d = RootMotionDelta {
            translation_m: [0.0123, -1.5, 1.99],
            yaw_rad: -0.3,
        };
        let (q, clamped) = NetRootDelta::quantise(&d);
        assert!(!clamped);
        let back = q.delta();
        assert_eq!(NetRootDelta::quantise(&back), (q, false));
        for i in 0..3 {
            assert!((back.translation_m[i] - d.translation_m[i]).abs() <= ROOT_TRANSLATION_STEP_M);
        }
        let (q, clamped) = NetRootDelta::quantise(&RootMotionDelta {
            translation_m: [2.5, -3.0, 0.0],
            yaw_rad: 0.0,
        });
        assert!(clamped);
        assert_eq!(q.translation[0], i16::MAX);
        assert_eq!(q.translation[1], i16::MIN);
        assert!(
            NetRootDelta::quantise(&RootMotionDelta {
                translation_m: [0.0; 3],
                yaw_rad: 0.6,
            })
            .1
        );
        assert!(
            NetRootDelta::quantise(&RootMotionDelta {
                translation_m: [f32::NAN, 0.0, 0.0],
                yaw_rad: 0.0,
            })
            .1
        );
        assert_eq!(NetRootDelta::default().delta(), RootMotionDelta::default());
    }

    #[test]
    fn ticks_round_trip_and_saturate() {
        let dt = 1.0 / 60.0;
        for n in [0u16, 1, 2, 7, 59, 600, 40_000, u16::MAX] {
            assert_eq!(ticks(seconds(n, dt), dt), n);
            assert_eq!(
                snap_ticks(seconds(n, dt), dt).to_bits(),
                seconds(n, dt).to_bits()
            );
        }
        assert_eq!(ticks(1e9, dt), u16::MAX);
        assert_eq!(ticks(-1.0, dt), 0);
        assert_eq!(ticks(f32::NAN, dt), 0);
        assert_eq!(ticks(1.0, 0.0), 0);
    }

    #[test]
    fn the_stored_data_fits_32_bytes() {
        assert_eq!(AnimNetMotion::BITS, 246);
        const { assert!(AnimNetMotion::BITS <= 32 * 8) };
    }
}
