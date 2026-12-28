//! Missions in the game (GAME-11): the mission game mode, the system that feeds gameplay events
//! to the journal and fails the mission on the game's rules, and retry with a clean state.
//!
//! [`start_mission`] puts a [`MissionDirector`] and a started [`MissionJournal`] in the world.
//! Each tick the `narrative.mission` system ([`add_mission_system`]) applies the last tick's
//! [`QuestEvent`]s, fails the mission when a [`FailRule`] matches a [`Killed`] event, sends the
//! journal's effects as [`QuestEffect`] events, asks for a checkpoint save when a quest
//! checkpoint is reached, and sends [`MissionEnded`] when the mission ends. [`retry_mission`]
//! follows the mission's [`FailurePolicy`]: back to the last checkpoint or to the start, with the
//! players revived to the health they had there and respawned.
//!
//! Effects are never applied twice. A loaded checkpoint save already holds everything the
//! mission did up to it, so a retry from it sends only the layer load. A retry without one (or
//! a restart) rewinds the journal over a world that keeps what the mission did, so it sends
//! only the effects [`QuestEffect::is_idempotent`] allows; journal saves that fall back to a
//! checkpoint or the start do the same ([`crate::save`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Entity, Event, Resource, SystemDesc, World};
use euc_gameplay::{
    restore_save, revive, ActiveGameMode, AttributeSet, DamageTaker, GameMode, Killed, MatchState,
    PlayerController, RespawnRequest, Saves,
};

use crate::quest::{
    invalid, CheckpointId, FailurePolicy, MissionJournal, MissionState, QuestEffect, QuestEvent,
    QuestGraph,
};
use crate::save::{request_checkpoint_save, JOURNAL_SAVE_KEY};
use crate::NarrativeError;

/// The mission system's name in the schedule.
pub const MISSION_SYSTEM: &str = "narrative.mission";

/// A game rule that fails the mission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailRule {
    /// Any player's pawn is killed.
    PlayerKilled,
    /// This entity (an escort, a target to protect) is killed.
    Lost(Entity),
}

/// The game mode a mission plays in. Pawns still respawn when they fall out of the world; a
/// killed player fails the mission through [`FailRule::PlayerKilled`] instead.
#[derive(Clone, Copy, Debug, Default)]
pub struct MissionMode;

impl GameMode for MissionMode {
    fn name(&self) -> &str {
        "mission"
    }
}

/// The mission under way: its graph, the rules that fail it, and what a retry puts back.
pub struct MissionDirector {
    pub graph: Arc<QuestGraph>,
    pub rules: Vec<FailRule>,
    /// Retries so far.
    pub retries: u32,
    /// Each player pawn's health at the start and at each checkpoint, by checkpoint.
    health: BTreeMap<Option<CheckpointId>, Vec<(Entity, f32)>>,
}

impl Resource for MissionDirector {}

impl MissionDirector {
    pub fn new(graph: Arc<QuestGraph>, rules: Vec<FailRule>) -> Self {
        Self {
            graph,
            rules,
            retries: 0,
            health: BTreeMap::new(),
        }
    }
}

/// The mission ended. `can_retry` is false when its policy abandons it, or it succeeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissionEnded {
    pub state: MissionState,
    pub can_retry: bool,
}

impl Event for MissionEnded {}

/// Where a retry went back to: a checkpoint, or the start (`None`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissionRetried {
    pub from: Option<CheckpointId>,
}

impl Event for MissionRetried {}

/// Adds the `narrative.mission` system.
pub fn add_mission_system(world: &mut World) {
    world.add_system_with(
        SystemDesc {
            name: MISSION_SYSTEM,
            reads: &[],
            writes: &[],
        },
        mission_tick,
    );
}

/// Starts `director`'s mission: the journal starts, the mission game mode takes over, and the
/// start's effects are sent. Returns them as well.
pub fn start_mission(
    world: &mut World,
    mut director: MissionDirector,
    seed: u64,
) -> Vec<QuestEffect> {
    let graph = director.graph.clone();
    let mut journal = MissionJournal::new(&graph, seed);
    let mut effects = Vec::new();
    // A fresh journal on its own graph always takes the start.
    let _ = journal.apply_event(&graph, QuestEvent::Start, &mut effects);
    director.health.insert(None, player_health(world));
    record_checkpoints(&mut director, world, &effects);
    world.insert_resource(director);
    world.insert_resource(journal);
    world.insert_resource(ActiveGameMode::new(MissionMode));
    finish(world, &effects);
    effects
}

