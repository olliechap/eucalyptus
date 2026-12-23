//! The wheels: where each touches the ground, what its suspension carries and what its tyre
//! holds (vehicles spec, Tick pipeline; module decision VEH-D1).
//!
//! [`step_wheels`] is a pure function of the model, the input, the chassis' motion, the query
//! snapshot and the wheels' own state (module invariant 1). It writes nothing to physics: it
//! answers with one impulse per wheel, which `vehicles.simulate` applies in entity order.
//!
//! **Standstill.** A tyre's patch bends before it slides. Each wheel keeps how far, along and
//! across ([`WheelState::deflection_m`]), and the slip its tyre model is asked about is that bend
//! over the relaxation length. Rolling, the bend settles to the slip in one relaxation length;
//! standing, it is a spring, so a parked vehicle holds on a slope at a fixed bend instead of
//! creeping. A step measures how far the patch really went from the chassis' last pose, which
//! [`Wheels`] keeps: the velocity at a tick's edge is not the mean over the tick, and under
//! gravity the difference alone would walk a parked car along its slope.

use euc_ecs::Component;
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, MaterialTable, PhysicsMaterialId, QueryFilter, Ray, SceneQuery, ShapeRef,
    SurfaceType, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::desc::{AxleDesc, SuspensionDesc, TyreParams};
use crate::model::VehicleModel;
use crate::tyre::{TyreContext, TyreModel};
use crate::tyre_models::{friction_limit, normalised_slip, FULL_SLIDE};
use crate::{Fidelity, SurfaceGripTable, TyreModelKind, VehicleInput, MAX_WHEELS};

/// A hit whose surface is steeper than this against the suspension (its cosine) is a wall the
/// wheel's side brushes, not ground under it.
const GROUND_COSINE: f32 = 0.2;
/// The bend's own damping fades out by this speed; faster, rolling damps it.
const STANDSTILL_MPS: f32 = 2.0;
/// The most that the motion since the last step may differ from the velocity and still be read as
/// the patch's own. Past it the chassis hit something or was put elsewhere.
const LARGEST_DRIFT_MPS: f32 = 1.0;
/// A sliding wheel counts as rolling at least this fast, so that its slip is a number.
const LEAST_ROLLING_MPS: f32 = 0.1;
/// The shortest relaxation length used, so that a description's 0 is stiff and not endless.
const LEAST_RELAXATION_M: f32 = 0.02;

/// One wheel after a step. [`WheelState::deflection_m`] carries over to the next; the rest says
/// what the step found, for telemetry, effects and drawing the wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WheelState {
    /// How far the contact patch is bent against the wheel, along and across, in metres.
    pub deflection_m: [f32; 2],
    /// How far the suspension is compressed from its rest length.
    pub compression_m: f32,
    /// What presses the wheel on the ground, along the ground's normal.
    pub load_n: f32,
    /// The tyre's force along the wheel and across it, in newtons.
    pub force_n: [f32; 2],
    /// Slip ratio, and the tangent of the slip angle.
    pub slip: [f32; 2],
    pub grounded: bool,
    pub surface: SurfaceType,
    /// The middle of the contact patch from the chassis body's origin, in world axes.
    pub point: [f32; 3],
    /// The ground's normal there.
    pub normal: [f32; 3],
}

/// Every wheel of one vehicle, axle by axle, left before right. The plugin adds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wheels {
    count: u8,
    states: [WheelState; MAX_WHEELS],
    /// Where the chassis stood in the last step.
    last: Option<WorldTransform>,
}

impl Component for Wheels {}

impl Wheels {
    /// The wheels the last step had; none before the first.
    pub fn states(&self) -> &[WheelState] {
        &self.states[..usize::from(self.count).min(MAX_WHEELS)]
    }

    pub fn grounded(&self) -> usize {
        self.states().iter().filter(|w| w.grounded).count()
    }
}

/// How the chassis body moves at the start of a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChassisKinematics {
    /// The body's origin.
    pub position: WorldPos,
    pub rotation: Quat,
    /// The velocity of the centre of mass, as physics reports it.
    pub linear: Vec3,
    pub angular: Vec3,
    /// The body, for the wheels to look past.
    pub body: Option<BodyHandle>,
}

