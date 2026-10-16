//! Troy's animation states mapped to the clips of his model, as data in
//! `content/meshes/troy/clips.ron`. The stand-in model and the mapping are in `docs/decisions.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The mapping the game ships.
pub const TROY_CLIPS_RON: &str = include_str!("../content/meshes/troy/clips.ron");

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

    #[test]
    fn a_map_missing_a_state_is_refused() {
        let text = r#"(rig: "x.glb", joints: 1, states: { "idle": Clip("Idle") })"#;
        assert!(ClipMap::from_ron(text).unwrap_err().contains("no state"));
    }
}
