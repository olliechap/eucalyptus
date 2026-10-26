//! The mission journal in the game's saves (NARR-03): a [`SaveParticipant`] that writes the
//! [`MissionJournal`] resource as its versioned blob and reads it back against the mission's
//! graph, and the checkpoint save a quest checkpoint asks for.

use std::sync::Arc;

use euc_ecs::World;
use euc_gameplay::{SaveError, SaveKind, SaveParticipant, Saves};

use crate::quest::{MissionJournal, QuestEffect, QuestGraph, JOURNAL_VERSION};

/// The journal's key in a save file.
pub const JOURNAL_SAVE_KEY: &str = "narrative.journal";

/// Saves the [`MissionJournal`] resource of the mission playing `graph`.
pub struct JournalSaves {
    pub graph: Arc<QuestGraph>,
}

impl JournalSaves {
    pub fn new(graph: Arc<QuestGraph>) -> Self {
        Self { graph }
    }

    fn error(message: impl Into<String>) -> SaveError {
        SaveError::Participant {
            key: JOURNAL_SAVE_KEY.into(),
            message: message.into(),
        }
    }
}

impl SaveParticipant for JournalSaves {
    fn key(&self) -> String {
        JOURNAL_SAVE_KEY.into()
    }

    fn version(&self) -> u32 {
        u32::from(JOURNAL_VERSION)
    }

    /// No journal saves as an empty blob.
    fn save(&self, world: &World) -> Result<Vec<u8>, SaveError> {
        Ok(world
            .resource::<MissionJournal>()
            .map(MissionJournal::to_save_bytes)
            .unwrap_or_default())
    }

    /// Replaces the journal resource. An empty blob (a save made before the mission) puts back
    /// a journal that has not started, keeping the live one's seed.
    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError> {
        if version > u32::from(JOURNAL_VERSION) {
            return Err(Self::error(format!(
                "journal version {version} is newer than {JOURNAL_VERSION}"
            )));
        }
        if data.is_empty() {
            let seed = world.resource::<MissionJournal>().map_or(0, |j| j.seed);
            world.insert_resource(MissionJournal::new(&self.graph, seed));
            return Ok(());
        }
        let journal = MissionJournal::from_save_bytes(&self.graph, data)
            .map_err(|e| Self::error(e.to_string()))?;
        world.insert_resource(journal);
        Ok(())
    }
}

/// Asks for a checkpoint save when `effects` reached a quest checkpoint and the game saves at
/// checkpoints. Returns whether it asked.
pub fn request_checkpoint_save(world: &mut World, effects: &[QuestEffect]) -> bool {
    if !effects
        .iter()
        .any(|e| matches!(e, QuestEffect::Checkpoint(_)))
    {
        return false;
    }
    let Some(saves) = world.resource_mut::<Saves>() else {
        return false;
    };
    if !saves.checkpoint_saves {
        return false;
    }
    let slot = saves.checkpoint_slot.clone();
    saves.request_save(&slot, SaveKind::Checkpoint);
    true
}
