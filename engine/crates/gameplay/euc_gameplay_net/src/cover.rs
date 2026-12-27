//! NETC-07's cover rule on the server: the views it checks, built once a tick and shared by
//! every shot, and the hook hitscan fire asks before damage.

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, Resource, World};
use euc_gameplay::HitZoneCollider;
use euc_gameplay_weapons::CoverTest;
use euc_math::WorldPos;
use euc_netcode::{CoverViews, LagCompensator};
use euc_physics::{ColliderHandle, PhysicsWorld};

/// This tick's cover views, keyed by the newest tick physics recorded (hitscan runs before the
/// physics step and projectiles after it, so they see different newest ticks).
#[derive(Default)]
struct CoverCache {
    newest: Option<u64>,
    now: Option<CoverNow>,
}

/// The cover rule's state for one recorded tick: its views, and each hit-zone collider with the
/// target it belongs to.
#[derive(Clone)]
pub(crate) struct CoverNow {
    views: Arc<CoverViews>,
    zones: Arc<Vec<(Entity, Entity)>>,
}

impl Resource for CoverCache {}

/// The cover views for now, built at most once per recorded tick. `None` with the rule off.
pub(crate) fn cover_now(world: &mut World) -> Option<CoverNow> {
    let newest = world
        .resource::<PhysicsWorld>()?
        .rewind()
        .map(|r| r.newest_tick())?;
    if let Some(cache) = world.resource::<CoverCache>()
        && cache.newest == Some(newest)
    {
        return cache.now.clone();
    }
    let mut lag = world.remove_resource::<LagCompensator>()?;
    let views = world
        .resource::<PhysicsWorld>()
        .and_then(|physics| lag.cover_views(physics))
        .map(Arc::new);
    world.insert_resource(lag);
    let now = views.map(|views| {
        let mut zones: Vec<(Entity, Entity)> = world
            .query::<(Entity, &HitZoneCollider)>()
            .iter(world)
            .map(|(e, z)| (z.owner, e))
            .collect();
        zones.sort_unstable_by_key(|(o, e)| (o.to_bits(), e.to_bits()));
        CoverNow {
            views,
            zones: Arc::new(zones),
        }
    });
    world.insert_resource(CoverCache {
        newest: Some(newest),
        now: now.clone(),
    });
    now
}

/// Drops this tick's cover views once the tick's last shot has used them, so nothing holds a
/// tick's views past it.
pub(crate) fn end_tick(world: &mut World) {
    world.remove_resource::<CoverCache>();
}

/// The hit-relevant colliders that make up `target`: its own body's and those of its hit-zone
/// colliders.
fn target_colliders(
    physics: &PhysicsWorld,
    zones: &[(Entity, Entity)],
    target: Entity,
) -> Vec<ColliderHandle> {
    let mut bodies: Vec<Entity> = vec![target];
    bodies.extend(zones.iter().filter(|(o, _)| *o == target).map(|(_, e)| *e));
    let mut out: Vec<ColliderHandle> = bodies
        .into_iter()
        .filter_map(|e| physics.body_of(e))
        .flat_map(|b| physics.colliders_of(b))
        .filter(|c| physics.is_hit_relevant(*c))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether `target` had been in full cover from `eye` through the grace. A vehicle never is: the rule
/// looks at the middle of each collider, and a hull is one, with its ends far out.
pub(crate) fn in_cover(world: &World, now: &CoverNow, target: Entity, eye: WorldPos) -> bool {
    if world.get::<crate::NetVehicle>(target).is_some() {
        return false;
    }
    let Some(physics) = world.resource::<PhysicsWorld>() else {
        return false;
    };
    let colliders = target_colliders(physics, &now.zones, target);
    now.views.in_cover(physics, eye, &colliders)
}

/// The hitscan hook for one shooter's shots this tick: each (shot, target) pair is checked once,
/// whatever its pellets.
pub(crate) fn cover_test(now: CoverNow) -> CoverTest {
    let seen: Mutex<Vec<(u32, Entity, bool)>> = Mutex::new(Vec::new());
    Arc::new(move |world: &World, target, eye, shot_seq| {
        let mut seen = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(&(.., covered)) = seen.iter().find(|(s, t, _)| *s == shot_seq && *t == target) {
            return covered;
        }
        let covered = in_cover(world, &now, target, eye);
        seen.push((shot_seq, target, covered));
        covered
    })
}
