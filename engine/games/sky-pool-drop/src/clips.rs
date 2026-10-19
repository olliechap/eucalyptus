//! What the crowd plays: their moods map to clips in `content/meshes/crowd/clips.ron`. Troy's
//! clips are named by his animation graph (`troy_anim`).

use serde::{Deserialize, Serialize};

use crate::crowd::Mood;

/// The crowd's mapping the game ships.
pub const CROWD_CLIPS_RON: &str = include_str!("../content/meshes/crowd/clips.ron");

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
        let map: Self = euc_reflect::from_ron(text).map_err(|e| e.to_string())?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn clip_names(path: &Path) -> Vec<String> {
        let bytes = std::fs::read(path).unwrap();
        let scene =
            euc_asset_pipeline::import_gltf_scene(&path.to_string_lossy(), &bytes, &mut |_| {
                Err(euc_asset_pipeline::AssetError::Gltf(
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
}
