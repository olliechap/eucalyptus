//! The challenge on the world's fixed tick (NARR-08): the `narrative.challenge` system feeds
//! the racers' positions to the run and sends what it says as events.

use euc_ecs::{Component, Resource, ScheduleLabel, SystemDesc, World};
use euc_math::WorldPos;

use super::run::{ChallengeEvent, ChallengeRun};
use super::ChallengeRecords;
use crate::quest::{QuestEffect, QuestEvent};

/// The challenge system's name in the schedule.
pub const CHALLENGE_SYSTEM: &str = "narrative.challenge";
/// `euc_physics::SYNC_OUT`, by name: a challenge needs no physics.
const SYNC_OUT: &str = "physics.sync_out";

/// A racer in the active challenge. The game writes `position` each tick (its pawn's or its
/// vehicle's), as world partition's streaming sources carry their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Racer {
    pub slot: u16,
    pub position: WorldPos,
}

impl Component for Racer {}

/// The challenge under way.
#[derive(Clone, Debug)]
pub struct ActiveChallenge {
    pub run: ChallengeRun,
    /// Each slot's last position from the game.
    pub(super) positions: Vec<WorldPos>,
    /// Whether the end was sent (the rewards and the result).
    pub(super) reported: bool,
    /// The `race` module's: its `Race` is this run's, and no earlier one's.
    #[cfg(feature = "race")]
    pub(crate) raced: bool,
    events: Vec<ChallengeEvent>,
}

impl Resource for ActiveChallenge {}

impl ActiveChallenge {
    /// Each slot starts on its grid slot, or on the first gate with no grid, until a [`Racer`]
    /// says where it is.
    pub fn new(run: ChallengeRun) -> Self {
        let challenge = run.challenge().clone();
        let first = challenge.gates()[0].centre;
        let positions = (0..run.racer_count())
            .map(|slot| {
                challenge.grid_pose(slot).map_or(
                    WorldPos(euc_math::DVec3::new(first[0], first[1], first[2])),
                    |p| p.0,
                )
            })
            .collect();
        Self {
            run,
            positions,
            reported: false,
            #[cfg(feature = "race")]
            raced: false,
            events: Vec::new(),
        }
    }
}

/// Puts `run` in the world as the [`ActiveChallenge`], replacing any other.
pub fn start_challenge(world: &mut World, run: ChallengeRun) {
    world.insert_resource(ActiveChallenge::new(run));
}

/// Adds the `narrative.challenge` system. Each tick it reads every [`Racer`] (a slot with none
/// keeps its last position), ticks the run, and sends each [`ChallengeEvent`]. When the run
/// ends it sends the subject's rewards as [`QuestEffect`] events, the challenge's `on_win` or
/// `on_lose` as a [`QuestEvent::Event`] (so a mission can wait on a race), and offers the
/// result to [`ChallengeRecords`] when the world has them, with the subject's ghost when the
/// run recorded one ([`ChallengeRun::record_ghost`]).
pub fn add_challenge_system(world: &mut World) {
    world.add_system_with(
        SystemDesc {
            name: CHALLENGE_SYSTEM,
            reads: &[],
            writes: &[],
        },
        challenge_tick,
    );
    // The racers' places are this tick's (GAME-74).
    world.chain(ScheduleLabel::Tick, &[SYNC_OUT, CHALLENGE_SYSTEM]);
}

fn challenge_tick(world: &mut World) {
    if world.resource::<ActiveChallenge>().is_none() {
        return;
    }
    let mut racers: Vec<Racer> = world.query::<&Racer>().iter(world).copied().collect();
    racers.sort_by_key(|r| r.slot);
    let Some(active) = world.resource_mut::<ActiveChallenge>() else {
        return;
    };
    for racer in racers {
        if let Some(p) = active.positions.get_mut(usize::from(racer.slot)) {
            *p = racer.position;
        }
    }
    let positions = std::mem::take(&mut active.positions);
    // A position that is not finite skips the tick; the run is unchanged.
    let _ = active.run.tick(&positions);
    active.positions = positions;
    let mut events = std::mem::take(&mut active.events);
    active.run.drain_events(&mut events);
    let ended = !active.reported
        && events
            .iter()
            .any(|e| matches!(e, ChallengeEvent::Ended { .. }));
    let finish = if ended {
        active.reported = true;
        active.run.result().map(|result| {
            let challenge = active.run.challenge().clone();
            let mut effects = Vec::new();
            result.rewards(&challenge, &mut effects);
            let source = challenge.source();
            let quest = if result.won {
                source.on_win
            } else {
                source.on_lose
            };
            let ghost = active.run.ghost(active.run.subject());
            (result, effects, quest, ghost)
        })
    } else {
        None
    };
    for &event in &events {
        world.send_event(event);
    }
    events.clear();
    if let Some(active) = world.resource_mut::<ActiveChallenge>() {
        active.events = events;
    }
    if let Some((result, effects, quest, ghost)) = finish {
        for effect in effects {
            world.send_event::<QuestEffect>(effect);
        }
        if let Some(key) = quest {
            world.send_event(QuestEvent::Event(key));
        }
        if let Some(records) = world.resource_mut::<ChallengeRecords>() {
            records.offer_with_ghost(result, ghost);
        }
    }
}