fn mission_tick(world: &mut World) {
    let Some(graph) = world.resource::<MissionDirector>().map(|d| d.graph.clone()) else {
        return;
    };
    let events = world.read_events::<QuestEvent>();
    let killed = world.read_events::<Killed>();
    let players: Vec<Entity> = player_health(world).into_iter().map(|p| p.0).collect();
    let Some(journal) = world.resource_mut::<MissionJournal>() else {
        return;
    };
    if journal.state != MissionState::Active {
        return;
    }
    let mut effects = Vec::new();
    for event in events {
        if journal.apply_event(&graph, event, &mut effects).is_err() {
            return;
        }
    }
    let rules = world
        .resource::<MissionDirector>()
        .map(|d| d.rules.clone())
        .unwrap_or_default();
    let broken = killed.iter().any(|k| {
        rules.iter().any(|rule| match *rule {
            FailRule::PlayerKilled => players.contains(&k.victim),
            FailRule::Lost(e) => k.victim == e,
        })
    });
    if broken && let Some(journal) = world.resource_mut::<MissionJournal>() {
        journal.fail();
    }
    if let Some(mut director) = world.remove_resource::<MissionDirector>() {
        record_checkpoints(&mut director, world, &effects);
        world.insert_resource(director);
    }
    request_checkpoint_save(world, &effects);
    finish(world, &effects);
}

/// Sends the effects, and [`MissionEnded`] when the mission is over.
fn finish(world: &mut World, effects: &[QuestEffect]) {
    for &e in effects {
        world.send_event(e);
    }
    let Some(state) = world.resource::<MissionJournal>().map(|j| j.state) else {
        return;
    };
    if !matches!(state, MissionState::Succeeded | MissionState::Failed) {
        return;
    }
    let abandons = world
        .resource::<MissionDirector>()
        .is_none_or(|d| d.graph.failure() == FailurePolicy::Abandon);
    world.send_event(MissionEnded {
        state,
        can_retry: state == MissionState::Failed && !abandons,
    });
    if let Some(mode) = world.resource_mut::<ActiveGameMode>() {
        mode.state = MatchState::Ended;
    }
}

/// Plays a failed mission again as its policy says: from the last checkpoint reached (loading
/// the checkpoint save when there is one, then rewinding the journal there) or from the start.
/// Players are revived to the health they had at that point and respawn at their checkpoints.
pub fn retry_mission(world: &mut World) -> Result<MissionRetried, NarrativeError> {
    let graph = world
        .resource::<MissionDirector>()
        .map(|d| d.graph.clone())
        .ok_or_else(|| invalid("no mission under way"))?;
    let (state, checkpoint, seed) = world
        .resource::<MissionJournal>()
        .map(|j| (j.state, j.checkpoint, j.seed))
        .ok_or_else(|| invalid("no mission journal"))?;
    if state != MissionState::Failed {
        return Err(invalid("only a failed mission retries"));
    }
    let checkpoint = match graph.failure() {
        FailurePolicy::Abandon => return Err(invalid("this mission does not retry")),
        FailurePolicy::Restart => None,
        FailurePolicy::Checkpoint => checkpoint,
    };
    let Some(c) = checkpoint else {
        return restart(world, &graph, seed);
    };
    // The checkpoint save holds the world and the journal as they were together after the
    // checkpoint's tick, every effect up to then applied once. Loaded, it is the retry: only
    // the mission's layer is asked for again.
    if let Some(from) = load_checkpoint_save(world, &graph, c) {
        let effects: Vec<QuestEffect> = graph
            .layer()
            .map(|layer| QuestEffect::SetLayer {
                layer,
                loaded: true,
            })
            .into_iter()
            .collect();
        reset_players(world, from);
        return resume(world, &effects, from);
    }
    // Without one the world keeps what the mission did to it, so the journal rewinds and plays
    // on from the checkpoint but sends only the effects that are safe to apply twice.
    let mut effects = Vec::new();
    let journal = world
        .resource_mut::<MissionJournal>()
        .ok_or_else(|| invalid("no mission journal"))?;
    if journal.restore(&graph, c, &mut effects).is_err() {
        return restart(world, &graph, seed);
    }
    effects.retain(QuestEffect::is_idempotent);
    reset_players(world, checkpoint);
    resume(world, &effects, checkpoint)
}