/// What a step reads beside the vehicle.
#[derive(Clone, Copy)]
pub struct WheelStepContext<'a> {
    /// The last published snapshot (module invariant 3).
    pub query: &'a SceneQuery,
    /// What the wheels roll on: usually the layers the chassis collides with.
    pub filter: QueryFilter,
    pub materials: &'a MaterialTable,
    pub surfaces: &'a SurfaceGripTable,
    /// `vehicles.tyre_model`. A Reduced vehicle asks the Magic Formula's table instead of it.
    pub tyres: TyreModelKind,
    /// 0 dry to 1 soaked.
    pub wetness: f32,
    pub dt: f32,
}

/// One impulse per wheel on the ground.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChassisForces {
    count: u8,
    impulses: [(Vec3, WorldPos); MAX_WHEELS],
}

impl ChassisForces {
    /// Each impulse in newton seconds and where on the chassis it acts, in wheel order.
    pub fn impulses(&self) -> &[(Vec3, WorldPos)] {
        &self.impulses[..usize::from(self.count)]
    }

    fn push(&mut self, impulse: Vec3, at: WorldPos) {
        self.impulses[usize::from(self.count)] = (impulse, at);
        self.count += 1;
    }
}

/// Where a wheel touches.
struct Contact {
    compression_m: f32,
    /// From the chassis' origin, in world axes, in the wheel's middle plane.
    point: Vec3,
    normal: Vec3,
    /// How fast the ground itself moves there.
    ground: Vec3,
    surface: SurfaceType,
}

/// One wheel's place on the chassis this tick, in world axes from the chassis' origin.
struct Wheel<'a> {
    axle: &'a AxleDesc,
    /// Where the suspension meets the chassis.
    mount: Vec3,
    up: Vec3,
    /// Along the axle, to the right.
    across: Vec3,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn array(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Where a wheel stands. Full fidelity sweeps a ball of the wheel's radius down the suspension, so
/// a wheel rolls up a bump over its own length; Reduced casts one ray down the middle.
///
/// The ball is a tyre in the wheel's plane but wider than one beside it. Two things take the
/// difference out. The hub is put where a disc would stand, which on flat ground at any tilt is
/// where the ray puts it. And a touch further to the side than the tyre is wide is not the
/// tyre's, so there the ray decides.
fn contact(
    ctx: &WheelStepContext<'_>,
    fidelity: Fidelity,
    chassis: &ChassisKinematics,
    wheel: &Wheel<'_>,
) -> Option<Contact> {
    let suspension = &wheel.axle.wheel.suspension;
    let (rest, radius) = (suspension.rest_length_m, wheel.axle.wheel.radius_m);
    let down = -wheel.up;
    let mount = chassis.position.offset(wheel.mount);
    let filter = match chassis.body {
        Some(body) => ctx.filter.exclude_body(body),
        None => ctx.filter,
    };
    let ground = |body: BodyHandle, point: WorldPos| {
        ctx.query.body_move(body).map_or(Vec3::ZERO, |moved| {
            moved.carry(point).relative_to(point) * (1.0 / ctx.dt)
        })
    };
    let surface = |material: PhysicsMaterialId| ctx.materials.get(material).surface;

    if fidelity == Fidelity::Full {
        let hit = ctx.query.sweep(
            &ShapeRef::Sphere { radius },
            mount,
            Quat::IDENTITY,
            down,
            rest,
            &filter,
        )?;
        let upright = hit.normal.dot(wheel.up);
        let sideways = hit.normal.dot(wheel.across);
        if !hit.penetrating
            && upright >= GROUND_COSINE
            && radius * sideways.abs() <= 0.5 * wheel.axle.wheel.width_m
        {
            let in_plane = (1.0 - sideways * sideways).max(0.0).sqrt();
            let travel = hit.distance + radius * (1.0 - in_plane) / upright;
            if travel >= rest {
                return None;
            }
            // From the hub to the ground, in the wheel's plane.
            let reach = (hit.normal - wheel.across * sideways).normalize_or_zero() * radius;
            return Some(Contact {
                compression_m: rest - travel,
                point: wheel.mount + down * travel - reach,
                normal: hit.normal,
                ground: ground(hit.body, hit.position),
                surface: surface(hit.material),
            });
        }
    }
    // From one radius above the mount, so ground up at the mount is still below the start.
    let hit = ctx.query.raycast(
        &Ray::new(mount.offset(wheel.up * radius), down, rest + 2.0 * radius),
        &filter,
    )?;
    if hit.normal.dot(wheel.up) < GROUND_COSINE {
        return None;
    }
    Some(Contact {
        compression_m: (rest + 2.0 * radius - hit.distance).min(rest),
        point: wheel.mount + down * (hit.distance - radius),
        normal: hit.normal,
        ground: ground(hit.body, hit.position),
        surface: surface(hit.material),
    })
}

/// The spring's force at a compression: the rate rises by `progression` over the travel, and the
/// bump stop joins past it.
pub(crate) fn spring_force(suspension: &SuspensionDesc, compression_m: f32) -> f32 {
    let x = compression_m.max(0.0);
    let rising = 1.0 + 0.5 * suspension.progression * x / suspension.travel_m;
    let past = (x - suspension.travel_m).max(0.0);
    suspension.spring_n_per_m * x * rising + suspension.bump_stop_n_per_m * past
}

/// The suspension's force: spring and damper. `corner_kg` is the mass the wheel moves. A damper
/// can stop the wheel within a tick but never throw it back, and a spring can return what the tick
/// could move, so that no stiffness in a description blows the step up.
fn suspension_force(
    suspension: &SuspensionDesc,
    compression_m: f32,
    closing_mps: f32,
    corner_kg: f32,
    dt: f32,
) -> f32 {
    let spring =
        spring_force(suspension, compression_m).min(corner_kg * compression_m.max(0.0) / (dt * dt));
    let rate = if closing_mps > 0.0 {
        suspension.bump_damping
    } else {
        suspension.rebound_damping
    };
    let damper = rate * closing_mps / (1.0 + rate * dt / corner_kg);
    (spring + damper).max(0.0)
}

/// What the tyre does over one tick.
struct TyreStep<'a> {
    model: &'a dyn TyreModel,
    params: &'a TyreParams,
    load_n: f32,
    grip: f32,
    /// The patch's speed over the ground along the wheel and to its right.
    along_mps: f32,
    across_mps: f32,
    /// The same as a mean over the last tick.
    went_mps: [f32; 2],
    /// The most the brakes and the rolling resistance can hold the wheel with, at the ground.
    hold_n: f32,
    /// The mass the patch pushes, along and across.
    corner_kg: [f32; 2],
    dt: f32,
}

