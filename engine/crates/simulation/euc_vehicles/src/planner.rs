//! Where a list of inputs takes a vehicle, for a computer driver that weighs what to do (vehicles
//! spec, feature 15).
//!
//! [`predict_path`] runs [`step_vehicle`] at Reduced fidelity on a body that nothing else touches:
//! grip, gears, assists, damage and slopes are the simulation's own, and another vehicle, a wall and
//! whatever a chassis scrapes along are not seen. It writes nothing to the world.
//!
//! **Ground that moves.** The ground that a prediction reads is where it is now. A vehicle that a
//! truck or a lift carries is therefore stepped as if that stood still, and its poses are carried
//! along afterwards as if its carrier went on as it does: straight on or round at the same rate,
//! which throws the vehicle to the outside.
//! They are good only while the vehicle stays on it, and while the carrier neither brakes nor
//! speeds up.

use euc_ecs::{Entity, World};
use euc_math::{det, Vec3, WorldPos};
use euc_physics::{Collider, PhysicsWorld, PhysicsWorldDesc, QueryFilter, WorldTransform};

use crate::model::vec3;
use crate::net::{turn_of, turned_by};
use crate::plugin::{pairs, Half, Pairing};
use crate::ride::mounts;
use crate::wheels::{contact, finite, is_carrier, majority, Wheel};
use crate::{
    step_vehicle, CarriedGround, ChassisForces, ChassisKinematics, DamageEffects, ExternalVehicle,
    Fidelity, GearRequest, MovingGround, SurfaceGripTable, Vehicle, VehicleInput, VehicleModel,
    VehicleModels, VehicleRules, VehicleSettings, VehicleStepContext, Wheels, MAX_WHEELS,
};

/// How much of a tyre's patch slides once it holds next to no more.
const SLIDING: f32 = 0.9;

/// What carries a vehicle, and how it goes on.
#[derive(Clone, Copy)]
struct Carrier {
    ground: CarriedGround,
    /// How it turns about the vertical. How else it turns, as a raft that rocks, is not how it goes
    /// on turning.
    turns: Vec3,
    dynamic: bool,
}

impl Carrier {
    /// The body that more than half of the wheels on the ground stand on, if it moves and is no
    /// lighter than the vehicle.
    fn find(
        ctx: &VehicleStepContext<'_>,
        model: &VehicleModel,
        gravity: Vec3,
        chassis: &ChassisKinematics,
    ) -> Option<Self> {
        let turn = chassis.rotation;
        let mut on = [const { None }; MAX_WHEELS];
        for (index, (axle, mount)) in mounts(model.desc()).enumerate() {
            if ctx.damage.is_lost(index) {
                continue;
            }
            let axle = &model.desc().axles[axle];
            let wheel = Wheel {
                axle,
                radius_m: ctx.damage.radius_m(index, &axle.wheel),
                mount: turn.rotate(mount),
                up: turn.rotate(Vec3::Y),
                across: turn.rotate(Vec3::X),
            };
            on[index] = contact(ctx, Fidelity::Reduced, chassis, &wheel);
        }
        let grounded = on.iter().flatten().count();
        let body = majority(on.iter().flatten().map(|c| c.body), grounded)?;
        let (ground, dynamic) = match ctx.ground.and_then(|g| g.goes(body)) {
            Some((ground, inverse_mass)) => {
                if !is_carrier(inverse_mass, model.desc().chassis.mass_kg) {
                    return None;
                }
                (ground, true)
            }
            None => {
                let moved = ctx.query.body_move(body)?;
                let point = on.iter().flatten().find(|c| c.body == body)?.point;
                let centre = chassis.position.offset(point);
                let per_s = 1.0 / ctx.tick_dt;
                let ground = CarriedGround {
                    body,
                    linear: moved.carry(centre).relative_to(centre) * per_s,
                    angular: turn_of(moved.turn) * per_s,
                    centre,
                };
                (ground, false)
            }
        };
        let up = gravity.normalize_or_zero();
        let turns = up * ground.angular.dot(up);
        (finite(ground.linear) && finite(ground.angular)).then_some(Self {
            ground,
            turns,
            dynamic,
        })
    }

    /// How a body at `point` that goes at `linear` over it is thrown to the outside of its turn, as
    /// an acceleration.
    fn throws(&self, point: WorldPos, linear: Vec3) -> Vec3 {
        let round = self.turns.cross(point.relative_to(self.ground.centre));
        -self.turns.cross(self.ground.linear + round + linear * 2.0)
    }

