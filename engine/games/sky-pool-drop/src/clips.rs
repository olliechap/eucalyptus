//! What Troy and the crowd play. Troy's animation states map to the clips of his model, as data
//! in `content/meshes/troy/clips.ron`; the crowd's moods map to clips in
//! `content/meshes/crowd/clips.ron`. The stand-in model and the mapping are in
//! `docs/decisions.md`.

use std::collections::BTreeMap;

use mer_gameplay::{CharacterMovement, MovementMode};
use serde::{Deserialize, Serialize};

use crate::crowd::Mood;
use crate::round::Phase;

/// The mapping the game ships.
pub const TROY_CLIPS_RON: &str = include_str!("../content/meshes/troy/clips.ron");

/// The crowd's mapping the game ships.
pub const CROWD_CLIPS_RON: &str = include_str!("../content/meshes/crowd/clips.ron");

/// Below this horizontal speed (m/s) Troy stands.
const STILL_M_S: f32 = 0.3;
/// Above this horizontal speed (m/s) Troy runs rather than walks.
const RUN_M_S: f32 = 2.6;
/// How long the jump's take-off plays before the fall loop (s).
const TAKE_OFF_S: f32 = 0.35;

/// Troy's animation state this tick, from the round's phase and his movement.
pub fn state_for(phase: Phase, movement: Option<&CharacterMovement>) -> &'static str {
    match phase {
        Phase::InCage | Phase::Riding => return "hoist.ride",
        Phase::Falling => return "fall",
        Phase::Slabbed { .. } => return "land.slab",
        Phase::Landed { .. } => return "land.water",
        Phase::Over => return "celebrate",
        Phase::Climbing | Phase::CameraBeat | Phase::Walking => {}
    }
    let Some(m) = movement else {
        return "idle";
    };
    let speed = (m.velocity.x * m.velocity.x + m.velocity.z * m.velocity.z).sqrt();
    match m.mode {
        MovementMode::Ladder | MovementMode::Climbing if m.hanging => "ladder.hang",
        MovementMode::Ladder | MovementMode::Climbing => "ladder.climb",
        MovementMode::Mantling => "ladder.top",
        MovementMode::Falling | MovementMode::External => {
            if m.velocity.y > 0.0 && m.mode_time < TAKE_OFF_S {
                "jump.start"
            } else {
                "fall"
            }
        }
        _ if m.crouched => {
            if speed > STILL_M_S {
                "crouch.walk"
            } else {
                "crouch.idle"
            }
        }
        MovementMode::Sprinting if speed > STILL_M_S => "sprint",
        _ if speed <= STILL_M_S => "idle",
        _ if speed < RUN_M_S => "walk",
        _ => "run",
    }
}

/// Whether a clip repeats. Troy's loops are named `*_Loop`; the crowd's moods all repeat.
pub fn loops(clip: &str) -> bool {
    clip.ends_with("_Loop")
}

/// The crowd's clips by mood. Each list is picked from by a person's index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrowdClipMap {
    pub idle: Vec<String>,
    pub night_idle: Vec<String>,
    pub walking: Vec<String>,
    pub watching: Vec<String>,
    pub cheering: Vec<String>,
    pub card: Vec<String>,
}

impl CrowdClipMap {
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let map: Self = mer_reflect::from_ron(text).map_err(|e| e.to_string())?;
        if map.lists().any(|l| l.is_empty()) {
            return Err("every crowd mood needs at least one clip".into());
        }
        Ok(map)
    }

    pub fn shipped() -> Result<Self, String> {
        Self::from_ron(CROWD_CLIPS_RON)
    }

    fn lists(&self) -> impl Iterator<Item = &Vec<String>> {
        [
            &self.idle,
            &self.night_idle,
            &self.walking,
            &self.watching,
            &self.cheering,
            &self.card,
        ]
        .into_iter()
    }

    /// Every clip the map names.
    pub fn clips(&self) -> impl Iterator<Item = &str> {
        self.lists().flatten().map(String::as_str)
    }

    /// The clip person `index` plays.
    pub fn clip(&self, mood: Mood, holding_card: bool, night: bool, index: usize) -> &str {
        let list = if holding_card {
            &self.card
        } else {
            match mood {
                Mood::Idle if night => &self.night_idle,
                Mood::Idle => &self.idle,
                Mood::Walking => &self.walking,
                Mood::Watching => &self.watching,
                Mood::Cheering => &self.cheering,
            }
        };
        &list[index % list.len()]
    }
}

/// Every state the game asks the mapping for.
pub const STATES: [&str; 15] = [
    "idle",
    "walk",
    "run",
    "sprint",
    "crouch.idle",
    "crouch.walk",
    "hoist.ride",
    "ladder.climb",
    "ladder.hang",
    "ladder.top",
    "jump.start",
    "fall",
    "land.water",
    "land.slab",
    "celebrate",
];

/// Where a state's pose comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipRef {
    /// A clip of the model, by name.
    Clip(String),
    /// Posed by code until the model has a clip for it.
    Procedural,
}

/// A model file and the clip each state plays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipMap {
    /// The model, relative to the mapping's folder.
    pub rig: String,
    pub joints: u32,
    pub states: BTreeMap<String, ClipRef>,
}