/// Loads the checkpoint save when there is one and it holds this mission under way at `at`,
/// the checkpoint the failed journal last reached. Returns the checkpoint its journal stands
/// at. The save is decoded and its journal checked before anything is restored (GAME-49): the
/// slot is written a tick after the checkpoint and can be turned off, so it can hold another
/// mission or an earlier checkpoint of this one, and then the world is left as it is.
fn load_checkpoint_save(
    world: &mut World,
    graph: &QuestGraph,
    at: CheckpointId,
) -> Option<Option<CheckpointId>> {
    let (game, participants) = {
        let saves = world.resource::<Saves>()?;
        // Once the save asked for at the checkpoint is written (GAME-60).
        let bytes = saves.read_slot(&saves.checkpoint_slot).ok()?;
        (saves.codec.decode(&bytes).ok()?, saves.participants.clone())
    };
    let blob = game
        .subsystems
        .iter()
        .find(|blob| blob.key == JOURNAL_SAVE_KEY)?;
    if MissionJournal::saved_mission(&blob.data).ok()? != graph.mission() {
        return None;
    }
    let saved = MissionJournal::from_save_bytes(graph, &blob.data)
        .ok()?
        .journal;
    if saved.state != MissionState::Active || saved.checkpoint != Some(at) {
        return None;
    }
    let before = world.resource::<MissionJournal>()?.clone();
    if restore_save(world, &game, &participants).is_err() {
        world.insert_resource(before);
        return None;
    }
    if let Some(saves) = world.resource_mut::<Saves>() {
        saves.playtime_secs = game.header.playtime_secs;
    }
    match world.resource::<MissionJournal>() {
        Some(j) if j.mission == graph.mission() && j.state == MissionState::Active => {
            Some(j.checkpoint)
        }
        _ => {
            world.insert_resource(before);
            None
        }
    }
}

fn restart(
    world: &mut World,
    graph: &QuestGraph,
    seed: u64,
) -> Result<MissionRetried, NarrativeError> {
    let mut journal = MissionJournal::new(graph, seed);
    let mut effects = Vec::new();
    journal.apply_event(graph, QuestEvent::Start, &mut effects)?;
    // The world keeps what the first try did to it; only what is safe twice is sent again.
    effects.retain(QuestEffect::is_idempotent);
    world.insert_resource(journal);
    reset_players(world, None);
    resume(world, &effects, None)
}

fn resume(
    world: &mut World,
    effects: &[QuestEffect],
    from: Option<CheckpointId>,
) -> Result<MissionRetried, NarrativeError> {
    if let Some(director) = world.resource_mut::<MissionDirector>() {
        director.retries += 1;
    }
    if let Some(mode) = world.resource_mut::<ActiveGameMode>() {
        mode.state = MatchState::InProgress;
    }
    let retried = MissionRetried { from };
    world.send_event(retried);
    finish(world, effects);
    Ok(retried)
}

/// Revives each player recorded at `at` to the health recorded there and asks it to respawn.
fn reset_players(world: &mut World, at: Option<CheckpointId>) {
    let recorded = world
        .resource::<MissionDirector>()
        .and_then(|d| d.health.get(&at).or_else(|| d.health.get(&None)).cloned())
        .unwrap_or_default();
    for (pawn, health) in recorded {
        revive(world, pawn, health);
        let _ = world.insert(pawn, RespawnRequest);
    }
}

fn record_checkpoints(director: &mut MissionDirector, world: &World, effects: &[QuestEffect]) {
    for e in effects {
        if let QuestEffect::Checkpoint(c) = e {
            director.health.insert(Some(*c), player_health(world));
        }
    }
}

/// Every possessed player pawn that takes damage, and its health, by entity.
// `entities_with` is deprecated for typed queries (ECS-02), as in gameplay.
#[allow(deprecated)]
fn player_health(world: &World) -> Vec<(Entity, f32)> {
    let mut out: Vec<(Entity, f32)> = world
        .entities_with::<PlayerController>()
        .into_iter()
        .filter_map(|c| world.get::<PlayerController>(c)?.pawn)
        .filter_map(|pawn| {
            let taker = world.get::<DamageTaker>(pawn)?;
            let health = world.get::<AttributeSet>(pawn)?.current(&taker.health)?;
            Some((pawn, health))
        })
        .collect();
    out.sort_by_key(|p| p.0.to_bits());
    out
}