    /// Where its centre is after `seconds`, turning by `turns`: its velocity turns with it.
    fn centre_after(&self, turns: Vec3, seconds: f32) -> WorldPos {
        let rate = turns.length();
        let axis = turns.normalize_or_zero();
        let linear = self.ground.linear;
        let along = axis * linear.dot(axis);
        // Half the turn, and how much shorter the chord is than the way round.
        let half = 0.5 * rate * seconds;
        let chord = if half.abs() > 1e-3 {
            det::sin(half) / half
        } else {
            1.0
        };
        let round = turned_by(axis * half).rotate(linear - along) * chord;
        self.ground.centre.offset((along + round) * seconds)
    }

    /// Where a place on it now is `seconds` later.
    fn later(&self, at: WorldTransform, seconds: f32) -> WorldTransform {
        let turn = turned_by(self.turns * seconds);
        let arm = turn.rotate(at.position.relative_to(self.ground.centre));
        WorldTransform {
            position: self.centre_after(self.turns, seconds).offset(arm),
            rotation: (turn * at.rotation).normalize_or_identity(),
        }
    }

    /// Where a place on it `seconds` ago is now.
    fn since(&self, at: WorldTransform, seconds: f32) -> WorldTransform {
        let turns = self.ground.angular;
        let back = turned_by(turns * seconds);
        let arm = back.rotate(at.position.relative_to(self.centre_after(turns, -seconds)));
        WorldTransform {
            position: self.ground.centre.offset(arm),
            rotation: (back * at.rotation).normalize_or_identity(),
        }
    }
}

/// A chassis on its own: its pushes, gravity and its own spin move it as physics would.
struct Body<'a> {
    model: &'a VehicleModel,
    gravity: Vec3,
    /// How much of the speed that gravity gives in a tick counts for the way in it: physics adds it
    /// a substep at a time.
    falls: f32,
    /// What its motion is seen from, if not from the world.
    on: Option<Carrier>,
    now: ChassisKinematics,
}

impl Body<'_> {
    /// The speed and the spin that `share` of `forces` give it.
    fn pushed(&self, forces: &ChassisForces, share: f32) -> [Vec3; 2] {
        let chassis = &self.model.desc().chassis;
        let centre = self.centre();
        let (mut push, mut twist) = (Vec3::ZERO, Vec3::ZERO);
        for (impulse, at) in forces.impulses() {
            push = push + *impulse;
            twist = twist + at.relative_to(centre).cross(*impulse);
        }
        let turn = self.now.rotation;
        let twist = turn.inverse().rotate(twist * share);
        [
            push * (share / chassis.mass_kg),
            turn.rotate(over(twist, vec3(chassis.inertia))),
        ]
    }

    fn centre(&self) -> WorldPos {
        let com = vec3(self.model.desc().chassis.com_offset);
        self.now.position.offset(self.now.rotation.rotate(com))
    }

    /// One tick, that starts with a push.
    fn go(&mut self, [push, spin]: [Vec3; 2], tick_dt: f32) {
        let chassis = &self.model.desc().chassis;
        let mut centre = self.centre();
        let now = &mut self.now;
        let fall = self.gravity * tick_dt;
        if let Some(on) = &self.on {
            now.linear = now.linear + on.throws(centre, now.linear) * tick_dt;
        }
        now.linear = now.linear + push + fall;
        let spins = now.angular + spin;
        now.angular = tumbled(now.rotation, spins, vec3(chassis.inertia), tick_dt);
        let ahead = fall * ((1.0 - self.falls) * tick_dt);
        centre = centre.offset(now.linear * tick_dt - ahead);
        now.rotation = (turned_by(now.angular * tick_dt) * now.rotation).normalize_or_identity();
        let com = vec3(chassis.com_offset);
        now.position = centre.offset(-now.rotation.rotate(com));
    }
}

fn over(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x / b.x, a.y / b.y, a.z / b.z)
}

/// The angular velocity after a tick in which nothing turns the body: its momentum stays, and what
/// it turns about does not. As physics has it, to the first order and with the momentum's size kept.
fn tumbled(rotation: euc_math::Quat, angular: Vec3, inertia: Vec3, tick_dt: f32) -> Vec3 {
    let local = rotation.inverse().rotate(angular);
    let had = Vec3::new(
        local.x * inertia.x,
        local.y * inertia.y,
        local.z * inertia.z,
    );
    let has = had - local.cross(had) * tick_dt;
    let size = has.dot(has);
    if size <= 0.0 {
        return angular;
    }
    let kept = has * (had.dot(had) / size).sqrt();
    rotation.rotate(over(kept, inertia))
}

