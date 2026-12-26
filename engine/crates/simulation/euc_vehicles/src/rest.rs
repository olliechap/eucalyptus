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

use crate::hull::is_wet;
use crate::model::vec3;
use crate::ride::mounts;
use crate::wheels::{array, contact, Wheel, Wheels};
use crate::{
    ChassisKinematics, DamageEffects, Fidelity, GearRequest, VehicleInput, VehicleModel,
    VehicleRules, VehicleStepContext, MAX_WHEELS,
};

/// A vehicle that moves less than this stands: in m/s, and in rad/s.
const STILL: f32 = 0.02;
/// A vehicle with a wheel that turns faster does not stand, in rad/s: an engine that idles in gear
/// turns a free one at some 7. One in the air is stopped when its vehicle rests.
const TURNS: f32 = 10.0;
/// How long it stands before it rests.
const STILL_S: f32 = 1.0;
/// For how much of that all it rests on has been as it is, at least.
const SAME_S: f32 = 0.5;
/// The vehicles that are due ask on the same ticks, so that those that touch can sleep together.
const ASKS_EVERY: u64 = 8;
/// The ground under a wheel is where it was within this.
const MOVED_M: f32 = 1e-3;
/// A vehicle goes on as it stood while its speed is the same within this: in m/s, and in rad/s. A
/// load of 40 kg taken off a car's roof is more, a tick later.
const SAME_SPEED: f32 = 5e-3;
/// Its engine turns as it did within this, in rad/s: 10 rpm.
const SAME_ENGINE: f32 = 1.0;

/// How long a vehicle has stood still, and what it rests on once it does. The plugin gives one to
/// each vehicle that stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rest {
    pub ticks: u16,
    /// As it was when it had stood for a while, and then as it was when it was put to sleep.
    pub held: Option<Held>,
    pub sleep: Asked,
}

/// What a vehicle's body has been asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum Asked {
    #[default]
    Nothing,
    /// To sleep, in the last step.
    Now,
    /// It does.
    Sleeps,
}

impl Component for Rest {}

impl Rest {
    /// Whether what it stands on is to be looked at, to be compared with once it is due.
    pub fn looks(&self, tick_dt: f32) -> bool {
        self.held.is_none() && f32::from(self.ticks) * tick_dt >= STILL_S - SAME_S
    }

    /// Whether it has stood for long enough.
    pub fn is_due(&self, tick_dt: f32) -> bool {
        self.held.is_some() && f32::from(self.ticks) * tick_dt >= STILL_S
    }

    /// It has stood for long enough, but something changed: it looks again, and is due after as long
    /// as that has to last.
    pub fn again(tick_dt: f32) -> Self {
        Self {
            ticks: ((STILL_S - SAME_S) / tick_dt).ceil() as u16,
            ..Self::default()
        }
    }

    /// Whether those that are due ask on this tick.
    pub fn asks(tick: u64) -> bool {
        tick.is_multiple_of(ASKS_EVERY)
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
    engine_rad_s: f32,
}

impl Held {
    /// How it goes on when it wakes.
    pub fn velocity(&self) -> [Vec3; 2] {
        self.velocity.map(vec3)
    }

    /// Whether a step reads the same in both.
    fn agrees(&self, now: &Self) -> bool {
        let same = self.input == now.input
            && self.fidelity == now.fidelity
            && self.model == now.model
            && self.damage == now.damage
            && self.rules == now.rules;
        let mut both = self.ground.iter().zip(&now.ground);
        same && both.all(|(was, is)| match (was, is) {
            (Some(was), Some(is)) => {
                was.grip == is.grip && (was.compression_m - is.compression_m).abs() < MOVED_M
            }
            (None, None) => true,
            _ => false,
        })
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
    pub wheels: &'a Wheels,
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
    let rest = world.get::<Rest>(vehicle)?;
    let held = rest.held.filter(|_| rest.sleep != Asked::Nothing)?;
    let physics = world.resource::<PhysicsWorld>()?;
    is_at_rest(physics, physics.body_of(vehicle)?).then(|| {
        let [linear, angular] = held.velocity();
        Velocity { linear, angular }
    })
}

/// Whether a vehicle has stood where its last step saw it, `before`, and nothing asks it to go. By
/// how it moved and not by its velocity, which physics leaves at a part of a tick's fall.
pub(crate) fn stands(
    chassis: &ChassisKinematics,
    before: &Wheels,
    input: &VehicleInput,
    damage: &DamageEffects,
) -> bool {
    // A wheel that has come off runs down like one in the air, and is not waited for.
    let mut wheels = before.states().iter().enumerate();
    let drivetrain = before.drivetrain();
    moved(chassis, before).is_some_and(|by| by.iter().all(|by| by.length() < STILL))
        && input.sanitised().throttle == 0.0
        && drivetrain.shift_left_s <= 0.0
        && drivetrain.asked == GearRequest::None
        && wheels.all(|(index, w)| damage.is_lost(index) || w.spin_rad_s.abs() < TURNS)
}

/// How fast it moved and turned since its last step, by where it is.
fn moved(chassis: &ChassisKinematics, before: &Wheels) -> Option<[Vec3; 2]> {
    let last = before.last.filter(|_| before.step_s > 0.0)?;
    let by = chassis.position.relative_to(last.position);
    let turned = chassis.rotation * last.rotation.inverse();
    let turned = Vec3::new(turned.x, turned.y, turned.z) * (2.0 * turned.w.signum());
    Some([by, turned].map(|by| by * before.step_s.recip()))
}

fn same_speed(was: [[f32; 3]; 2], is: [[f32; 3]; 2]) -> bool {
    let mut both = was.into_iter().zip(is);
    both.all(|(was, is)| (vec3(was) - vec3(is)).length() < SAME_SPEED)
}

impl Resting<'_> {
    /// What it would rest on here. Nothing where a wheel stands on ground that moves, or that can,
    /// and nothing for a hull that touches water.
    pub fn hold(&self) -> Option<Held> {
        // Water moves without a word to physics.
        if is_wet(self.ctx.water.as_ref(), self.model.desc(), self.chassis) {
            return None;
        }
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
            engine_rad_s: self.wheels.drivetrain().engine_rad_s,
        })
    }

    /// What it would rest on here, if it has stood as it does now since `held`. What changed in the
    /// meantime may not have moved it yet, and once it sleeps nothing would tell.
    pub fn still(&self, held: &Held) -> Option<Held> {
        let now = self.hold()?;
        let same = held.agrees(&now)
            && same_speed(held.velocity, now.velocity)
            && (held.engine_rad_s - now.engine_rad_s).abs() < SAME_ENGINE;
        same.then_some(now)
    }

    /// Whether everything is as it was when it came to rest.
    pub fn rests(&self, held: &Held) -> bool {
        let same = held.input == *self.input
            && held.fidelity == self.fidelity
            && held.model == self.model.hash()
            && held.damage == self.ctx.damage
            && held.rules == self.rules;
        same && self.hold().is_some_and(|now| held.agrees(&now))
    }
}
