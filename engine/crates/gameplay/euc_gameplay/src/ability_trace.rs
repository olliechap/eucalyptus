//! What an ability's owner aims at (GAME-66): the trace of an
//! [`AbilityTask::TraceTarget`](crate::AbilityTask::TraceTarget).
//!
//! It runs from the eye along the aim that the owner's weapon has
//! ([`solve_aim_with`]), so it finds what the reticle covers, and it looks through what a shot
//! goes through ([`ShotPasses`]). A line is cast first, and a ball only when the line finds no
//! target, so that width makes aiming easier and never harder. Whatever is met first decides:
//! it is a target or it blocks. The world is the live one; a predicted ability's trace is
//! GAME-65's.

use euc_ecs::{Entity, World};
use euc_math::{Vec3, WorldPos};
use euc_physics::{LayerMask, Projectile};
use serde::{Deserialize, Serialize};

use crate::aim::{first_hit, pawn_query};
use crate::{
    eye_of, look_of, solve_aim_with, AbilityId, AbilityLibrary, AttributeSet, HitZoneCollider,
    ShotPasses, TagSet,
};

/// The furthest a trace reaches, metres (format constant, not a setting).
pub const MAX_TRACE_REACH_M: f32 = 1000.0;
/// The widest a trace is, metres (format constant, not a setting).
pub const MAX_TRACE_RADIUS_M: f32 = 2.0;

/// What a trace that finds no target does to its ability. The cost stays paid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TraceMiss {
    /// The ability ends as completed, and no later task runs.
    #[default]
    End,
    /// The target stays what it was, and the next task runs.
    Keep,
    /// There is no target, and the next task runs.
    Clear,
    /// The owner is the target, and the next task runs.
    Owner,
}

/// What a trace found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetTrace {
    /// `None` is a miss, whatever [`TraceMiss`] then does.
    pub target: Option<Entity>,
    /// Where the trace met something, a target or not, and the normal of the surface there.
    /// `None` when it met nothing.
    pub point: Option<(WorldPos, Vec3)>,
}

/// A trace task with its tags looked up.
#[derive(Clone, Debug)]
pub(crate) struct ResolvedTrace {
    pub reach_m: f32,
    pub radius_m: f32,
    pub layers: LayerMask,
    pub required: TagSet,
    pub blocked: TagSet,
    pub on_miss: TraceMiss,
}

/// What is wrong with a trace's numbers.
pub(crate) fn problem(reach_m: f32, radius_m: f32, layers: LayerMask) -> Option<String> {
    if !(reach_m > 0.0 && reach_m <= MAX_TRACE_REACH_M) {
        return Some(format!(
            "reaches {reach_m} m; it must be above 0 and at most {MAX_TRACE_REACH_M}"
        ));
    }
    if !(0.0..=MAX_TRACE_RADIUS_M).contains(&radius_m) {
        return Some(format!(
            "has a radius of {radius_m} m; it must be 0 to {MAX_TRACE_RADIUS_M}"
        ));
    }
    (layers == LayerMask::NONE).then(|| "meets no layer".into())
}

/// Whether what a trace met is a target: a live entity with attributes or tags that the filter
/// takes. A wall may have an entity too, and is none.
fn is_target(world: &World, entity: Entity, look: &ResolvedTrace) -> bool {
    let tags = world.get::<TagSet>(entity);
    if !world.is_alive(entity) || (tags.is_none() && world.get::<AttributeSet>(entity).is_none()) {
        return false;
    }
    let none = TagSet::new();
    let tags = tags.unwrap_or(&none);
    tags.has_all(&look.required) && !tags.has_any(&look.blocked)
}

/// What `owner` aims at now. A miss without physics, a transform or a look.
pub(crate) fn trace(world: &World, owner: Entity, look: &ResolvedTrace) -> TargetTrace {
    find(world, owner, look).unwrap_or(TargetTrace {
        target: None,
        point: None,
    })
}

fn find(world: &World, owner: Entity, look: &ResolvedTrace) -> Option<TargetTrace> {
    let (query, filter) = pawn_query(world, owner)?;
    let filter = filter.layers(look.layers);
    let eye = eye_of(world, owner)?;
    let along = look_of(world, owner)?;
    let aim = solve_aim_with(world, owner, along, eye, |ray| {
        first_hit(world, &query, &filter, owner, ray)
    });
    let dir = aim.map_or(along, |aim| aim.dir);
    let passes = ShotPasses::of(world, owner);
    let cast = |radius| {
        let p = Projectile {
            from: eye,
            velocity: dir * look.reach_m,
            radius,
            dt: 1.0,
        };
        let hit = passes.sweep(world, &query, filter, &p, &[], &[])?;
        // A hit zone is its owner's.
        let who = hit.entity.map(|e| {
            let zone = world.get::<HitZoneCollider>(e);
            zone.map_or(e, |zone| zone.owner)
        });
        Some(TargetTrace {
            target: who.filter(|who| is_target(world, *who, look)),
            point: Some((hit.position, hit.normal)),
        })
    };
    let line = cast(0.0);
    let found = |trace: &Option<TargetTrace>| trace.is_some_and(|t| t.target.is_some());
    if !found(&line) && look.radius_m > 0.0 {
        let ball = cast(look.radius_m);
        if found(&ball) {
            return ball;
        }
    }
    line
}

/// What the first [`AbilityTask::TraceTarget`](crate::AbilityTask::TraceTarget) of `ability`
/// would find for `owner` now, to light a target up or to refuse before the cost is paid. It
/// changes nothing. `None` when the ability has no such task or is not in the library.
pub fn preview_target(world: &World, owner: Entity, ability: AbilityId) -> Option<TargetTrace> {
    let library = world.resource::<AbilityLibrary>()?;
    Some(trace(world, owner, library.first_trace(ability)?))
}
