//! The four rounds and the phases of a round, from the loop page.

use serde::{Deserialize, Serialize};

/// A round. Landing one unlocks the next; landing the night run finishes the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Round {
    TierOne,
    TierTwo,
    TierThree,
    NightRun,
}

/// Where a round's pieces are in the scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundSpec {
    /// Marker on the hoist landing the round rides to.
    pub landing_marker: &'static str,
    /// The checkpoint at the top of the round's ladder.
    pub checkpoint: u32,
    /// Marker where the bot jumps, above or toward the pool.
    pub jump_marker: &'static str,
    /// How near the jump marker, across, Troy is at the jump spot, where the camera opens to
    /// frame the pool and the slab.
    pub jump_zone_m: f64,
    /// The beam whose lattice the jump spot sits in, if any. The pool lies right under the
    /// jib, so there the jump camera keeps to one side of the beam's line to see past its truss.
    pub jump_lattice: Option<&'static str>,
    /// Height of the round's walk, where its wind is quoted.
    pub walk_height: f64,
    /// How far the trolley sits from where the scene puts it, along +x.
    pub trolley_offset_x: f64,
    /// Whether the tier-three camera beat plays at the top of the ladder.
    pub camera_beat: bool,
}

impl Round {
    pub const ALL: [Round; 4] = [
        Round::TierOne,
        Round::TierTwo,
        Round::TierThree,
        Round::NightRun,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(i: usize) -> Option<Round> {
        Self::ALL.get(i).copied()
    }

    pub fn next(self) -> Option<Round> {
        Self::from_index(self.index() + 1)
    }

    /// The name the menus show.
    pub fn title(self) -> &'static str {
        match self {
            Round::TierOne => "Tier one",
            Round::TierTwo => "Tier two",
            Round::TierThree => "Tier three",
            Round::NightRun => "Night run",
        }
    }

    pub fn is_night(self) -> bool {
        self == Round::NightRun
    }

    pub fn spec(self) -> RoundSpec {
        match self {
            Round::TierOne => RoundSpec {
                landing_marker: "landing.low",
                checkpoint: 1,
                jump_marker: "jump.tier1",
                jump_zone_m: 5.5,
                jump_lattice: None,
                walk_height: 140.8,
                trolley_offset_x: 0.0,
                camera_beat: false,
            },
            Round::TierTwo => RoundSpec {
                landing_marker: "landing.low",
                checkpoint: 2,
                jump_marker: "jump.tier2",
                // The core's roof is the run-up: the camera opens as Troy steps onto it.
                jump_zone_m: 5.0,
                jump_lattice: None,
                walk_height: 156.8,
                trolley_offset_x: 0.0,
                camera_beat: false,
            },
            Round::TierThree => RoundSpec {
                landing_marker: "landing.high",
                checkpoint: 3,
                jump_marker: "jump.tier3",
                jump_zone_m: 4.0,
                jump_lattice: Some("jib.top_chord"),
                walk_height: 171.0,
                trolley_offset_x: 0.0,
                camera_beat: true,
            },
            Round::NightRun => RoundSpec {
                landing_marker: "landing.high",
                checkpoint: 3,
                jump_marker: "jump.night",
                jump_zone_m: 4.0,
                jump_lattice: Some("jib.top_chord"),
                walk_height: 171.0,
                trolley_offset_x: 4.0,
                camera_beat: false,
            },
        }
    }
}

/// Where a round is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Phase {
    /// In the hoist cage at the crane's base, waiting for Interact.
    InCage,
    /// The hoist is climbing the mast.
    Riding,
    /// From the hoist landing up the ladder to the checkpoint.
    Climbing,
    /// The tier-three camera beat at the top of the ladder.
    CameraBeat,
    /// Past the checkpoint: on footing or a beam, choosing when to jump.
    Walking,
    /// The game's fall, steering for the water.
    Falling,
    /// Hit something hard: thud, dust, the fade, then back to the checkpoint.
    Slabbed { left_s: f32 },
    /// In the water: the score card and the crowd.
    Landed { left_s: f32 },
    /// The round is over; the next one waits in round select.
    Over,
}

impl Phase {
    /// Short name for logs and the view model.
    pub fn name(self) -> &'static str {
        match self {
            Phase::InCage => "in_cage",
            Phase::Riding => "riding",
            Phase::Climbing => "climbing",
            Phase::CameraBeat => "camera_beat",
            Phase::Walking => "walking",
            Phase::Falling => "falling",
            Phase::Slabbed { .. } => "slabbed",
            Phase::Landed { .. } => "landed",
            Phase::Over => "over",
        }
    }
}