impl ClipMap {
    /// Parses a mapping and checks it names every state in [`STATES`].
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let map: Self = mer_reflect::from_ron(text).map_err(|e| e.to_string())?;
        if let Some(missing) = STATES.iter().find(|s| !map.states.contains_key(**s)) {
            return Err(format!("the clip map has no state {missing}"));
        }
        if let Some(extra) = map.states.keys().find(|k| !STATES.contains(&k.as_str())) {
            return Err(format!("the clip map has an unknown state {extra}"));
        }
        Ok(map)
    }

    /// The mapping the game ships.
    pub fn shipped() -> Result<Self, String> {
        Self::from_ron(TROY_CLIPS_RON)
    }

    /// The clip `state` plays, or `None` when code poses it.
    pub fn clip(&self, state: &str) -> Option<&str> {
        match self.states.get(state)? {
            ClipRef::Clip(name) => Some(name),
            ClipRef::Procedural => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_math::Vec3;
    use std::path::Path;

    #[test]
    fn the_shipped_map_names_clips_the_model_has() {
        let map = ClipMap::shipped().unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("content/meshes/troy");
        let path = dir.join(&map.rig);
        let bytes = std::fs::read(&path).unwrap();
        let scene =
            mer_asset_pipeline::import_gltf_scene(&path.to_string_lossy(), &bytes, &mut |_| {
                Err(mer_asset_pipeline::AssetError::Gltf(
                    "no external files".into(),
                ))
            })
            .unwrap();
        assert_eq!(scene.skins[0].joints.len() as u32, map.joints);
        for state in STATES {
            if let Some(clip) = map.clip(state) {
                assert!(
                    scene.animations.iter().any(|a| a.name == clip),
                    "{state} plays {clip}, which the model does not have"
                );
            }
        }
        assert_eq!(map.clip("fall"), Some("Jump_Loop"));
        assert_eq!(map.clip("ladder.climb"), None);
        assert_eq!(map.clip("ladder.hang"), None);
    }

    fn clip_names(path: &Path) -> Vec<String> {
        let bytes = std::fs::read(path).unwrap();
        let scene =
            mer_asset_pipeline::import_gltf_scene(&path.to_string_lossy(), &bytes, &mut |_| {
                Err(mer_asset_pipeline::AssetError::Gltf(
                    "no external files".into(),
                ))
            })
            .unwrap();
        scene.animations.iter().map(|a| a.name.clone()).collect()
    }

    #[test]
    fn every_crowd_model_has_the_crowd_clips() {
        let map = CrowdClipMap::shipped().unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("content/meshes/crowd");
        let mut models = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "glb") {
                models += 1;
                let names = clip_names(&path);
                for clip in map.clips() {
                    assert!(names.iter().any(|n| n == clip), "{path:?} has no {clip}");
                }
            }
        }
        assert_eq!(models, 8);
        assert_eq!(map.clip(Mood::Cheering, true, false, 4), "Cheer");
        assert_eq!(map.clip(Mood::Idle, false, true, 0), "Dance");
    }

    fn moving(mode: MovementMode, velocity: Vec3) -> CharacterMovement {
        let mut m = CharacterMovement::new(&mer_gameplay::MovementParams::default(), 0.0);
        m.mode = mode;
        m.velocity = velocity;
        m
    }

    #[test]
    fn troy_states_follow_the_phase_and_his_movement() {
        let walk = moving(MovementMode::Walking, Vec3::new(1.2, 0.0, 0.0));
        let run = moving(MovementMode::Walking, Vec3::new(4.5, 0.0, 0.0));
        let still = moving(MovementMode::Walking, Vec3::ZERO);
        let mut hang = moving(MovementMode::Ladder, Vec3::ZERO);
        hang.hanging = true;
        let mut crouch = walk.clone();
        crouch.crouched = true;
        let take_off = moving(MovementMode::Falling, Vec3::new(0.0, 3.0, 0.0));
        assert_eq!(state_for(Phase::Riding, Some(&run)), "hoist.ride");
        assert_eq!(state_for(Phase::Walking, Some(&still)), "idle");
        assert_eq!(state_for(Phase::Walking, Some(&walk)), "walk");
        assert_eq!(state_for(Phase::Walking, Some(&run)), "run");
        assert_eq!(state_for(Phase::Walking, Some(&crouch)), "crouch.walk");
        assert_eq!(state_for(Phase::Climbing, Some(&hang)), "ladder.hang");
        assert_eq!(state_for(Phase::Walking, Some(&take_off)), "jump.start");
        assert_eq!(state_for(Phase::Falling, Some(&still)), "fall");
        assert_eq!(state_for(Phase::Slabbed { left_s: 1.0 }, None), "land.slab");
        let map = ClipMap::shipped().unwrap();
        for state in STATES {
            assert!(map.states.contains_key(state));
        }
    }

    #[test]
    fn a_map_missing_a_state_is_refused() {
        let text = r#"(rig: "x.glb", joints: 1, states: { "idle": Clip("Idle") })"#;
        assert!(ClipMap::from_ron(text).unwrap_err().contains("no state"));
    }
}
