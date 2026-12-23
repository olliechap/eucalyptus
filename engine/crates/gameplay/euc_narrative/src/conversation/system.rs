//! Conversations in the world (NARR-09): the `narrative.dialogue` system ticks the game's
//! [`DialogueRunner`] with facts from the world and sends what it says as events, and the
//! answers, event nodes and finished conversations as [`QuestEvent`]s a mission waits on.

use std::sync::Arc;

use euc_ecs::{Entity, Event, Resource, SystemDesc, World};

use super::condition::{FactTable, WorldFacts};
use super::{DialogueEvent, DialogueGraph, DialogueRunner, SpeakerId};
use crate::quest::{MissionJournal, QuestEvent, QuestKey};
use crate::NarrativeError;

/// The dialogue system's name in the schedule.
pub const DIALOGUE_SYSTEM: &str = "narrative.dialogue";

impl Event for DialogueEvent {}

/// The game's dialogue runner and the tick rate it advances at.
pub struct Conversations {
    pub runner: DialogueRunner,
    tick_hz: u32,
    /// Drained events, kept so a busy run reuses its capacity.
    buffer: Vec<DialogueEvent>,
}

impl Resource for Conversations {}

impl Conversations {
    pub fn new(runner: DialogueRunner, tick_hz: u32) -> Self {
        Self {
            runner,
            tick_hz: tick_hz.max(1),
            buffer: Vec::new(),
        }
    }

    fn dt(&self) -> f64 {
        1.0 / f64::from(self.tick_hz)
    }
}

/// Adds the `narrative.dialogue` system. Each run it advances the runner by one tick with the
/// world's [`FactTable`] and [`MissionJournal`], sends every [`DialogueEvent`] in order, and
/// also sends `Chose` as [`QuestEvent::Chose`], an `Event` node as [`QuestEvent::Event`] and
/// `Finished` as [`QuestEvent::DialogueFinished`] (keys by name). Add it after the mission
/// system and before the sequence and scene systems.
pub fn add_dialogue_system(world: &mut World) {
    world.add_system_with(
        SystemDesc {
            name: DIALOGUE_SYSTEM,
            reads: &[],
            writes: &[],
        },
        dialogue_tick,
    );
}

fn dialogue_tick(world: &mut World) {
    // Idle: only the clock moves (cooldowns), allocating nothing.
    match world.resource_mut::<Conversations>() {
        None => return,
        Some(c) if c.runner.is_idle() => {
            let dt = c.dt();
            c.runner.tick(dt);
            if c.runner.is_idle() {
                return;
            }
        }
        Some(_) => {}
    }
    let Some(mut conv) = world.remove_resource::<Conversations>() else {
        return;
    };
    let dt = conv.dt();
    {
        let facts = WorldFacts {
            table: world.resource::<FactTable>(),
            journal: world.resource::<MissionJournal>(),
        };
        if !conv.runner.is_idle() {
            conv.runner.tick_with(dt, &facts);
        }
    }
    let mut events = std::mem::take(&mut conv.buffer);
    conv.runner.drain_events(&mut events);
    send(world, &mut events);
    conv.buffer = events;
    world.insert_resource(conv);
}

/// Sends the events and their quest events, in order, leaving `events` empty.
fn send(world: &mut World, events: &mut Vec<DialogueEvent>) {
    for e in events.drain(..) {
        let quest = match &e {
            DialogueEvent::Chose { choice, option } => Some(QuestEvent::Chose {
                choice: *choice,
                option: *option,
            }),
            DialogueEvent::Event(name) => Some(QuestEvent::Event(QuestKey::from_name(name))),
            DialogueEvent::Finished { name } => {
                Some(QuestEvent::DialogueFinished(QuestKey::from_name(name)))
            }
            _ => None,
        };
        world.send_event(e);
        if let Some(q) = quest {
            world.send_event(q);
        }
    }
}

fn with_runner<T>(
    world: &mut World,
    f: impl FnOnce(&mut DialogueRunner, &WorldFacts<'_>) -> Result<T, NarrativeError>,
) -> Result<T, NarrativeError> {
    let mut conv = world
        .remove_resource::<Conversations>()
        .ok_or_else(|| NarrativeError::Invalid("no Conversations in the world".into()))?;
    let result = {
        let facts = WorldFacts {
            table: world.resource::<FactTable>(),
            journal: world.resource::<MissionJournal>(),
        };
        f(&mut conv.runner, &facts)
    };
    world.insert_resource(conv);
    result
}

/// Starts a conversation on the world's runner with its facts. Its events go out on the next
/// `narrative.dialogue` run.
pub fn start_conversation(
    world: &mut World,
    graph: Arc<DialogueGraph>,
    cast: &[(SpeakerId, Entity)],
) -> Result<(), NarrativeError> {
    with_runner(world, |runner, facts| runner.start_with(graph, cast, facts))
}

/// Answers the open choice with authored option `index`. Its events go out on the next
/// `narrative.dialogue` run.
pub fn choose_in_conversation(world: &mut World, index: usize) -> Result<(), NarrativeError> {
    with_runner(world, |runner, facts| runner.choose_with(index, facts))
}
