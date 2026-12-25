//! Parked vehicles that sleep. Wheels push the chassis on every tick, so its body never sleeps by
//! itself. A vehicle that has stood still for a while stops stepping instead, its body is put to
//! sleep, and its wheels stay as they are.
//!
//! Physics wakes the body when something touches it, leaves it, pushes it or moves it. It knows
//! nothing of the ground, since wheels are rays and not contacts, nor of what the step reads. So a
//! vehicle at rest looks under each wheel on every tick, with the ray a Reduced one casts, and wakes
//! when anything there or in what the step reads is not as it was.

use euc_ecs::{Component, Entity, World};
use euc_math::Vec3;
use euc_physics::{BodyHandle, BodyKind, PhysicsWorld, Velocity};
use serde::{Deserialize, Serialize};

use crate::model::vec3;
use crate::ride::mounts;
use crate::wheels::{array, contact, Wheel, Wheels};
use crate::{
    ChassisKinematics, DamageEffects, Fidelity, VehicleInput, VehicleModel, VehicleRules,
    VehicleStepContext, MAX_WHEELS,
};

/// A vehicle that moves less than this stands: in m/s, and in rad/s.
const STILL: f32 = 0.02;
/// How long it stands before it rests.
const STILL_S: f32 = 1.0;
/// The ground under a wheel is where it was within this.
const MOVED_M: f32 = 1e-3;

/// How long a vehicle has stood still, and what it rests on once it does. The plugin gives one to
/// each vehicle that stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rest {
    pub ticks: u16,
    pub held: Option<Held>,
}

impl Component for Rest {}

impl Rest {
    pub fn is_due(&self, tick_dt: f32) -> bool {
        self.held.is_none() && f32::from(self.ticks) * tick_dt >= STILL_S
    }
}

/// All that holds a vehicle at rest where it is, besides its body and its wheels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Held {
    input: VehicleInput,
    fidelity: Fidelity,
    model: u64,
    damage: DamageEffects,
    rules: VehicleRules,
    ground: [Option<Footing>; MAX_WHEELS],
    /// Its velocity as it stood, linear and angular: physics leaves a body that is held up at a part
    /// of a tick's fall, and its dampers go by that.
    velocity: [[f32; 3]; 2],
}

impl Held {
    /// How it goes on when it wakes.
    pub fn velocity(&self) -> [Vec3; 2] {
        self.velocity.map(vec3)
    }
}

/// What is under a wheel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Footing {
    compression_m: f32,
    grip: f32,
}

/// What a vehicle at rest is compared by.
pub(crate) struct Resting<'a> {
    pub physics: &'a PhysicsWorld,
    pub ctx: &'a VehicleStepContext<'a>,
    pub model: &'a VehicleModel,
    pub fidelity: Fidelity,
    pub input: &'a VehicleInput,
    pub rules: VehicleRules,
    pub chassis: &'a ChassisKinematics,
}

/// Whether a body is at rest. One that was put to sleep but touches what is awake still moves.
pub(crate) fn is_at_rest(physics: &PhysicsWorld, body: BodyHandle) -> bool {
    physics.is_sleeping(body) == Some(true)
        && physics.body_velocity(body) == Some((Vec3::ZERO, Vec3::ZERO))
}

/// How a parked vehicle that sleeps goes on when it wakes, for whoever steps it from here as if it
/// were awake: a client that predicts it. `None` for one that is awake.
///
/// It is no motion. Physics leaves a body that its wheels hold up at a part of a tick's fall, which
/// the dampers go by; from a standstill it would dip by some 3 mm.
pub fn velocity_on_waking(world: &World, vehicle: Entity) -> Option<Velocity> {
    let held = world.get::<Rest>(vehicle)?.held?;
    let physics = world.resource::<PhysicsWorld>()?;
    is_at_rest(physics, physics.body_of(vehicle)?).then(|| {
        let [linear, angular] = held.velocity();
        Velocity { linear, angular }
    })
}

/// Whether a vehicle has stood where its last step saw it, `before`, and nothing asks it to go. By
/// how it moved and not by its velocity, which physics leaves at a part of a tick's fall.
pub(crate) fn stands(chassis: &ChassisKinematics, before: &Wheels, input: &VehicleInput) -> bool {
    let (Some(last), step_s) = (before.last, before.step_s) else {
        return false;
    };
    let turned = chassis.rotation * last.rotation.inverse();
    let half = Vec3::new(turned.x, turned.y, turned.z).length();
    chassis.position.relative_to(last.position).length() < STILL * step_s
        && 2.0 * half < STILL * step_s
        && input.sanitised().throttle == 0.0
}

impl Resting<'_> {
    /// What it would rest on here. Nothing where a wheel stands on ground that moves, or that can.
    pub fn hold(&self) -> Option<Held> {
        let mut ground = [None; MAX_WHEELS];
        let (desc, turn) = (self.model.desc(), self.chassis.rotation);
        for (index, ((axle, mount), slot)) in mounts(desc).zip(&mut ground).enumerate() {
            if self.ctx.damage.is_lost(index) {
                continue;
            }
            let axle = &desc.axles[axle];
            let wheel = Wheel {
                axle,
                radius_m: self.ctx.damage.radius_m(index, &axle.wheel),
                mount: turn.rotate(mount),
                up: turn.rotate(Vec3::Y),
                across: turn.rotate(Vec3::X),
            };
            let Some(found) = contact(self.ctx, Fidelity::Reduced, self.chassis, &wheel) else {
                continue;
            };
            let stands = self.physics.body_kind(found.body) != Some(BodyKind::Dynamic)
                && found.ground == Vec3::ZERO;
            if !stands {
                return None;
            }
            *slot = Some(Footing {
                compression_m: found.compression_m,
                grip: self
                    .ctx
                    .surfaces
                    .get(found.surface)
                    .grip_at(self.ctx.wetness),
            });
        }
        Some(Held {
            input: *self.input,
            fidelity: self.fidelity,
            model: self.model.hash(),
            damage: self.ctx.damage,
            rules: self.rules,
            ground,
            velocity: [self.chassis.linear, self.chassis.angular].map(array),
        })
    }

    /// Whether everything is as it was when it came to rest.
    pub fn rests(&self, held: &Held) -> bool {
        let same = held.input == *self.input
            && held.fidelity == self.fidelity
            && held.model == self.model.hash()
            && held.damage == self.ctx.damage
            && held.rules == self.rules;
        same && self.hold().is_some_and(|now| {
            let mut both = held.ground.iter().zip(&now.ground);
            both.all(|(was, is)| match (was, is) {
                (Some(was), Some(is)) => {
                    was.grip == is.grip && (was.compression_m - is.compression_m).abs() < MOVED_M
                }
                (None, None) => true,
                _ => false,
            })
        })
    }
}
