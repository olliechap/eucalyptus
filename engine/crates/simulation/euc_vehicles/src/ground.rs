//! Ground that moves by itself: a truck's bed, a raft, a plank (VEH-16).
//!
//! A wheel on a dynamic body feels how fast it moves where it touches, and pushes on it as hard as
//! the body pushes back. The push is given over a tick, so it must not be more than the tick can
//! take: a body of 10 kg under a wheel that carries a quarter of a car would be shot away. It is
//! therefore bounded by the mass of the pair, the chassis' and the body's together.
//!
//! **Held bodies.** The same 10 kg lying on a road carry the whole car, since the road holds them.
//! Physics alone knows what holds a body, so a step sees it from what the last push did
//! ([`Stood::held`]): of the speed the wheels' pushes should have given the body, the part that is
//! missing after physics' step was held by something else. As much of the last load as was held is
//! there again, and the pair's own mass bounds what comes on top.

use euc_math::{Vec3, WorldPos};
use euc_physics::{BodyHandle, BodyMotion, PhysicsWorld, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::model::vec3;
use crate::wheels::{array, finite};
use crate::{CarriedGround, ChassisForces, WheelState, Wheels, MAX_WHEELS};

/// On how many dynamic bodies one vehicle's wheels can stand and remember it. A wheel on one more
/// is every tick as if it had just come onto it.
pub(crate) const MAX_STOOD: usize = 4;
/// A push that should have changed a speed by less says nothing about what holds the body.
const LEAST_PUSH_MPS: f32 = 1e-4;
/// A body that went this much faster than it moves, or turned that much, was put there.
const FASTER_MPS: f32 = 1.0;

/// The dynamic bodies that the coming physics step moves, as a vehicle's step reads them. Without
/// it, and for a body it does not have, a dynamic body is ground that stands still and weighs
/// without end.
#[derive(Clone, Copy)]
pub struct MovingGround<'a> {
    /// `None`: nothing is pushed.
    physics: Option<&'a PhysicsWorld>,
    /// How many wheels stood on each body after the last tick, in body order.
    stood: &'a [(BodyHandle, u32)],
    /// What something else moves, by body. With any of it, no body is pushed.
    carried: Option<&'a [CarriedGround]>,
}

impl<'a> MovingGround<'a> {
    /// `stood` says of each body how many vehicles' wheels stood on it after the last tick, in
    /// body order: they share what it can take.
    ///
    /// Only for a physics world that is about to step every one of its bodies: one that steps some
    /// ([`PhysicsWorld::step_subset`]) leaves the others where they are, and must not have them
    /// pushed.
    pub fn new(physics: &'a PhysicsWorld, stood: &'a [(BodyHandle, u32)]) -> Self {
        Self {
            physics: Some(physics),
            stood,
            carried: None,
        }
    }

    /// For a physics world whose bodies something else moves: `carried`, in body order, says how
    /// those move that do. A wheel rolls on them as on a lift, and nothing is pushed.
    pub fn carried(physics: &'a PhysicsWorld, carried: &'a [CarriedGround]) -> Self {
        Self {
            physics: Some(physics),
            stood: &[],
            carried: Some(carried),
        }
    }

    /// The same without the physics world, which nothing carried asks.
    pub(crate) fn still(carried: &'a [CarriedGround]) -> Self {
        Self {
            physics: None,
            stood: &[],
            carried: Some(carried),
        }
    }

    /// How fast a body that something else moves goes at `point`.
    pub(crate) fn carries(&self, body: BodyHandle, point: WorldPos) -> Option<Vec3> {
        let carried = self.carried?;
        let at = carried.binary_search_by_key(&body, |c| c.body).ok()?;
        let ground = &carried[at];
        let velocity = ground.linear + ground.angular.cross(point.relative_to(ground.centre));
        finite(velocity).then_some(velocity)
    }

    /// How a body moves, and its inverse mass along each axis: 0 for what something else moves.
    pub(crate) fn goes(&self, body: BodyHandle) -> Option<(CarriedGround, Vec3)> {
        if let Some(carried) = self.carried {
            let at = carried.binary_search_by_key(&body, |c| c.body).ok()?;
            return Some((carried[at], Vec3::ZERO));
        }
        let motion = self.motion(body)?;
        let ground = CarriedGround {
            body,
            linear: motion.linear,
            angular: motion.angular,
            centre: motion.centre_of_mass,
        };
        Some((ground, motion.inverse_mass))
    }