/// The force along and across, and the slip it was asked with. `bend` is the patch's deflection.
fn tyre_force(step: &TyreStep<'_>, bend: &mut [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let params = step.params;
    let speed = step.went_mps[0].abs();
    let by_load = step.load_n / params.nominal_load_n;
    let stiffness = [
        params.longitudinal_stiffness * by_load,
        params.cornering_stiffness * by_load,
    ];
    let limit = friction_limit(params, step.load_n, step.grip);
    if limit <= 0.0 {
        *bend = [0.0; 2];
        return ([0.0; 2], [0.0; 2]);
    }
    // The patch as a spring must be one the tick can follow: half the rate at which a mass on it
    // would jump past its middle in one tick.
    let stiffest = [0, 1].map(|k| 0.5 * step.corner_kg[k] / (step.dt * step.dt));
    let relaxation = params
        .relaxation_length_m
        .max(LEAST_RELAXATION_M)
        .max(stiffness[0] / stiffest[0])
        .max(stiffness[1] / stiffest[1]);

    // A wheel held still: its patch is dragged along at the wheel's own speed over the ground.
    let sliding = [-step.went_mps[0], step.went_mps[1]];
    let settle = 1.0 / (1.0 + speed * step.dt / relaxation);
    let mut slip = [0.0f32; 2];
    for k in 0..2 {
        slip[k] = (bend[k] + sliding[k] * step.dt) * settle / relaxation;
    }
    // A patch bends no further than it takes to slide; past that it drags, and the tyre is asked
    // about the slip it rolls with. Bent further, it would spring back when the wheel stops.
    let bent = normalised_slip(params, limit, step.load_n, slip);
    let mut dragged = 1.0;
    if bent > FULL_SLIDE {
        slip = slip.map(|s| s * (FULL_SLIDE / bent));
        let rolling = sliding.map(|v| v / speed.max(LEAST_ROLLING_MPS));
        dragged = (normalised_slip(params, limit, step.load_n, rolling) / FULL_SLIDE).max(1.0);
    }

    let ask = |slip: [f32; 2]| {
        let slip = slip.map(|s| s * dragged);
        let forces = step.model.forces(
            params,
            &TyreContext {
                load_n: step.load_n,
                slip_ratio: slip[0],
                slip_angle: det::atan2(slip[1], 1.0),
                surface_grip: step.grip,
                camber: 0.0,
                speed_mps: speed,
            },
        );
        [forces.fx, forces.fy]
    };
    let mut force = ask(slip);
    // Damping for the bend at a standstill, where nothing rolls: critical for the corner's mass.
    let calm = (1.0 - (speed + step.across_mps.abs()) / STANDSTILL_MPS).max(0.0);
    let damp = |k: usize, against: f32| {
        let mass = step.corner_kg[k];
        let rate = 2.0 * (stiffness[k] / relaxation * mass).sqrt() * calm;
        rate * against / (1.0 + rate * step.dt / mass)
    };
    force[0] -= damp(0, step.along_mps);
    force[1] -= damp(1, step.across_mps);
    // The brakes hold the wheel only so hard; past that it turns, with that force at its rim.
    if force[0].abs() > step.hold_n {
        let held = step.hold_n.copysign(force[0]);
        slip[0] = held / stiffness[0];
        force = [held, ask(slip)[1] - damp(1, step.across_mps)];
    }
    let size = (force[0] * force[0] + force[1] * force[1]).sqrt();
    if size > limit {
        force = force.map(|f| f * (limit / size));
    }
    *bend = slip.map(|s| s * relaxation);
    (force, slip.map(|s| s * dragged))
}