fn is_whole(chassis: &ChassisKinematics) -> bool {
    let p = chassis.position.0;
    finite(chassis.linear)
        && finite(chassis.angular)
        && p.x.is_finite()
        && p.y.is_finite()
        && p.z.is_finite()
        && chassis.rotation.is_normalized()
}

/// Where a vehicle is after each of `inputs`, one pose for each, from how its chassis moves and its
/// wheels turn now. `physics` says how the world's bodies fall.
///
/// `ctx.dt` is how long each input is held: one tick, or two for half the cost. A vehicle is stepped
/// every tick all the same while a tyre slides, on a dynamic body that carries it, and if it is one
/// whose steps never cover two ticks at Reduced fidelity.
///
/// `ctx.ground` tells how the dynamic bodies move ([`MovingGround::new`]); without it they stand
/// still. None is pushed. See the module's words on what is not predicted.
///
/// `out` is emptied first, and it stays empty for a `ctx.dt` that is neither, for a start or a
/// gravity that is not a number, and for a vehicle whose numbers overflow on the way. With room for
/// all the poses, nothing is allocated.
///
/// One step is about 3 µs. A driver that weighs a few paths a few times a second should not do so
/// in the same tick as every other.
pub fn predict_path(
    ctx: &VehicleStepContext<'_>,
    model: &VehicleModel,
    physics: &PhysicsWorldDesc,
    chassis: &ChassisKinematics,
    wheels: &Wheels,
    inputs: &[VehicleInput],
    out: &mut Vec<WorldTransform>,
) {
    let start = (chassis, wheels);
    predict(ctx, model, physics, start, Stepped::Full, inputs, out);
}

/// How the vehicle that is predicted is stepped in the world.
#[derive(Clone, Copy)]
enum Stepped<'a> {
    Full,
    /// With what is left of a step to push it with, between the two ticks of that.
    Reduced(Option<&'a Half>),
}

fn predict(
    ctx: &VehicleStepContext<'_>,
    model: &VehicleModel,
    physics: &PhysicsWorldDesc,
    (chassis, wheels): (&ChassisKinematics, &Wheels),
    stepped: Stepped<'_>,
    inputs: &[VehicleInput],
    out: &mut Vec<WorldTransform>,
) {
    out.clear();
    let gravity = physics.gravity;
    let tick_dt = ctx.tick_dt;
    let ticks = [1u32, 2]
        .into_iter()
        .find(|ticks| (ctx.dt - *ticks as f32 * tick_dt).abs() <= 1e-3 * tick_dt);
    let Some(ticks) = ticks.filter(|_| tick_dt > 0.0 && finite(gravity) && is_whole(chassis))
    else {
        return;
    };
    let com = vec3(model.desc().chassis.com_offset);
    let carrier = Carrier::find(ctx, model, gravity, chassis);
    let yields = wheels.on_moving_ground() || carrier.is_some_and(|c| c.dynamic);
    let paired = !yields && pairs(model, tick_dt);

    let mut wheels = *wheels;
    let mut body = Body {
        model,
        gravity,
        falls: 0.5 + 0.5 / f32::from(physics.substeps.max(1)),
        on: carrier,
        now: *chassis,
    };
    if let Some(Carrier { ground, .. }) = &carrier {
        let now = &mut body.now;
        let centre = now.position.offset(now.rotation.rotate(com));
        let goes = ground.linear + ground.angular.cross(centre.relative_to(ground.centre));
        now.linear = now.linear - goes;
        now.angular = now.angular - ground.angular;
    }
    let half = match stepped {
        Stepped::Full => None,
        Stepped::Reduced(half) => half,
    };
    let half = half.and_then(|half| half.forces(chassis, com, tick_dt));
    // The pushes that are left of the last step, and for how many ticks.
    let mut left = half.map_or(([Vec3::ZERO; 2], 0), |half| (body.pushed(&half, 1.0), 1));
    let passed = left.1;
    if let Some(carrier) = &carrier {
        // With a half that waits, the step was that of two ticks, and one is over.
        let ago = wheels.step_s - passed as f32 * tick_dt;
        wheels.last = wheels.last.map(|at| carrier.since(at, ago));
    }
    let still = carrier.map(|c| {
        [CarriedGround {
            linear: Vec3::ZERO,
            angular: Vec3::ZERO,
            ..c.ground
        }]
    });
    let ground = still.as_ref().map(|still| MovingGround::still(still));
    let one = VehicleStepContext {
        ground,
        dt: tick_dt,
        ..*ctx
    };
    let two = VehicleStepContext {
        dt: 2.0 * tick_dt,
        ..one
    };
    for (index, input) in inputs.iter().enumerate() {
        let mut input = *input;
        for tick in 0..ticks {
            if left.1 == 0 {
                // Two inputs of a tick are not one of two, but that is how a Reduced vehicle is
                // stepped. A tyre that slides changes what it does too much within two ticks, and
                // a Reduced vehicle goes where that takes it.
                let both = match stepped {
                    Stepped::Full => {
                        ticks - tick == 2 && wheels.states().iter().all(|w| w.skid < SLIDING)
                    }
                    Stepped::Reduced(_) => true,
                };
                let (ctx, count) = if paired && both { (&two, 2) } else { (&one, 1) };
                let (reduced, now) = (Fidelity::Reduced, &body.now);
                let forces = step_vehicle(ctx, model, reduced, &input, now, &mut wheels);
                left = (body.pushed(&forces, 1.0 / count as f32), count);
                // Asked for once.
                input.gear_request = GearRequest::None;
            }
            body.go(left.0, tick_dt);
            left.1 -= 1;
        }
        if !is_whole(&body.now) {
            out.clear();
            return;
        }
        let place = WorldTransform {
            position: body.now.position,
            rotation: body.now.rotation,
        };
        out.push(match &carrier {
            Some(carrier) => carrier.later(place, ((index as u32 + 1) * ticks) as f32 * tick_dt),
            None => place,
        });
    }
}

