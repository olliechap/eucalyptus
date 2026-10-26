//! The mission journal in the game's saves (NARR-03): a [`SaveParticipant`] that writes the
//! [`MissionJournal`] resource as its versioned blob and reads it back against the graph of the
//! mission the blob names, and the checkpoint save a quest checkpoint asks for.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::World;
use euc_gameplay::{SaveError, SaveKind, SaveParticipant, Saves};

use crate::quest::{LoadKind, MissionId, MissionJournal, QuestEffect, QuestGraph, JOURNAL_VERSION};

/// The journal's key in a save file.
pub const JOURNAL_SAVE_KEY: &str = "narrative.journal";

/// Finds a mission's graph by its id.
pub type GraphResolver = dyn Fn(MissionId) -> Option<Arc<QuestGraph>> + Send + Sync;

/// How the last loaded journal came back, kept as a resource after a load. The load's effects
/// are sent as [`QuestEffect`] events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalLoaded {
    Loaded(LoadKind),
    /// The save's mission is not in the game any more, so its journal was dropped.
    MissionGone(MissionId),
}

impl euc_ecs::Resource for JournalLoaded {}

/// Saves the [`MissionJournal`] resource, and loads it against the graph of whichever mission
/// the save names.
pub struct JournalSaves {
    resolve: Box<GraphResolver>,
}

impl JournalSaves {
    pub fn new(
        resolve: impl Fn(MissionId) -> Option<Arc<QuestGraph>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            resolve: Box::new(resolve),
        }
    }

    /// Resolves missions from a fixed set of graphs.
    pub fn from_graphs(graphs: impl IntoIterator<Item = Arc<QuestGraph>>) -> Self {
        let graphs: BTreeMap<MissionId, Arc<QuestGraph>> =
            graphs.into_iter().map(|g| (g.mission(), g)).collect();
        Self::new(move |id| graphs.get(&id).cloned())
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

    /// Replaces the journal resource with the saved one. An empty blob (a save made with no
    /// mission under way) leaves no journal. A mission whose data changed since the save loads
    /// patched or from a fallback rather than failing, and one the game no longer has is
    /// dropped; [`JournalLoaded`] says which.
    fn load(&self, world: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError> {
        if version > u32::from(JOURNAL_VERSION) {
            return Err(Self::error(format!(
                "journal version {version} is newer than {JOURNAL_VERSION}"
            )));
        }
        if data.is_empty() {
            world.remove_resource::<MissionJournal>();
            world.remove_resource::<JournalLoaded>();
            return Ok(());
        }
        let mission =
            MissionJournal::saved_mission(data).map_err(|e| Self::error(e.to_string()))?;
        let Some(graph) = (self.resolve)(mission) else {
            world.remove_resource::<MissionJournal>();
            world.insert_resource(JournalLoaded::MissionGone(mission));
            return Ok(());
        };
        let mut load = MissionJournal::from_save_bytes(&graph, data)
            .map_err(|e| Self::error(e.to_string()))?;
        // A fallback replays nodes whose effects the rest of this save already holds; only what
        // is safe twice goes out again. A patch's effects are new nodes latching for the first
        // time, so they all go.
        if matches!(load.kind, LoadKind::FromCheckpoint(_) | LoadKind::FromStart) {
            load.effects.retain(QuestEffect::is_idempotent);
        }
        world.insert_resource(load.journal);
        world.insert_resource(JournalLoaded::Loaded(load.kind));
        for effect in load.effects {
            world.send_event(effect);
        }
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