/// Steps every wheel of one vehicle: contacts, suspension, anti-roll bars and tyres. `wheels` is
/// the state to continue from and receives the new one. A Kinematic vehicle, or a chassis whose
/// motion is not a number, has no wheels on the ground.
///
/// Until the drivetrain (VEH-05) wheels have no spin of their own: a wheel rolls with the ground
/// unless its brake holds it, and nothing drives it.
pub fn step_wheels(
    ctx: &WheelStepContext<'_>,
    model: &VehicleModel,
    fidelity: Fidelity,
    input: &VehicleInput,
    chassis: &ChassisKinematics,
    wheels: &mut Wheels,
) -> ChassisForces {
    let mut out = ChassisForces::default();
    let desc = model.desc();
    let before = *wheels;
    *wheels = Wheels {
        count: desc.wheel_count() as u8,
        last: Some(WorldTransform {
            position: chassis.position,
            rotation: chassis.rotation,
        }),
        ..Wheels::default()
    };
    let p = chassis.position.0;
    if fidelity == Fidelity::Kinematic
        || !(ctx.dt > 0.0 && ctx.dt.is_finite())
        || !finite(chassis.linear)
        || !finite(chassis.angular)
        || !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        || !chassis.rotation.is_normalized()
    {
        return out;
    }
    let input = input.sanitised();
    let turn = chassis.rotation;
    let up = turn.rotate(Vec3::Y);
    let com = turn.rotate(Vec3::new(
        desc.chassis.com_offset[0],
        desc.chassis.com_offset[1],
        desc.chassis.com_offset[2],
    ));
    let wheel_count = desc.wheel_count().max(1) as f32;
    let share_kg = desc.chassis.mass_kg / wheel_count;
    // The mass a push along `along` at `point` alone has to move: the chassis also turns.
    let moved_kg = |point: Vec3, along: Vec3| {
        let twist = turn.inverse().rotate((point - com).cross(along));
        let [ix, iy, iz] = desc.chassis.inertia;
        let per_kg = 1.0 / desc.chassis.mass_kg
            + twist.x * twist.x / ix
            + twist.y * twist.y / iy
            + twist.z * twist.z / iz;
        1.0 / per_kg
    };

    let mut first = 0;
    for (axle_index, axle) in desc.axles.iter().enumerate() {
        let count = axle.wheel_count();
        // To the right is a turn against +Y.
        let steer = Quat::from_axis_angle(Vec3::Y, -input.steer * axle.max_steer_rad);
        let across = turn.rotate(steer.rotate(Vec3::X));
        let mut contacts: [Option<(Contact, Vec3, f32)>; 2] = [None, None];
        for (side, slot) in contacts.iter_mut().enumerate().take(count) {
            let sideways = match (count, side) {
                (1, _) => 0.0,
                (_, 0) => -axle.half_track_m,
                _ => axle.half_track_m,
            };
            let wheel = Wheel {
                axle,
                mount: turn.rotate(Vec3::new(
                    axle.position[0] + sideways,
                    axle.position[1],
                    axle.position[2],
                )),
                up,
                across,
            };
            let Some(contact) = contact(ctx, fidelity, chassis, &wheel) else {
                continue;
            };
            let speed =
                chassis.linear + chassis.angular.cross(contact.point - com) - contact.ground;
            // How fast the suspension shortens as the hub is carried over the ground's plane.
            let closing = -speed.dot(contact.normal) / contact.normal.dot(up).max(GROUND_COSINE);
            let corner_kg = moved_kg(contact.point, contact.normal).min(share_kg);
            let load = suspension_force(
                &axle.wheel.suspension,
                contact.compression_m,
                closing,
                corner_kg,
                ctx.dt,
            );
            *slot = Some((contact, speed, load));
        }
        // The anti-roll bar lifts the side that is pressed more and drops the other.
        let squeeze =
            |c: &Option<(Contact, Vec3, f32)>| c.as_ref().map_or(0.0, |c| c.0.compression_m);
        let lean = squeeze(&contacts[0]) - squeeze(&contacts[1]);
        let bar = if count == 2 {
            axle.anti_roll_n_per_m
                .min(0.5 * share_kg / (ctx.dt * ctx.dt))
                * lean
        } else {
            0.0
        };
        for (side, slot) in contacts.into_iter().enumerate().take(count) {
            let Some((contact, speed, load)) = slot else {
                continue;
            };
            let load = (load + if side == 0 { bar } else { -bar }).max(0.0);
            let n = contact.normal;
            let ahead = n.cross(across).normalize_or_zero();
            let right = ahead.cross(n);
            // The mean velocity of this place on the chassis since the last step.
            let went = before.last.map_or(speed, |last| {
                let local = turn.inverse().rotate(contact.point);
                let from = last.position.offset(last.rotation.rotate(local));
                let now = chassis.position.offset(contact.point);
                now.relative_to(from) * (1.0 / ctx.dt) - contact.ground
            });
            let went = if (went - speed).length() <= LARGEST_DRIFT_MPS {
                went
            } else {
                speed
            };
            let grip = ctx.surfaces.get(contact.surface);
            let params = &axle.wheel.tyre;
            let brake = if axle.handbrake && input.handbrake {
                1.0
            } else {
                input.brake
            };
            // The table is cheaper than the formula it was baked from, and dearer than the brush.
            let tyre: &dyn TyreModel = match (fidelity, ctx.tyres) {
                (Fidelity::Reduced, TyreModelKind::MagicFormula) => model.tyre_table(axle_index),
                _ => ctx.tyres.model(),
            };
            let index = first + side;
            let mut bend = before.states[index].deflection_m;
            // A tyre that just touched down has not been dragged yet.
            let went = if before.states[index].grounded {
                went
            } else {
                Vec3::ZERO
            };
            let (force, slip) = tyre_force(
                &TyreStep {
                    model: tyre,
                    params,
                    load_n: load,
                    grip: grip.grip_at(ctx.wetness),
                    along_mps: speed.dot(ahead),
                    across_mps: speed.dot(right),
                    went_mps: [went.dot(ahead), went.dot(right)],
                    hold_n: brake * axle.brake_torque_nm / axle.wheel.radius_m
                        + params.rolling_resistance * grip.rolling_resistance * load,
                    // Every wheel leans on the chassis the same way at once.
                    corner_kg: [ahead, right].map(|to| moved_kg(contact.point, to) / wheel_count),
                    dt: ctx.dt,
                },
                &mut bend,
            );
            let impulse = (n * load + ahead * force[0] + right * force[1]) * ctx.dt;
            // Everything above is finite for a description that validates; an extreme one may
            // still overflow, and then the wheel does nothing (module invariant 6).
            if !finite(impulse) || !bend.iter().all(|b| b.is_finite()) {
                continue;
            }
            wheels.states[index] = WheelState {
                deflection_m: bend,
                compression_m: contact.compression_m,
                load_n: load,
                force_n: force,
                slip,
                grounded: true,
                surface: contact.surface,
                point: array(contact.point),
                normal: array(n),
            };
            if load > 0.0 {
                out.push(impulse, chassis.position.offset(contact.point));
            }
        }
        first += count;
    }
    out
}