/// [`predict_path`] for a vehicle in the world as it is between two ticks, by the rules it is
/// simulated with. Each input is held for `ticks`, 1 or 2.
///
/// False, with `out` empty, for a vehicle that no step moves: one that is Kinematic, that follows
/// what a server says, whose body is held or that has none yet.
pub fn predict_vehicle(
    world: &World,
    vehicle: Entity,
    inputs: &[VehicleInput],
    ticks: u32,
    out: &mut Vec<WorldTransform>,
) -> bool {
    out.clear();
    predict_in(world, vehicle, inputs, ticks, out).is_some()
}

fn predict_in(
    world: &World,
    vehicle: Entity,
    inputs: &[VehicleInput],
    ticks: u32,
    out: &mut Vec<WorldTransform>,
) -> Option<()> {
    let v = world.get::<Vehicle>(vehicle)?;
    let followed = world.get::<ExternalVehicle>(vehicle) == Some(&ExternalVehicle::Followed);
    if v.fidelity == Fidelity::Kinematic || followed {
        return None;
    }
    let model = world.resource::<VehicleModels>()?.get(v.model)?;
    let physics = world.resource::<PhysicsWorld>()?;
    let body = physics.body_of(vehicle)?;
    if physics.is_held_from_next_step(body) {
        return None;
    }
    let (position, rotation) = physics.body_pose(body)?;
    let (linear, angular) = physics.body_velocity(body)?;
    let chassis = ChassisKinematics {
        position,
        rotation,
        linear,
        angular,
        body: Some(body),
    };
    let wheels = world.get::<Wheels>(vehicle)?;
    let rules = world
        .get::<VehicleRules>(vehicle)
        .copied()
        .or_else(|| world.resource::<VehicleSettings>().map(VehicleRules::of))?;
    let desc = physics.desc();
    let tick_dt = desc.tick_dt();
    let query = physics.query();
    let ctx = VehicleStepContext {
        query: &query,
        filter: QueryFilter::default()
            .layers(desc.matrix.row(world.get::<Collider>(vehicle)?.layer)),
        materials: &desc.materials,
        surfaces: world.resource::<SurfaceGripTable>()?,
        tyres: rules.tyre_model,
        wetness: rules.wetness,
        substeps: rules.substeps,
        assists: rules.assists,
        damage: DamageEffects::in_world(world, vehicle, model),
        ground: Some(MovingGround::new(physics, &[])),
        dt: ticks as f32 * tick_dt,
        tick_dt,
    };
    let stepped = match world.get::<Pairing>(vehicle) {
        Some(pairing) if v.fidelity == Fidelity::Reduced => Stepped::Reduced(pairing.waiting()),
        _ => Stepped::Full,
    };
    predict(&ctx, model, desc, (&chassis, wheels), stepped, inputs, out);
    (out.len() == inputs.len()).then_some(())
}