    pub(crate) fn motion(&self, body: BodyHandle) -> Option<BodyMotion> {
        if self.carried.is_some() {
            return None;
        }
        self.physics?.body_motion(body)
    }

    pub(crate) fn stood_on(&self, body: BodyHandle) -> u32 {
        self.stood
            .binary_search_by_key(&body, |(body, _)| *body)
            .map_or(0, |at| self.stood[at].1)
    }
}

/// A dynamic body that some of a vehicle's wheels stood on in the last step.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stood {
    pub body: BodyHandle,
    /// Where it was.
    at: WorldTransform,
    /// How it moved then ([`Stood::moved`]), and what the pushes of all vehicles added to the
    /// velocity that physics gave for it. Until [`Pushed::keep`] that is less that velocity.
    moved: [[f32; 3]; 2],
    given: [[f32; 3]; 2],
    /// Its velocity as the dampers feel it ([`Stood::feel`]).
    felt: [[f32; 3]; 2],
}

impl Stood {
    /// `had` is how physics says it moves, `motion` how it did.
    pub fn new(body: BodyHandle, had: [Vec3; 2], motion: &BodyMotion) -> Self {
        Self {
            body,
            at: WorldTransform {
                position: motion.position,
                rotation: motion.rotation,
            },
            moved: [motion.linear, motion.angular].map(array),
            given: had.map(|had| array(-had)),
            felt: [motion.linear, motion.angular].map(array),
        }
    }

    /// Follows how the body moves, from `before`, by `share` of the difference.
    ///
    /// A damper goes by the speed at the start of a tick. On a light body the dampers of a few cars
    /// answer a change of its speed with more than turns it round within the tick, and so the next
    /// one is larger. They feel as much of a change as they would if the body answered at once.
    pub fn feel(&mut self, before: &Stood, share: f32) {
        for (felt, was) in self.felt.iter_mut().zip(before.felt.map(vec3)) {
            *felt = array(was + (vec3(*felt) - was) * share);
        }
    }

    /// The speed that the dampers feel at `point`.
    pub fn felt_at(&self, now: &BodyMotion, point: WorldPos) -> Vec3 {
        let [linear, angular] = self.felt.map(vec3);
        linear + angular.cross(point.relative_to(now.centre_of_mass))
    }

    /// The share of the last push along `along` at `point` that something else held, 0 to 1.
    ///
    /// `own_mps` is the speed that one wheel's push gave the body there by itself. Where the wheels'
    /// pushes cancel each other to less, what is left of them says as much less about what holds.
    pub fn held(&self, now: &BodyMotion, point: WorldPos, along: Vec3, own_mps: f32) -> f32 {
        let arm = point.relative_to(now.centre_of_mass);
        let speed = |[linear, angular]: [Vec3; 2]| (linear + angular.cross(arm)).dot(along);
        let pushed = speed(self.given.map(vec3));
        if pushed.is_nan() || pushed.abs() < LEAST_PUSH_MPS {
            return 0.0;
        }
        let changed = speed([now.linear, now.angular]) - speed(self.moved.map(vec3));
        let held = 1.0 - changed / pushed;
        if held.is_nan() {
            0.0
        } else {
            held.clamp(0.0, 1.0) * (pushed.abs() / own_mps.abs().max(LEAST_PUSH_MPS)).min(1.0)
        }
    }

    /// `now` with the velocity at which the body really went since. A light body between a wheel
    /// and a road stays where it is while the solver leaves it any speed up to metres a second.
    ///
    /// `None` if it was put somewhere: it went faster than it moves or moved.
    pub fn moved(&self, now: &BodyMotion, since_s: f32) -> Option<BodyMotion> {
        let turn = now.rotation * self.at.rotation.inverse();
        let turn = if turn.w < 0.0 { -2.0 } else { 2.0 } * Vec3::new(turn.x, turn.y, turn.z);
        let went = BodyMotion {
            linear: self.carried(now, now.centre_of_mass) * (1.0 / since_s),
            angular: turn * (1.0 / since_s),
            ..*now
        };
        // Neither as it moves now nor as it went before.
        let [linear, angular] = self.moved.map(vec3);
        let within = |went: Vec3, now: Vec3, before: Vec3| {
            went.length() <= now.length().max(before.length()) + FASTER_MPS
        };
        (within(went.linear, now.linear, linear) && within(went.angular, now.angular, angular))
            .then_some(went)
    }

