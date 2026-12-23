//! Sequences and scene overrides in the world (NARR-09).
//!
//! `narrative.sequence` plays the sequence a mission starts (from the game's
//! [`SequenceLibrary`]) or the game starts ([`play_sequence`]), sends what it fires as events,
//! and stops a mission's sequence when the mission fails. `narrative.scene` resolves the scene
//! override claims of the game, the mission and the playing sequence, and sends the difference
//! as [`SceneChange`](super::SceneChange) events.
//!
//! Add the systems in this order: mission, dialogue, sequence, scene. Quest events and effects
//! reach the next system on the next tick (the ECS's one-run lag).

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Event, Resource, SystemDesc, World};
use euc_reflect::settings::{Resolved, SettingValue};

use super::{SceneOverrideLibrary, SceneOverrides};

use crate::mission::MissionDirector;
use crate::quest::{MissionJournal, MissionState, QuestEffect, QuestKey};
use crate::tracks::SequenceEvent;
use crate::{NarrativeError, Sequence, Sequencer};

/// The sequence system's name in the schedule.
pub const SEQUENCE_SYSTEM: &str = "narrative.sequence";
/// The scene system's name in the schedule.
pub const SCENE_SYSTEM: &str = "narrative.scene";
/// Whether the player may skip a cinematic.
pub const SETTING_SKIP_ENABLED: &str = "narrative.skip_enabled";

impl Event for SequenceEvent {}

/// The sequence settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SequenceSettings {
    pub skip_enabled: bool,
}

impl Default for SequenceSettings {
    fn default() -> Self {
        Self { skip_enabled: true }
    }
}

impl SequenceSettings {
    /// The defaults with the settings `values` holds.
    pub fn from_settings(values: &Resolved) -> Self {
        Self::from_values(|key| values.get(key).cloned())
    }

    /// The defaults with the values `get` gives for the setting keys.
    pub fn from_values(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        if let Some(v) = get(SETTING_SKIP_ENABLED).and_then(|v| v.as_bool()) {
            s.skip_enabled = v;
        }
        s
    }
}

/// Who started the playing sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequenceStarter {
    Game,
    Mission,
}

/// The game's sequences, by `QuestKey::from_name(&sequence.name)`: what a mission's
/// `StartSequence` plays.
#[derive(Clone, Debug, Default)]
pub struct SequenceLibrary {
    sequences: BTreeMap<QuestKey, Arc<Sequence>>,
}

impl Resource for SequenceLibrary {}

impl SequenceLibrary {
    /// Adds a sequence under its name's key, replacing one with the same name.
    pub fn insert(&mut self, seq: Arc<Sequence>) {
        self.sequences.insert(QuestKey::from_name(&seq.name), seq);
    }

    pub fn get(&self, key: QuestKey) -> Option<&Arc<Sequence>> {
        self.sequences.get(&key)
    }
}

/// The sequence playing in the world. A resource the game inserts with the sequence system.
pub struct ActiveSequence {
    pub sequencer: Sequencer,
    pub settings: SequenceSettings,
    tick_hz: u32,
    started_by: Option<SequenceStarter>,
    missing: u32,
    /// Drained events, kept so a busy run reuses its capacity.
    buffer: Vec<SequenceEvent>,
}

impl Resource for ActiveSequence {}

impl ActiveSequence {
    pub fn new(tick_hz: u32, settings: SequenceSettings) -> Self {
        Self {
            sequencer: Sequencer::new(),
            settings,
            tick_hz: tick_hz.max(1),
            started_by: None,
            missing: 0,
            buffer: Vec::new(),
        }
    }

    /// Who started the playing sequence; `None` when none plays.
    pub fn started_by(&self) -> Option<SequenceStarter> {
        self.started_by
    }

    /// How many `StartSequence` effects named a sequence the library lacks.
    pub fn missing(&self) -> u32 {
        self.missing
    }

    fn dt(&self) -> f64 {
        1.0 / f64::from(self.tick_hz)
    }
}

/// Adds the `narrative.sequence` system. Each run it:
/// 1. plays the last [`QuestEffect::StartSequence`] of the previous run's effects from the
///    [`SequenceLibrary`], as started by the mission (a key the library lacks counts in
///    [`ActiveSequence::missing`], warns once, and leaves whatever plays playing);
/// 2. stops, firing nothing more, a sequence the mission started when the [`MissionJournal`]
///    is gone or failed (a mission that succeeds lets its sequence play on);
/// 3. advances the sequencer one tick and sends each [`SequenceEvent`], and each
///    `SequenceEvent::Effect` also as a [`QuestEffect`].
pub fn add_sequence_system(world: &mut World) {
    world.add_system_with(
        SystemDesc {
            name: SEQUENCE_SYSTEM,
            reads: &[],
            writes: &[],
        },
        sequence_tick,
    );
}

