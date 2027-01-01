//! Led proxies (NETC-42): a client's remote pawns, as its prediction collides with them.
//!
//! A remote entity's kinematic body sits at its newest server pose, about half a round trip
//! plus a snapshot interval behind the server's present. The client's predicted tick is ahead
//! of the server's, so a predicted pawn that meets a remote one meets it where it was, and the
//! server, which has both at the same tick, moves it differently. Ruling (a) of
//! `reviews/p4-architect-questions-2026-12-15-ruling.md`: for the predicted step and its
//! re-simulation only, each remote body is posed at the tick being stepped, sampled from its
//! interpolation buffer (between states when the tick is inside them, run on past the newest
//! through [`Interpolated::extrapolate`](crate::Interpolated::extrapolate) by at most
//! [`PROXY_LEAD_CAP_S`] when it is past them), swept against static geometry from where the body
//! is, and put back where it was afterwards. The drawn pose (interpolation's `VisualOffset`) and
//! anything that hit registration reads are never led: weapons, projectiles and the rest of the
//! prediction systems see the bodies where they were.
//!
//! Two bodies that the physics step moves settle a touch between them there: a car that the client
//! drives and another player's (VEH-17, [`Prediction::lead_contacts`](crate::Prediction::lead_contacts)).
//! Such a proxy is not stopped at the client's own body, and it goes through the step as it goes on
//! its way: one that stood still in each step would stop the car that brushes against it.
//!
//! The physics step of every predicted and re-simulated tick is led; of the prediction systems,
//! only those named with [`Prediction::lead_proxies_for`](crate::Prediction::lead_proxies_for).

use std::collections::BTreeMap;

use euc_ecs::{Entity, QueryState, With, World};
use euc_math::{DVec3, Quat, WorldPos};
use euc_physics::{
    BodyHandle, BodyKind, CharacterContact, Collider, PhysicsWorld, SceneQuery, ShapeRef,
    SweepShape, WorldTransform,
};

use crate::interp::{delta, sweep_bound, sweep_pose, LedPose, Sampler};
use crate::smooth::compose;
use crate::Predicted;

/// How far past its newest server state a led proxy runs on, at most: 200 ms (ruling (a)). A
/// design constant, never a setting.
pub const PROXY_LEAD_CAP_S: f32 = 0.2;

/// Where the client's prediction collides with remote proxies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProxyLeadMode {
    /// At the tick being stepped (ruling (a)): the shipped behaviour.
    #[default]
    Led,
    /// Led, swept against static geometry only: a proxy run on into the client's own pawn is
    /// left inside it. A test-faults comparator only.
    LedStaticsOnly,
    /// At the newest server pose, as before NETC-42. A test-faults comparator only.
    Newest,
    /// Out of prediction (option (c)): the remote proxies are moved out of reach for the step,
    /// so the predicted pawn meets no other pawn. A test-faults comparator only.
    Out,
}

/// For a predicted entity, the pose and the shape (as a collider would carry it) of the client's
/// own character a led proxy stops at, and the gap it stops short by (the character's skin, which
/// its controller keeps from others), or `None` when it is not one (the game's characters are
/// moved by queries and need no collider in the physics world). See
/// [`Prediction::lead_stops_at`](crate::Prediction::lead_stops_at).
pub type LeadStops = fn(&World, Entity) -> Option<(WorldTransform, Collider, f32)>;

/// Whether the physics step settles what happens between one of the client's own bodies that
/// [`LeadStops`] names and a led proxy: `(world, own, proxy)`. See
/// [`Prediction::lead_contacts`](crate::Prediction::lead_contacts).
pub type LeadContacts = fn(&World, Entity, Entity) -> bool;

/// How far below its pose a proxy is put in [`ProxyLeadMode::Out`].
const OUT_OF_REACH_M: f64 = 1000.0;

/// What leading has done since the prediction started (NETC-42).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProxyLeadStats {
    /// Times proxies were led (a physics step, or a named system, of one tick).
    pub leads: u64,
    /// Proxies posed, over all leads.
    pub posed: u64,
    /// Of those, run on past their newest state.
    pub ran_on: u64,
    /// Of those, stopped short of static geometry by the sweep.
    pub blocked: u64,
    /// Of those, stopped where they met one of the client's own bodies.
    pub met: u64,
}

/// A body's position and rotation.
type Pose = (WorldPos, Quat);

/// When proxies are led to, and what they meet.
#[derive(Clone, Copy)]
pub(crate) struct Lead {
    pub stops: Option<LeadStops>,
    pub contacts: Option<LeadContacts>,
    pub tick: u64,
    /// For the physics step.
    pub stepped: bool,
}

