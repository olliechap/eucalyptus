//! Unlocks and best scores, saved through `mer_gameplay`'s saves.

use mer_ecs::{Resource, World};
use mer_gameplay::{SaveError, SaveParticipant};
use serde::{Deserialize, Serialize};

use crate::round::Round;

pub const PROGRESS_KEY: &str = "spd.progress";
pub const PROGRESS_VERSION: u32 = 1;
/// The save slot progress is written to.
pub const PROFILE_SLOT: &str = "profile";

/// What the player has unlocked and their best scores. A world resource.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub unlocked: [bool; 4],
    pub best: [Option<f32>; 4],
    pub landings: [u32; 4],
    /// Landed the night run.
    pub finished: bool,
    /// Tier one's prompts already learned: the ladder, the jump and the steer.
    #[serde(default)]
    pub taught: [bool; 3],
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            unlocked: [true, false, false, false],
            best: [None; 4],
            landings: [0; 4],
            finished: false,
            taught: [false; 3],
        }
    }
}

impl Resource for Progress {}

impl Progress {
    pub fn is_unlocked(&self, round: Round) -> bool {
        self.unlocked[round.index()]
    }

    pub fn unlock(&mut self, round: Round) {
        self.unlocked[round.index()] = true;
    }

    pub fn landed_once(&self, round: Round) -> bool {
        self.landings[round.index()] > 0
    }

    /// Records a landing. Returns true for a new best.
    pub fn record(&mut self, round: Round, score: f32) -> bool {
        let i = round.index();
        self.landings[i] += 1;
        let better = self.best[i].is_none_or(|b| score > b);
        if better {
            self.best[i] = Some(score);
        }
        better
    }
}

/// Saves the [`Progress`] resource under `spd.progress`.
pub struct ProgressSave;

impl SaveParticipant for ProgressSave {
    fn key(&self) -> String {
        PROGRESS_KEY.to_string()
    }

    fn version(&self) -> u32 {
        PROGRESS_VERSION
    }

    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError> {
        let progress = world.resource::<Progress>().cloned().unwrap_or_default();
        serde_json::to_vec(&progress).map_err(|e| SaveError::Corrupt(e.to_string()))
    }

    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError> {
        if version > PROGRESS_VERSION {
            return Err(SaveError::Corrupt(format!(
                "progress version {version} is newer than {PROGRESS_VERSION}"
            )));
        }
        let progress: Progress =
            serde_json::from_slice(data).map_err(|e| SaveError::Corrupt(e.to_string()))?;
        world.insert_resource(progress);
        Ok(())
    }
}
