//! The server's motion record (ACHT-02): after the physics step and gameplay's respawns, each
//! networked pawn's [`ServerMotion`] (netcode's `record` module), the sample anti-cheat's
//! movement check reads. Server-only and never replicated.
//!
//! A pawn's `discontinuity_tick` is stamped on every tick something other than its own movement
//! step moved it, so the check skips that move instead of reading it as speed:
//! - a respawn: gameplay's `gameplay.respawn` moved it (its feet changed across that system;
//!   [`Respawned`] is only readable on the next tick);
//! - a movement mode another system drives (`MovementMode::External`), and the tick it leaves it;
//! - a hit with a damage impulse (a [`Damaged`] with a non-zero impulse): nothing in gameplay
//!   applies the impulse to a pawn today, so this covers the knockback that will;
//! - standing on a kinematic body that moved in the step, which carries the pawn on the next;
//! - any other path that marks it with [`mark_discontinuity`]: an authored warp, a possession
//!   that places the pawn, a launch pad's impulse.
//!
//! A path that moves a pawn and marks nothing (a mod's raw transform write) is read as the
//! pawn's own speed. It can only reach `Review`, never a restriction (the anti-cheat spec's
//! Resolution on server-stepped pawns).

use euc_ecs::{Component, Entity, With, World};
#[cfg(doc)]
use euc_gameplay::Respawned;
use euc_gameplay::{CharacterMovement, Damaged, MovementMode};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{ServerMotion, ServerRecord};
use euc_physics::{PhysicsWorld, WorldTransform};

use crate::mirror::NetPawn;
use crate::validation::{mode_code, server_tick};

/// The server's world system after `gameplay.respawn` that writes each networked pawn's
/// [`ServerMotion`].
pub const RECORD_MOTION: &str = "gameplay_net.record_motion";

/// The server's world system before `gameplay.respawn` that notes where each networked pawn
/// stood, so [`RECORD_MOTION`] can tell a respawn's move from the pawn's own.
pub const RECORD_BEFORE_RESPAWN: &str = "gameplay_net.record_before_respawn";

/// Each networked pawn's feet before `gameplay.respawn` this tick.
#[derive(Clone, Debug, Default)]
struct BeforeRespawn(Vec<(Entity, WorldPos)>);

impl euc_ecs::Resource for BeforeRespawn {}

/// On a server pawn that something other than its movement step moved this tick: the next
/// [`ServerMotion`] carries a discontinuity, and the marker goes. Insert it with
/// [`mark_discontinuity`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionDiscontinuity;

impl Component for MotionDiscontinuity {}

/// Tells the server's motion record that something other than `pawn`'s movement step moved it
/// this tick (a warp, a launch, a placement). Call it on the server, in the tick of the move.
pub fn mark_discontinuity(world: &mut World, pawn: Entity) {
    let _ = world.insert(pawn, MotionDiscontinuity);
}

/// The server's `gameplay_net.record_before_respawn`.
pub(crate) fn record_before_respawn(world: &mut World) {
    let mut before = world.remove_resource::<BeforeRespawn>().unwrap_or_default();
    before.0.clear();
    let pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    for pawn in pawns {
        if let Some(t) = world.get::<WorldTransform>(pawn) {
            before.0.push((pawn, t.position));
        }
    }
    before.0.sort_unstable_by_key(|(e, _)| e.to_bits());
    world.insert_resource(before);
}

/// The server's world system between `gameplay.respawn` and [`RECORD_MOTION`] that writes a
/// respawned pawn's mirrors from its gameplay state. A pawn prediction steps (it has an owner)
/// is stepped from its mirrors, and `gameplay.respawn` moves only its gameplay state, so without
/// this the next step would put it back where it was (a pawn below the kill height would respawn
/// every tick).
pub const RESPAWN_MIRRORS: &str = "gameplay_net.respawn_mirrors";

/// The server's `gameplay_net.respawn_mirrors`.
pub(crate) fn respawn_mirrors(world: &mut World) {
    let Some(before) = world.remove_resource::<BeforeRespawn>() else {
        return;
    };
    for &(pawn, feet) in &before.0 {
        if world
            .get::<WorldTransform>(pawn)
            .is_some_and(|t| t.position != feet)
        {
            crate::plugin::publish_mirrors(world, pawn);
        }
    }
    world.insert_resource(before);
}

/// The server's `gameplay_net.record_motion`.
pub(crate) fn record_motion(world: &mut World) {
    let tick = server_tick(world);
    let before = world.remove_resource::<BeforeRespawn>().unwrap_or_default();
    let damaged = world.read_events::<Damaged>();
    let query = world.resource::<PhysicsWorld>().map(PhysicsWorld::query);
    let mut pawns: Vec<Entity> = world
        .query_filtered::<Entity, With<NetPawn>>()
        .iter(world)
        .collect();
    pawns.sort_unstable_by_key(|e| e.to_bits());
    let mut index = world.remove_resource::<ServerRecord>().unwrap_or_default();
    index.retain(|e| world.is_alive(e));
    for pawn in pawns {
        let (Some(t), Some(m)) = (
            world.get::<WorldTransform>(pawn),
            world.get::<CharacterMovement>(pawn),
        ) else {
            continue;
        };
        let feet = t.position;
        let mode = mode_code(m.mode);
        let eye_height_m =
            euc_gameplay::eye_of(world, pawn).map_or(0.0, |e| (e.0.y - feet.0.y) as f32);
        let noise_radius_m = world
            .get::<euc_gameplay::MovementParams>(pawn)
            .map_or(0.0, |p| euc_gameplay::movement_noise_radius(m, p));
        let carried = m
            .ground_body
            .zip(query.as_ref())
            .is_some_and(|(body, q)| q.body_move(body).is_some());
        let prev = world.get::<ServerMotion>(pawn).copied();
        let external = mode_code(MovementMode::External);
        let outside = m.mode == MovementMode::External
            || prev.is_some_and(|p| p.mode == external)
            || carried
            || world.get::<MotionDiscontinuity>(pawn).is_some()
            || before
                .0
                .binary_search_by_key(&pawn.to_bits(), |(e, _)| e.to_bits())
                .is_ok_and(|i| before.0[i].1 != feet)
            || damaged
                .iter()
                .any(|d| d.target == pawn && d.impulse != Vec3::ZERO);
        let discontinuity_tick = if outside {
            Some(tick)
        } else {
            prev.and_then(|p| p.discontinuity_tick)
        };
        let _ = world.remove::<MotionDiscontinuity>(pawn);
        let _ = world.insert(
            pawn,
            ServerMotion {
                tick,
                feet,
                mode,
                eye_height_m,
                view_side_m: crate::interest::view_side(world, pawn),
                noise_radius_m,
                discontinuity_tick,
            },
        );
        index.add_pawn(pawn);
    }
    world.insert_resource(index);
    world.insert_resource(before);
}