/// The led proxies' state between a lead and its return, with buffers reused.
#[derive(Default)]
pub(crate) struct ProxyLead {
    /// Sampled poses, reused.
    poses: Vec<LedPose>,
    /// The bodies led, where they were, and the kinematic target they had (the newest server
    /// pose, which sync in set), to put back.
    moved: Vec<(BodyHandle, Pose, Pose)>,
    /// The client's predicted entities.
    predicted: Option<QueryState<Entity, With<Predicted>>>,
    /// The client's own characters, which a led proxy stops at, reused.
    own: Vec<(Entity, WorldTransform, Collider, f32)>,
    /// Each entity's collider shape for the sweep, built once, by entity bits.
    shapes: BTreeMap<u64, (ShapeRef, SweepShape)>,
    pub(crate) stats: ProxyLeadStats,
    /// The last physics step's led poses: (entity, tick, pose), reused.
    pub(crate) last: Vec<(Entity, u64, Pose)>,
}

impl ProxyLead {
    /// Poses every remote proxy at `tick` (see the module), for the physics step when
    /// `stepped`. Nothing when already led, so a named system inside a led step is not led
    /// twice.
    pub(crate) fn forward(
        &mut self,
        world: &mut World,
        samplers: &mut [(&'static str, Box<dyn Sampler>)],
        lead: Lead,
    ) {
        let Lead {
            stops,
            contacts,
            tick,
            stepped,
        } = lead;
        if !self.moved.is_empty() {
            return;
        }
        let mode = mode();
        if mode == ProxyLeadMode::Newest || samplers.is_empty() {
            return;
        }
        self.poses.clear();
        for (_, sampler) in samplers.iter_mut() {
            let moving = stepped && contacts.is_some();
            sampler.leads_at(world, tick, PROXY_LEAD_CAP_S, moving, &mut self.poses);
        }
        if stepped {
            self.last.clear();
        }
        if self.poses.is_empty() {
            return;
        }
        self.stats.leads += 1;
        let poses = std::mem::take(&mut self.poses);
        let Some(mut physics) = world.remove_resource::<PhysicsWorld>() else {
            self.poses = poses;
            return;
        };
        self.own.clear();
        if mode == ProxyLeadMode::Led
            && let Some(stops) = stops
        {
            let predicted = self.predicted.get_or_insert_with(|| QueryState::new(world));
            for e in predicted.iter(world) {
                if let Some((wt, collider, gap)) = stops(world, e)
                    && Self::shape_for(&mut self.shapes, e, &collider)
                {
                    self.own.push((e, wt, collider, gap));
                }
            }
        }
        // The sweeps look at static geometry only, which posing the bodies does not change, so one
        // snapshot serves every proxy (NETC-62).
        let statics = physics.query_statics();
        for &LedPose {
            entity: e,
            pose: to,
            before,
        } in &poses
        {
            let Some(body) = physics.body_of(e) else {
                continue;
            };
            if physics.body_kind(body) != Some(BodyKind::Kinematic) {
                continue;
            }
            // The newest server pose: the target sync in gave the body, which the step would
            // move it to.
            let (Some(home), Some(target)) =
                (physics.body_pose(body), physics.kinematic_target(body))
            else {
                continue;
            };
            let settled = |own| contacts.is_some_and(|contacts| contacts(world, own, e));
            let led = match mode {
                ProxyLeadMode::Out => {
                    let p = target.0 .0;
                    (
                        WorldPos(DVec3::new(p.x, p.y - OUT_OF_REACH_M, p.z)),
                        target.1,
                    )
                }
                _ => {
                    let Some(collider) = world.get::<Collider>(e) else {
                        continue;
                    };
                    self.swept(&statics, e, collider, (target, to), settled)
                }
            };
            let moves = stepped && self.own.iter().any(|(own, ..)| settled(*own));
            if led == home && led == target && !moves {
                continue;
            }
            let put = if moves {
                // The step takes it the last tick of its way.
                let from = led.0.offset(delta(before.0, to.0));
                physics
                    .teleport_body(body, from, before.1)
                    .and_then(|()| physics.set_kinematic_target(body, led.0, led.1))
            } else {
                physics.teleport_body(body, led.0, led.1)
            };
            if put.is_ok() {
                self.moved.push((body, home, target));
                self.stats.posed += 1;
                if stepped {
                    self.last.push((e, tick, led));
                }
            }
        }
        world.insert_resource(physics);
        self.poses = poses;
    }

    /// The way from the newest server pose to the led one, swept with `e`'s collider against
    /// statics and the client's own bodies that are not `settled`; counts a run-on, a block and a
    /// meeting.
    fn swept(
        &mut self,
        statics: &SceneQuery,
        e: Entity,
        collider: &Collider,
        (from, to): (Pose, Pose),
        settled: impl Fn(Entity) -> bool,
    ) -> Pose {
        if !Self::shape_for(&mut self.shapes, e, collider) {
            return to;
        }
        let Some((_, shape)) = self.shapes.get(&e.to_bits()) else {
            return to;
        };
        self.stats.ran_on += u64::from(to != from);
        let (pose, blocked) = sweep_pose(statics, shape, collider, from, to);
        self.stats.blocked += u64::from(blocked);
        // It stops where it meets one of the client's own bodies, as the server's pawns stop
        // at each other: run on into the predicted pawn, it would push it back by the run-on.
        let step = delta(pose.0, from.0);
        let dist = step.length();
        if self.own.is_empty() || !dist.is_finite() || dist <= f32::EPSILON {
            return pose;
        }
        let dir = step / dist;
        let local = from.1.rotate(collider.local.translation);
        let origin = WorldPos(DVec3::new(
            from.0 .0.x + f64::from(local.x),
            from.0 .0.y + f64::from(local.y),
            from.0 .0.z + f64::from(local.z),
        ));
        let rot = compose(from.1, collider.local.rotation);
        let mut go = dist;
        for (own, wt, own_collider, gap) in &self.own {
            if settled(*own) {
                continue;
            }
            // Pawns that are not solid to each other do not stop on the server either (PHYS-37).
            if collider.character
                && own_collider.character
                && collider.contacts.with(own_collider.contacts) != CharacterContact::Solid
            {
                continue;
            }
            let Some((_, other)) = self.shapes.get(&own.to_bits()) else {
                continue;
            };
            let at_local = wt.rotation.rotate(own_collider.local.translation);
            let at = WorldPos(DVec3::new(
                wt.position.0.x + f64::from(at_local.x),
                wt.position.0.y + f64::from(at_local.y),
                wt.position.0.z + f64::from(at_local.z),
            ));
            let at_rot = compose(wt.rotation, own_collider.local.rotation);
            if let Some(d) = shape.cast_against(origin, rot, dir, go, other, at, at_rot) {
                go = go.min((d - gap.max(0.0)).max(0.0));
            }
        }
        if go >= dist {
            return pose;
        }
        self.stats.met += 1;
        let moved = dir * go;
        (
            WorldPos(DVec3::new(
                from.0 .0.x + f64::from(moved.x),
                from.0 .0.y + f64::from(moved.y),
                from.0 .0.z + f64::from(moved.z),
            )),
            pose.1,
        )
    }

    /// Builds `e`'s sweep shape for `collider` unless it has it; false when it cannot be swept.
    fn shape_for(
        shapes: &mut BTreeMap<u64, (ShapeRef, SweepShape)>,
        e: Entity,
        collider: &Collider,
    ) -> bool {
        let key = e.to_bits();
        if shapes.get(&key).is_some_and(|(s, _)| *s == collider.shape) {
            return true;
        }
        match sweep_bound(&collider.shape).and_then(|b| SweepShape::new(&b).ok()) {
            Some(built) => {
                shapes.insert(key, (collider.shape.clone(), built));
                true
            }
            None => false,
        }
    }

    /// Puts every led body back where it was, with the kinematic target it had; after the
    /// physics step (`stepped`), at that target, which the step would have moved it to.
    pub(crate) fn back(&mut self, world: &mut World, stepped: bool) {
        if self.moved.is_empty() {
            return;
        }
        if let Some(physics) = world.resource_mut::<PhysicsWorld>() {
            for &(body, home, target) in &self.moved {
                let home = if stepped { target } else { home };
                let put = physics
                    .teleport_body(body, home.0, home.1)
                    .and_then(|()| physics.set_kinematic_target(body, target.0, target.1));
                if let Err(e) = put {
                    tracing::warn!("netcode: a led proxy could not be put back: {e}");
                }
            }
        }
        self.moved.clear();
    }

    /// Drops the swept shapes of entities no longer in the world.
    pub(crate) fn prune(&mut self, world: &World) {
        self.shapes
            .retain(|&bits, _| Entity::from_bits(bits).is_some_and(|e| world.is_alive(e)));
    }
}

#[cfg(feature = "test-net")]
fn mode() -> ProxyLeadMode {
    crate::faults::proxy_lead()
}

#[cfg(not(feature = "test-net"))]
fn mode() -> ProxyLeadMode {
    ProxyLeadMode::Led
}