    /// How far the body has carried `point` since.
    pub fn carried(&self, now: &BodyMotion, point: WorldPos) -> Vec3 {
        let local = now
            .rotation
            .inverse()
            .rotate(point.relative_to(now.position));
        point.relative_to(self.at.position.offset(self.at.rotation.rotate(local)))
    }
}

/// Gives every chassis its impulses, and each body its wheels stand on the opposite of theirs.
/// `forces` are of all the vehicles that stepped, in entity order (module invariant 4), and go to
/// physics between two of its steps.
pub fn push_vehicles<'a>(
    physics: &mut PhysicsWorld,
    forces: impl Iterator<Item = (BodyHandle, &'a ChassisForces)>,
) -> Pushed {
    for (body, forces) in forces {
        for ((impulse, at), ground) in forces.impulses().iter().zip(forces.grounds()) {
            // The bodies were there when their poses were read, and the step answers only with
            // numbers.
            let _ = physics.apply_impulse(body, *impulse, *at);
            if let Some(ground) = ground {
                let _ = physics.apply_impulse(*ground, -*impulse, *at);
            }
        }
    }
    Pushed(())
}

/// All vehicles have pushed, and the next physics step has not run: what [`push_vehicles`] answers.
#[must_use = "each vehicle's wheels must keep what the pushes did"]
pub struct Pushed(());

impl Pushed {
    /// Keeps in a vehicle's wheels how fast the pushes left the bodies they stand on. The next step
    /// tells by it what holds those.
    pub fn keep(&self, physics: &PhysicsWorld, wheels: &mut Wheels) {
        for stood in wheels.stood.iter_mut().flatten() {
            if let Some((linear, angular)) = physics.body_velocity(stood.body) {
                let less = stood.given.map(vec3);
                stood.given = [linear + less[0], angular + less[1]].map(array);
            }
        }
    }
}

/// What a wheel does on a dynamic body.
#[derive(Clone, Copy)]
pub(crate) struct Yielding {
    pub body: BodyHandle,
    pub motion: BodyMotion,
    /// As a push is shared by the wheels on the body.
    pub sharers: f32,
    pub stood: Option<Stood>,
    /// This wheel stood on it in the last step.
    pub was_on: bool,
    /// Its place in the wheels' memory, from 1; 0 for none.
    pub slot: u8,
}

impl Yielding {
    /// The mass the body puts against one wheel's push along `along` at `point`, and the share
    /// of the last push there that was held. This wheel's part of that push was `last_n` for `dt`.
    pub fn answers(&self, point: WorldPos, along: Vec3, last_n: f32, dt: f32) -> (f32, f32) {
        let alone = self.motion.yields_at(point, along);
        let yields = alone * self.sharers;
        let kg = if yields > 0.0 {
            1.0 / yields
        } else {
            f32::INFINITY
        };
        let held = self.stood.map_or(0.0, |stood| {
            stood.held(&self.motion, point, along, last_n * dt * alone)
        });
        (kg, held)
    }

    /// The load this wheel put on it in the last step, and its tyre's force.
    pub fn last_n(&self, state: &WheelState) -> f32 {
        if self.was_on {
            state.load_n
        } else {
            0.0
        }
    }

    pub fn last_force(&self, state: &WheelState) -> [f32; 2] {
        if self.was_on {
            state.force_n
        } else {
            [0.0; 2]
        }
    }

    /// How far it has carried the place `point` since the last step, if the wheels were on it.
    pub fn carried(&self, point: WorldPos) -> Option<Vec3> {
        self.stood.map(|stood| stood.carried(&self.motion, point))
    }
}

/// Two masses pushed apart.
pub(crate) fn pair_kg(chassis: f32, ground: f32) -> f32 {
    1.0 / (1.0 / chassis + 1.0 / ground)
}

/// Which of a vehicle's remembered bodies each wheel stands on, 1 for the first; 0 for none.
pub(crate) type Slots = [u8; MAX_WHEELS];
