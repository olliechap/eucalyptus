//! The mission runner (NARR-06): plays a mission headless with a bot that does whatever the
//! journal is waiting for. Each step it takes the armed node with the lowest id and raises the
//! event that latches it: the trigger volume, the prompt, enough of the item, the named event,
//! or the branch answer from its choice table (option 0 when the table has none). Tools and
//! tests use it to walk a mission end to end; the same mission, seed and choices give the same
//! steps and the same journal.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::quest::{
    CheckpointId, ChoiceId, MissionJournal, MissionState, NodeId, NodeState, Predicate,
    QuestEffect, QuestEvent, QuestGraph, QuestNodeKind,
};
use crate::NarrativeError;

/// One bot step: the event it raised and the effects that followed.
#[derive(Clone, Debug, PartialEq)]
pub struct BotStep {
    pub node: Option<NodeId>,
    pub event: QuestEvent,
    pub effects: Vec<QuestEffect>,
}

/// How a run stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd {
    Succeeded,
    Failed,
    /// The mission is active but nothing is armed: a gate behind a branch not taken.
    Stalled,
    /// The step budget ran out.
    OutOfSteps,
    /// A checkpoint the run was asked to stop at.
    Checkpoint(CheckpointId),
}

/// A mission played by the bot.
#[derive(Clone, Debug)]
pub struct MissionRunner {
    pub graph: Arc<QuestGraph>,
    pub journal: MissionJournal,
    /// Which option the bot answers each branch with.
    pub choices: BTreeMap<ChoiceId, u32>,
}

impl MissionRunner {
    pub fn new(graph: Arc<QuestGraph>, seed: u64, choices: BTreeMap<ChoiceId, u32>) -> Self {
        let journal = MissionJournal::new(&graph, seed);
        Self {
            graph,
            journal,
            choices,
        }
    }

    /// The node the bot acts on next and the event it raises, or `None` when it has nothing
    /// to do.
    pub fn next_event(&self) -> Option<(Option<NodeId>, QuestEvent)> {
        match self.journal.state {
            MissionState::Inactive => return Some((None, QuestEvent::Start)),
            MissionState::Active => {}
            _ => return None,
        }
        let (id, kind) = self
            .graph
            .nodes()
            .filter(|(id, _)| self.journal.node(&self.graph, *id) == Some(NodeState::Armed))
            .min_by_key(|(id, _)| *id)?;
        let event = match kind {
            QuestNodeKind::Objective { objective, on } => {
                let need = self.journal.objective(objective).map_or(1, |o| o.need);
                satisfy(on, u32::from(need))
            }
            QuestNodeKind::Trigger { on } => satisfy(on, 0),
            QuestNodeKind::Branch { choice } => QuestEvent::Chose {
                choice,
                option: self.choices.get(&choice).copied().unwrap_or(0),
            },
            // Only nodes that wait on an event are ever armed.
            _ => return None,
        };
        Some((Some(id), event))
    }

    /// Raises one event for the journal. `None` when the bot has nothing to do.
    pub fn step(&mut self) -> Result<Option<BotStep>, NarrativeError> {
        let Some((node, event)) = self.next_event() else {
            return Ok(None);
        };
        let mut effects = Vec::new();
        self.journal.apply_event(&self.graph, event, &mut effects)?;
        Ok(Some(BotStep {
            node,
            event,
            effects,
        }))
    }

    /// Steps until the mission ends, stalls, reaches `stop_at` (any checkpoint for `Some(None)`,
    /// a given one for `Some(Some(id))`), or `max_steps` run out. Every step is appended to
    /// `log`.
    pub fn run(
        &mut self,
        max_steps: usize,
        stop_at: Option<Option<CheckpointId>>,
        log: &mut Vec<BotStep>,
    ) -> Result<RunEnd, NarrativeError> {
        for _ in 0..max_steps {
            let Some(step) = self.step()? else {
                return Ok(self.end());
            };
            let reached = step.effects.iter().find_map(|e| match e {
                QuestEffect::Checkpoint(c) => Some(*c),
                _ => None,
            });
            log.push(step);
            if let (Some(c), Some(want)) = (reached, stop_at)
                && want.is_none_or(|w| w == c)
            {
                return Ok(RunEnd::Checkpoint(c));
            }
        }
        Ok(match self.end() {
            RunEnd::Stalled if self.next_event().is_some() => RunEnd::OutOfSteps,
            end => end,
        })
    }

    fn end(&self) -> RunEnd {
        match self.journal.state {
            MissionState::Succeeded => RunEnd::Succeeded,
            MissionState::Failed => RunEnd::Failed,
            _ => RunEnd::Stalled,
        }
    }

    /// Blake3 of the journal's save blob, as hex: equal runs give equal hashes.
    pub fn journal_hash(&self) -> String {
        blake3::hash(&self.journal.to_save_bytes())
            .to_hex()
            .to_string()
    }
}

/// The event that satisfies `on`, holding `count` of an item.
fn satisfy(on: Predicate, count: u32) -> QuestEvent {
    match on {
        Predicate::Overlap(k) => QuestEvent::Overlap(k),
        Predicate::Interact(k) => QuestEvent::Interact(k),
        Predicate::Item { item, at_least } => QuestEvent::Item {
            item,
            count: count.max(at_least),
        },
        Predicate::Clock(k) => QuestEvent::Clock(k),
        Predicate::Weather(k) => QuestEvent::Weather(k),
        Predicate::DialogueFinished(k) => QuestEvent::DialogueFinished(k),
        Predicate::Event(k) => QuestEvent::Event(k),
    }
}