fn sequence_tick(world: &mut World) {
    if world.resource::<ActiveSequence>().is_none() {
        return;
    }
    let start = world
        .events::<QuestEffect>()
        .filter_map(|e| match e {
            QuestEffect::StartSequence(k) => Some(*k),
            _ => None,
        })
        .last();
    if let Some(key) = start {
        let seq = world
            .resource::<SequenceLibrary>()
            .and_then(|l| l.get(key).cloned());
        let Some(active) = world.resource_mut::<ActiveSequence>() else {
            return;
        };
        match seq {
            Some(seq) => {
                active.sequencer.play(seq);
                active.started_by = Some(SequenceStarter::Mission);
            }
            None => {
                active.missing += 1;
                tracing::warn!(
                    key = key.0,
                    "StartSequence names a sequence the library lacks"
                );
            }
        }
    }
    let failed = world
        .resource::<MissionJournal>()
        .is_none_or(|j| j.state == MissionState::Failed);
    let Some(active) = world.resource_mut::<ActiveSequence>() else {
        return;
    };
    if failed && active.started_by == Some(SequenceStarter::Mission) {
        active.sequencer.stop();
        active.started_by = None;
        // Fired but not yet sent: dropped with the sequence.
        active.sequencer.drain_events(&mut active.buffer);
        active.buffer.clear();
        return;
    }
    if !active.sequencer.is_playing() {
        // Events fired by a stop or an end but not yet sent still go out.
        active.started_by = None;
        active.sequencer.drain_events(&mut active.buffer);
        if active.buffer.is_empty() {
            return;
        }
    } else {
        let dt = active.dt();
        active.sequencer.tick(dt);
        if !active.sequencer.is_playing() {
            active.started_by = None;
        }
        active.sequencer.drain_events(&mut active.buffer);
    }
    let mut events = std::mem::take(&mut active.buffer);
    for e in events.drain(..) {
        let effect = match &e {
            SequenceEvent::Effect(effect) => Some(*effect),
            _ => None,
        };
        world.send_event(e);
        if let Some(effect) = effect {
            world.send_event(effect);
        }
    }
    if let Some(active) = world.resource_mut::<ActiveSequence>() {
        active.buffer = events;
    }
}

/// Plays `seq` as started by the game, replacing whatever plays. Its events go out on the next
/// `narrative.sequence` run. Refused when the world has no [`ActiveSequence`].
pub fn play_sequence(world: &mut World, seq: Arc<Sequence>) -> Result<(), NarrativeError> {
    let active = world
        .resource_mut::<ActiveSequence>()
        .ok_or_else(|| NarrativeError::Invalid("no ActiveSequence in the world".into()))?;
    active.sequencer.play(seq);
    active.started_by = Some(SequenceStarter::Game);
    Ok(())
}

/// Skips the playing sequence to its next checkpoint, or past its end when there is none.
/// Returns false when nothing plays or `narrative.skip_enabled` is off.
pub fn skip_sequence(world: &mut World) -> bool {
    let Some(active) = world.resource_mut::<ActiveSequence>() else {
        return false;
    };
    if !active.settings.skip_enabled || !active.sequencer.is_playing() {
        return false;
    }
    active.sequencer.skip_to_checkpoint();
    true
}

/// Adds the `narrative.scene` system. Each run it compares the claims standing now (the
/// game's on [`SceneOverrides`], the mission's from its journal, the playing sequence's
/// `overrides`) with those it last resolved, allocating nothing when they are equal; on a
/// difference it resolves them against the [`SceneOverrideLibrary`] and sends the
/// [`SceneChange`](super::SceneChange)s. Add it after the sequence system.
pub fn add_scene_system(world: &mut World) {
    world.add_system_with(
        SystemDesc {
            name: SCENE_SYSTEM,
            reads: &[],
            writes: &[],
        },
        scene_tick,
    );
}

fn scene_tick(world: &mut World) {
    {
        let Some(scene) = world.resource::<SceneOverrides>() else {
            return;
        };
        let director = world.resource::<MissionDirector>();
        let journal = world.resource::<MissionJournal>();
        let mission = director.zip(journal).map(|(d, j)| (d.graph.as_ref(), j));
        let sequence = sequence_claims(world);
        if !scene.changed(mission, sequence) {
            return;
        }
    }
    let Some(mut scene) = world.remove_resource::<SceneOverrides>() else {
        return;
    };
    let mut changes = std::mem::take(&mut scene.changes);
    {
        let director = world.resource::<MissionDirector>();
        let journal = world.resource::<MissionJournal>();
        let mission = director.zip(journal).map(|(d, j)| (d.graph.as_ref(), j));
        let sequence = sequence_claims(world);
        scene.resolve(
            world.resource::<SceneOverrideLibrary>(),
            mission,
            sequence,
            &mut changes,
        );
    }
    world.insert_resource(scene);
    for c in changes.drain(..) {
        world.send_event(c);
    }
    if let Some(scene) = world.resource_mut::<SceneOverrides>() {
        scene.changes = changes;
    }
}

fn sequence_claims(world: &World) -> &[QuestKey] {
    world
        .resource::<ActiveSequence>()
        .and_then(|a| a.sequencer.sequence())
        .map_or(&[], |s| s.overrides.as_slice())
}
