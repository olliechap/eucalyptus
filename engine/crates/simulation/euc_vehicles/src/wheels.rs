//! The wheels: where each touches the ground, what its suspension carries and what its tyre
//! holds (vehicles spec, Tick pipeline; module decision VEH-D1).
//!
//! [`step_vehicle`] is a pure function of the model, the input, the chassis' motion, the query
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
//!
//! **Spin.** Each wheel turns by its own inertia under its tyre, its brake and the drivetrain
//! ([`crate::Drivetrain`]), in substeps with the contacts and the chassis' motion held. A substep
//! is implicit: the tyre is taken as a line through its force at the speed the wheel ends with,
//! so a light wheel on a stiff tyre cannot ring, however short of the slide it is.

use euc_ecs::Component;
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyHandle, BodyMove, MaterialTable, PhysicsMaterialId, QueryFilter, Ray, SceneQuery,
    SurfaceType, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::assists::{self, Stability};
use crate::desc::{AxleDesc, ChassisDesc, SuspensionDesc, TyreParams, MAX_AXLES};
use crate::drivetrain::{
    at_rest, cruising, propeller_beside_wheels, turn_propeller, Axis, DriveStep, Drivetrain,
};
use crate::ground::{pair_kg, MovingGround, Slots, Stood, Yielding, MAX_STOOD};
use crate::hull::{Hull, HullState, Propeller, StepWater};
use crate::lean::{Ridden, Rider};
use crate::model::{vec3, VehicleModel};
use crate::net::{turn_of, turned_by};
use crate::ride;
use crate::tyre::{TyreContext, TyreModel};
use crate::tyre_models::{friction_limit, normalised_slip, FULL_SLIDE};
use crate::{
    AssistMask, CarriedGround, DamageEffects, Fidelity, SurfaceGripTable, TyreModelKind,
    VehicleDesc, VehicleInput, MAX_WHEELS,
};

/// A hit whose surface is steeper than this against the suspension (its cosine) is a wall the
/// wheel's side brushes, not ground under it.
const GROUND_COSINE: f32 = 0.2;
/// The bend's own damping fades out by this speed; faster, rolling damps it.
const STANDSTILL_MPS: f32 = 2.0;
/// The most that the motion since the last step may differ from the velocity and still be read as
/// the patch's own. Past it the chassis hit something or was put elsewhere.
pub(crate) const LARGEST_DRIFT_MPS: f32 = 1.0;
/// A sliding wheel counts as rolling at least this fast, so that its slip is a number.
const LEAST_ROLLING_MPS: f32 = 0.1;
/// The shortest relaxation length used, so that a description's 0 is stiff and not endless.
pub(crate) const LEAST_RELAXATION_M: f32 = 0.02;
/// How often a substep takes its tyres' lines anew: at the speed the wheels start with, then at the
/// speed they came to.
const TYRE_ROUNDS: usize = 2;
/// The least slip along the wheel a tyre is asked about, so that its stiffness there is a number.
const LEAST_SLIP: f32 = 1e-6;
/// The most substeps a step takes (`vehicles.substeps`).
const MAX_SUBSTEPS: u32 = 16;

/// One wheel after a step. [`WheelState::deflection_m`] and [`WheelState::spin_rad_s`] carry over
/// to the next, with whether it stood on the ground and on what; the rest says what the step
/// found, for telemetry, effects and drawing the wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WheelState {
    /// How far the contact patch is bent against the wheel, along and across, in metres.
    pub deflection_m: [f32; 2],
    /// How fast the wheel turns, positive when it rolls forward.
    pub spin_rad_s: f32,
    /// How far it is steered, to the right: the driver's angle with the assists' part in it.
    pub steer_rad: f32,
    /// How far the suspension is compressed from its rest length.
    pub compression_m: f32,
    /// How fast it was compressed since the last step.
    #[serde(default)]
    pub closing_mps: f32,
    /// What presses the wheel on the ground, along the ground's normal.
    pub load_n: f32,
    /// The tyre's force along the wheel and across it, in newtons: the mean over the step.
    pub force_n: [f32; 2],
    /// Slip ratio, and the tangent of the slip angle, at the end of the step.
    pub slip: [f32; 2],
    /// How much of the patch slides, 0 to 1, and how fast that rubber is dragged over the ground.
    pub skid: f32,
    pub slide_mps: f32,
    pub grounded: bool,
    pub surface: SurfaceType,
    /// The middle of the contact patch from the chassis body's origin, in world axes.
    pub point: [f32; 3],
    /// The ground's normal there.
    pub normal: [f32; 3],
}

/// Every wheel of one vehicle, axle by axle, left before right, and the drivetrain that turns them:
/// what a step carries over to the next. The plugin adds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wheels {
    pub(crate) count: u8,
    pub(crate) states: [WheelState; MAX_WHEELS],
    pub(crate) drivetrain: Drivetrain,
    /// The yaw rate to the left that the stability assist expects by now.
    pub(crate) expected_rad_s: f32,
    /// Where the chassis stood in the last step.
    pub(crate) last: Option<WorldTransform>,
    /// How fast it moved and turned then.
    #[serde(default)]
    pub(crate) velocity: [[f32; 3]; 2],
    /// How long that step was: a Reduced vehicle's steps are two ticks long.
    pub(crate) step_s: f32,
    /// The dynamic bodies they stood on, and which wheel on which.
    pub(crate) stood: [Option<Stood>; MAX_STOOD],
    pub(crate) slots: Slots,
    /// What most of them stood on, that may carry the vehicle along.
    #[serde(default)]
    pub(crate) under: Under,
    /// How much of each tyre's force along and across is trusted to be held there.
    pub(crate) braced: [[f32; 2]; MAX_WHEELS],
    /// Of a two-wheeler: nobody holds it any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) fallen: bool,
    /// Of a hull: what the last step made of it. The next does not read it.
    #[serde(default, skip_serializing_if = "HullState::is_default")]
    pub(crate) hull: HullState,
}

/// A vehicle's step looks for what carries it before it knows its contacts, so it goes by the last
/// step's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum Under {
    /// There was no last step, or its state came over the network: the next one looks.
    #[default]
    Unknown,
    Nothing,
    On(BodyHandle),
}

impl Component for Wheels {}

impl Wheels {
    /// The wheels the last step had; none before the first.
    pub fn states(&self) -> &[WheelState] {
        &self.states[..usize::from(self.count).min(MAX_WHEELS)]
    }

    /// The engine and the gearbox after the last step.
    pub fn drivetrain(&self) -> &Drivetrain {
        &self.drivetrain
    }

    /// Whether this is a two-wheeler that nobody holds any more: it leant or slid too far, or was
    /// hit too hard. It stays so until [`crate::stand_up_vehicle`] or [`crate::repair_vehicle`].
    pub fn has_fallen(&self) -> bool {
        self.fallen
    }

    /// The dynamic body a wheel stood on in the last step.
    pub fn stood_on(&self, wheel: usize) -> Option<BodyHandle> {
        let slot = usize::from(*self.slots.get(wheel)?);
        let stood = self.stood.get(slot.checked_sub(1)?)?;
        stood.map(|stood| stood.body)
    }

    /// The dynamic bodies they stood on.
    pub(crate) fn bodies(&self) -> impl Iterator<Item = BodyHandle> + '_ {
        self.stood.iter().flatten().map(|stood| stood.body)
    }

    /// Stops the wheels that hang in the air, of a vehicle that no longer steps.
    pub(crate) fn stop_in_the_air(&mut self) {
        for wheel in self.states.iter_mut().filter(|w| !w.grounded) {
            wheel.spin_rad_s = 0.0;
        }
    }

    /// Whether any wheel stood on a dynamic body.
    pub(crate) fn on_moving_ground(&self) -> bool {
        self.stood[0].is_some()
    }

    pub fn grounded(&self) -> usize {
        self.states().iter().filter(|w| w.grounded).count()
    }

    /// Whether the last step had every wheel on the ground with no landing in it, and the chassis
    /// moves on as its own velocity says: nothing struck it.
    pub(crate) fn is_calm(
        &self,
        desc: &ChassisDesc,
        chassis: &ChassisKinematics,
        tick_dt: f32,
    ) -> bool {
        let most = CALM_LOADS * STANDARD_GRAVITY * desc.mass_kg / f32::from(self.count.max(1));
        let rolls = self.states().iter().all(|w| w.grounded && w.load_n <= most);
        let com = vec3(desc.com_offset);
        let went = self.last.is_some_and(|last| {
            let from = last.position.offset(last.rotation.rotate(com));
            let to = chassis.position.offset(chassis.rotation.rotate(com));
            // By the ticks that passed since: the last step may have covered one or two.
            let since_s = self.step_s.max(tick_dt);
            (to.relative_to(from) - chassis.linear * since_s).length()
                <= LARGEST_DRIFT_MPS * tick_dt
        });
        rolls && went && !self.on_moving_ground()
    }

    /// Wheels that have rolled along under a chassis that moves as `chassis` does: what a vehicle
    /// goes on from when it gets a body on the move. `stands` says of each wheel how far its spring
    /// is compressed, not at all in the air, and what it stands on.
    pub(crate) fn rolling(
        model: &VehicleModel,
        chassis: &ChassisKinematics,
        damage: &DamageEffects,
        stands: &[(f32, SurfaceType)],
        dt: f32,
    ) -> Self {
        let desc = model.desc();
        let turn = chassis.rotation;
        let com = turn.rotate(vec3(desc.chassis.com_offset));
        let ahead = turn.rotate(-Vec3::Z);
        let mut out = Self {
            count: desc.wheel_count() as u8,
            // The assist counts turns to the left, about up.
            expected_rad_s: turn.inverse().rotate(chassis.angular).y,
            last: Some(WorldTransform {
                position: chassis
                    .position
                    .offset((chassis.linear - chassis.angular.cross(com)) * -dt),
                rotation: (turned_by(chassis.angular * dt).inverse() * turn)
                    .normalize_or_identity(),
            }),
            step_s: dt,
            ..Self::default()
        };
        let mut spin = [0.0; MAX_WHEELS];
        for (index, ((axle, mount), (compression_m, surface))) in
            ride::mounts(desc).zip(stands).enumerate()
        {
            let wheel = &desc.axles[axle].wheel;
            let compression_m = compression_m.max(0.0);
            let grounded = compression_m > 0.0;
            let hub = wheel.suspension.rest_length_m - compression_m;
            let radius = damage.radius_m(index, wheel);
            let point = turn.rotate(mount - Vec3::Y * (hub + radius));
            let along = (chassis.linear + chassis.angular.cross(point - com)).dot(ahead);
            spin[index] = along / radius;
            out.states[index] = WheelState {
                spin_rad_s: spin[index],
                compression_m,
                load_n: spring_force(&wheel.suspension, compression_m),
                grounded,
                surface: *surface,
                point: array(point),
                normal: array(turn.rotate(Vec3::Y)),
                ..WheelState::default()
            };
        }
        out.drivetrain = cruising(
            model.driveline(),
            desc.gearbox.as_ref(),
            &spin,
            damage.engine_is_dead(),
        );
        out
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
pub struct VehicleStepContext<'a> {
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
    /// `vehicles.substeps`: how many the wheels' spin and the drivetrain are solved in at Full
    /// fidelity. A Reduced vehicle takes one.
    pub substeps: u32,
    /// `vehicles.assists_default.*`: what a vehicle may use where its input does not say.
    pub assists: AssistMask,
    /// What the vehicle's damage does: the default for a whole one.
    pub damage: DamageEffects,
    /// The dynamic bodies that move under a wheel and are pushed by it. `None`: each is ground that
    /// stands still.
    pub ground: Option<MovingGround<'a>>,
    /// What a hull floats on; `None` for no water. Asked at the tick the step starts from, also by
    /// a step that covers two.
    pub water: Option<StepWater<'a>>,
    /// How long this step is: a tick, or the two that a Reduced vehicle's step covers.
    pub dt: f32,
    /// How long a tick of physics is, over which the snapshot says how far a body moves.
    pub tick_dt: f32,
}

/// The wheels', the air's, and the three that a hull's come to.
const MAX_PUSHES: usize = MAX_WHEELS + 4;

/// One impulse per wheel on the ground, the air's and the water's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChassisForces {
    count: u8,
    impulses: [(Vec3, WorldPos); MAX_PUSHES],
    grounds: [Option<BodyHandle>; MAX_PUSHES],
    /// How fast each wheel's suspension ran into its bump stop in this step; 0 where none did.
    pub(crate) stops_mps: [f32; MAX_WHEELS],
}

impl ChassisForces {
    /// Each impulse in newton seconds and where on the chassis it acts: the wheels' in their
    /// order, then the air's, then the water's: one, and two that cancel but for how they turn it.
    pub fn impulses(&self) -> &[(Vec3, WorldPos)] {
        &self.impulses[..usize::from(self.count)]
    }

    /// The dynamic body that each of [`Self::impulses`] has its opposite on, if there is one.
    pub fn grounds(&self) -> &[Option<BodyHandle>] {
        &self.grounds[..usize::from(self.count)]
    }

    /// Every impulse half as large.
    pub(crate) fn halve(&mut self) {
        for (impulse, _) in &mut self.impulses[..usize::from(self.count)] {
            *impulse *= 0.5;
        }
    }

    pub(crate) fn push(&mut self, impulse: Vec3, at: WorldPos, ground: Option<BodyHandle>) {
        self.impulses[usize::from(self.count)] = (impulse, at);
        self.grounds[usize::from(self.count)] = ground;
        self.count += 1;
    }

    /// An impulse at the centre of mass, and a twist about it.
    pub(crate) fn push_and_twist(&mut self, impulse: Vec3, twist: Vec3, centre: WorldPos) {
        self.push(impulse, centre, None);
        // Square to the twist, from the axis that is furthest from it.
        let least = twist.x.abs().min(twist.y.abs()).min(twist.z.abs());
        let from = if least == twist.x.abs() {
            Vec3::X
        } else if least == twist.y.abs() {
            Vec3::Y
        } else {
            Vec3::Z
        };
        let arm = twist.cross(from).normalize_or_zero();
        let half = twist.cross(arm) * 0.5;
        if arm != Vec3::ZERO && finite(half) {
            self.push(half, centre.offset(arm), None);
            self.push(-half, centre.offset(-arm), None);
        }
    }
}

/// Where a wheel touches.
pub(crate) struct Contact {
    pub(crate) body: BodyHandle,
    pub compression_m: f32,
    /// From the chassis' origin, in world axes, in the wheel's middle plane.
    pub point: Vec3,
    normal: Vec3,
    /// How fast the ground itself moves there.
    pub ground: Vec3,
    pub surface: SurfaceType,
}

/// One wheel's place on the chassis this tick, in world axes from the chassis' origin.
pub(crate) struct Wheel<'a> {
    pub axle: &'a AxleDesc,
    /// What it rolls on: the tyre, or the rim of one that burst.
    pub radius_m: f32,
    /// Where the suspension meets the chassis.
    pub mount: Vec3,
    pub up: Vec3,
    /// Along the axle, to the right.
    pub across: Vec3,
}

/// `value` from `least` to `most`, as `f32::clamp`, but without its panic for bounds that an extreme
/// description made NaN: what comes of those is dropped where the step's results are checked to be
/// finite.
#[inline]
pub(crate) fn within(mut value: f32, least: f32, most: f32) -> f32 {
    if value < least {
        value = least;
    }
    if value > most {
        value = most;
    }
    value
}

pub(crate) fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub(crate) fn array(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Where a wheel stands. Full fidelity sweeps a ball of the wheel's radius down the suspension, so
/// a wheel rolls up a bump over its own length; Reduced casts one ray down the middle.
///
/// The ball is a tyre in the wheel's plane but wider than one beside it. Two things take the
/// difference out. The hub is put where a disc would stand, which on flat ground at any tilt is
/// where the ray puts it. And a touch further to the side than the tyre is wide is not the
/// tyre's, so there the ray decides.
pub(crate) fn contact(
    ctx: &VehicleStepContext<'_>,
    fidelity: Fidelity,
    chassis: &ChassisKinematics,
    wheel: &Wheel<'_>,
) -> Option<Contact> {
    let suspension = &wheel.axle.wheel.suspension;
    let (rest, radius) = (suspension.rest_length_m, wheel.radius_m);
    let down = -wheel.up;
    let mount = chassis.position.offset(wheel.mount);
    let filter = match chassis.body {
        Some(body) => ctx.filter.exclude_body(body),
        None => ctx.filter,
    };
    let ground = |body: BodyHandle, point: WorldPos| {
        if let Some(velocity) = ctx.ground.and_then(|g| g.carries(body, point)) {
            return velocity;
        }
        ctx.query.body_move(body).map_or(Vec3::ZERO, |moved| {
            brought(&moved, point) * (1.0 / ctx.tick_dt)
        })
    };
    let surface = |material: PhysicsMaterialId| ctx.materials.get(material).surface;

    if fidelity == Fidelity::Full {
        let hit = ctx.query.sweep_ball(radius, mount, down, rest, &filter)?;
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
                body: hit.body,
                compression_m: rest - travel,
                point: wheel.mount + down * travel - reach,
                normal: hit.normal,
                ground: ground(hit.body, hit.position),
                surface: surface(hit.material),
            });
        }
    }
    // From one radius above the mount, so ground up at the mount is still below the start.
    let hit = ctx.query.raycast_exact(
        &Ray::new(mount.offset(wheel.up * radius), down, rest + 2.0 * radius),
        &filter,
    )?;
    if hit.normal.dot(wheel.up) < GROUND_COSINE {
        return None;
    }
    Some(Contact {
        body: hit.body,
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

/// How fast the spring's force rises there.
pub(crate) fn spring_rate(suspension: &SuspensionDesc, compression_m: f32) -> f32 {
    let x = compression_m.max(0.0);
    let stop = if x > suspension.travel_m {
        suspension.bump_stop_n_per_m
    } else {
        0.0
    };
    let rising = 1.0 + suspension.progression * x / suspension.travel_m;
    suspension.spring_n_per_m * rising + stop
}

/// A spring that carries more than this many times the corner's own weight is stopping a fall. No
/// vehicle leans on a wheel that hard for long.
const FALL_LOADS: f32 = 3.0;
const STANDARD_GRAVITY: f32 = 9.81;
/// A wheel that carries more than this many times its share of the weight is landing, or on a kerb.
const CALM_LOADS: f32 = 2.5;

/// The suspension's force: spring and damper. `corner_kg` is the mass the wheel moves. A damper
/// can stop the wheel within a tick but never throw it back, and a spring can return what the tick
/// could move, so that no stiffness in a description blows the step up. `weight_kg` is the part of
/// the chassis that leans on it, the same unless the ground gives way.
///
/// A stiff spring that stops a fall throws the corner up again within a tick or two, before a
/// damper that goes by the speed at the start of a tick has felt it move. Past [`FALL_LOADS`] the
/// force is therefore the one that fits the place and the speed the tick ends with: the damper then
/// takes its share, and a light, stiff cart lands instead of bouncing.
fn suspension_force(
    suspension: &SuspensionDesc,
    compression_m: f32,
    closing_mps: f32,
    (corner_kg, weight_kg): (f32, f32),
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
    let force = spring + damper;
    let held = FALL_LOADS * STANDARD_GRAVITY * weight_kg;
    let beyond = spring - held;
    if beyond.is_nan() || beyond <= 0.0 {
        return force.max(0.0);
    }
    let stiff = rate + spring_rate(suspension, compression_m) * dt;
    let landed = held + (beyond + stiff * closing_mps) / (1.0 + stiff * dt / corner_kg);
    let falling = (beyond / held).min(1.0);
    (force + (landed - force) * falling).max(0.0)
}

/// Whether a place on the chassis that moved at `moved` since the last step went there by itself
/// and was not put there. What stops it on the way, such as the ground that the chassis comes down
/// on after its wheels, only slows it: it went no faster, and no faster down, than at one of the
/// two ends.
fn drove(moved: Vec3, then: Vec3, now: Vec3, up: Vec3) -> bool {
    let down = |v: Vec3| -v.dot(up);
    moved.length() <= then.length().max(now.length()) + LARGEST_DRIFT_MPS
        && down(moved) <= down(then).max(down(now)) + LARGEST_DRIFT_MPS
}

/// How fast a wheel ran into its bump stop, from how fast its suspension closed over this step and
/// over the last, and how fast it closes over the ground it stands on now.
///
/// After a fall, or up a ramp, that is the faster of the two: the springs have slowed the other
/// already. A kerb is climbed within a tick or two, and where the ticks fall must not say how hard
/// that was. So what the ground under the wheel does not explain counts on top.
fn blow(closing_mps: f32, last_mps: f32, falls_mps: f32) -> f32 {
    let (more, less) = (closing_mps.max(last_mps), closing_mps.min(last_mps));
    more + (less - falls_mps.max(0.0)).max(0.0)
}

/// One wheel's tyre on the ground for one tick: everything about it that the substeps share.
struct Patch<'a> {
    model: &'a dyn TyreModel,
    params: &'a TyreParams,
    load_n: f32,
    grip: f32,
    radius_m: f32,
    /// The patch's speed over the ground along the wheel and to its right.
    along_mps: f32,
    across_mps: f32,
    /// The same as a mean over the last tick.
    went_mps: [f32; 2],
    /// False for a tyre that just touched down, which has not been dragged yet.
    dragging: bool,
    /// The mass the patch pushes, along and across.
    corner_kg: [f32; 2],
    /// On ground that gives way, how much of the last force along and across it holds.
    holds_n: Option<[f32; 2]>,
    dt: f32,
    tick_dt: f32,
    /// The most the tyre holds, and its stiffness along and across, at this load.
    limit_n: f32,
    stiffness: [f32; 2],
    /// How far it rolls until it is bent, along and across.
    relaxation_m: [f32; 2],
}

/// A tyre's answer to its wheel's spin, near one spin.
#[derive(Clone, Copy, Default)]
struct TyreLine {
    /// The force along the wheel is `slope * spin + rest`; `slope` is not negative.
    slope: f32,
    rest: f32,
    across_n: f32,
}

/// How a tyre is bent.
struct Bend {
    /// The slip it is bent by, and the same held to where the patch slides.
    slip: [f32; 2],
    held: [f32; 2],
    /// How far past sliding it is dragged, 1 for not at all.
    dragged: f32,
    /// How much of a further slide along becomes slip.
    gain: f32,
    /// How much of the patch slides, 0 to 1, and the speed it does it at.
    skid: f32,
    slide_mps: f32,
}

impl<'a> Patch<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        model: &'a dyn TyreModel,
        params: &'a TyreParams,
        radius_m: f32,
        load_n: f32,
        grip: f32,
        speed_mps: [f32; 2],
        went_mps: [f32; 2],
        dragging: bool,
        corner_kg: [f32; 2],
        (dt, tick_dt): (f32, f32),
    ) -> Self {
        let by_load = load_n / params.nominal_load_n;
        let stiffness = [
            params.longitudinal_stiffness * by_load,
            params.cornering_stiffness * by_load,
        ];
        let mut patch = Self {
            model,
            params,
            load_n,
            grip,
            radius_m,
            along_mps: speed_mps[0],
            across_mps: speed_mps[1],
            went_mps,
            dragging,
            corner_kg,
            holds_n: None,
            dt,
            tick_dt,
            limit_n: friction_limit(params, load_n, grip),
            stiffness,
            relaxation_m: [0.0; 2],
        };
        patch.relaxation_m = patch.relaxation(dt);
        patch
    }

    /// How far the tyre rolls until it is bent, along and across, in steps of `dt`.
    fn relaxation(&self, dt: f32) -> [f32; 2] {
        // The patch as a spring must be one the step can follow: half the rate at which a mass on
        // it would jump past its middle in one step. A step of two ticks gives its impulse in two
        // halves, and the mass moves between them.
        [0, 1].map(|k| {
            let stiffest = 0.5 * self.corner_kg[k] / (dt * self.tick_dt);
            self.params
                .relaxation_length_m
                .max(LEAST_RELAXATION_M)
                .max(self.stiffness[k] / stiffest)
        })
    }

    /// The bend after `h` seconds from `bend` with the wheel turning at `spin`.
    fn bent(&self, bend: [f32; 2], spin: f32, h: f32) -> Bend {
        let speed = self.went_mps[0].abs();
        let settle = self.relaxation_m.map(|m| 1.0 / (m + speed * h));
        let gain = settle.map(|by| if self.dragging { h * by } else { 0.0 });
        let sliding = [spin * self.radius_m - self.went_mps[0], self.went_mps[1]];
        let slip = [0, 1].map(|k| bend[k] * settle[k] + sliding[k] * gain[k]);
        // A patch bends no further than it takes to slide; past that it drags, and the tyre is
        // asked about the slip it rolls with. Bent further, it would spring back when the wheel
        // stops.
        let size = |slip| normalised_slip(self.params, self.limit_n, self.load_n, slip);
        let bent = size(slip);
        let (mut held, mut dragged) = (slip, 1.0);
        if bent > FULL_SLIDE {
            held = slip.map(|s| s * (FULL_SLIDE / bent));
            let rolling = sliding.map(|v| v / speed.max(LEAST_ROLLING_MPS));
            let pulled = size(rolling);
            dragged = (pulled / FULL_SLIDE).max(1.0);
            // Under a wheel that stands still or spins it no longer knows how it was bent and
            // pushes straight against its motion. The lengths along and across differ, and by them
            // alone a locked wheel would push a little to one side for good.
            let straight = (2.0 * rolling[0].abs() - 1.0).clamp(0.0, 1.0);
            if straight > 0.0 {
                held = [0, 1]
                    .map(|k| held[k] + (rolling[k] * (FULL_SLIDE / pulled) - held[k]) * straight);
            }
        }
        let skid = (bent / FULL_SLIDE).min(1.0);
        Bend {
            slip,
            held,
            dragged,
            gain: gain[0],
            skid,
            slide_mps: skid * (sliding[0] * sliding[0] + sliding[1] * sliding[1]).sqrt(),
        }
    }

    /// What the tyre gives along and across as it is bent, for each newton on it.
    fn holding(&self, bend: [f32; 2]) -> [f32; 2] {
        let slip = [0, 1].map(|k| bend[k] / self.relaxation_m[k]);
        let ctx = TyreContext {
            load_n: self.load_n,
            slip_ratio: slip[0],
            slip_angle: det::atan2(slip[1], 1.0),
            surface_grip: self.grip,
            camber: 0.0,
            speed_mps: 0.0,
        };
        let forces = self.model.forces(self.params, &ctx);
        [forces.fx, forces.fy].map(|f| f / self.load_n)
    }

    /// How the tyre answers around `spin`.
    fn line(&self, bend: [f32; 2], spin: f32, h: f32) -> TyreLine {
        if self.limit_n <= 0.0 {
            return TyreLine::default();
        }
        let speed = self.went_mps[0].abs();
        let mut bent = self.bent(bend, spin, h);
        // A stiffness is asked about a slip that is not 0; the force is then of the slip there is.
        let least = LEAST_SLIP.copysign(bent.slip[0]);
        let slip = if bent.slip[0].abs() < LEAST_SLIP {
            bent.held[0] = least;
            least
        } else {
            bent.slip[0]
        };
        let asked = bent.held.map(|s| s * bent.dragged);
        let forces = self.model.forces(
            self.params,
            &TyreContext {
                load_n: self.load_n,
                slip_ratio: asked[0],
                slip_angle: det::atan2(asked[1], 1.0),
                surface_grip: self.grip,
                camber: 0.0,
                speed_mps: speed,
            },
        );
        // Damping for the bend near a standstill, where rolling does not damp it: critical for the
        // corner's mass. It is against how fast the patch bends, which is how fast it is dragged
        // less what rolls out of it, so a tyre that rolls steadily is not damped.
        let rim = spin * self.radius_m;
        let calm = (1.0 - (speed.max(rim.abs()) + self.across_mps.abs()) / STANDSTILL_MPS).max(0.0);
        let damp = [0, 1].map(|k| {
            let mass = self.corner_kg[k];
            let rate = 2.0 * (self.stiffness[k] / self.relaxation_m[k] * mass).sqrt() * calm;
            rate / (1.0 + rate * self.dt / mass)
        });
        let rolls_out = asked.map(|s| speed * s);
        // The force along is in proportion to the slip along, which grows with the spin.
        let per_slip = (forces.fx / slip).max(0.0);
        let mut line = TyreLine {
            slope: self.radius_m * (per_slip * bent.gain + damp[0]),
            rest: per_slip * (bent.slip[0] - rim * bent.gain)
                - damp[0] * (self.along_mps + rolls_out[0]),
            across_n: forces.fy - damp[1] * (self.across_mps - rolls_out[1]),
        };
        let along = line.slope * spin + line.rest;
        let size = (along * along + line.across_n * line.across_n).sqrt();
        if size > self.limit_n {
            let within = self.limit_n / size;
            line.slope *= within;
            line.rest *= within;
            line.across_n *= within;
        }
        if self.holds_n.is_some() {
            let along = line.slope * spin + line.rest;
            let given = self.given([along, line.across_n], spin, bend, h);
            if along != 0.0 {
                line.slope *= given[0] / along;
                line.rest *= given[0] / along;
            }
            line.across_n = given[1];
        }
        line
    }

    /// What is given of a force on ground that gives way. Beyond what is held there, a push may
    /// take away the speed that the patch slides at or was bent by, and no more: it would throw the
    /// ground the other way.
    fn given(&self, force: [f32; 2], spin: f32, bend: [f32; 2], h: f32) -> [f32; 2] {
        let Some(holds) = self.holds_n else {
            return force;
        };
        let slides = [spin * self.radius_m - self.along_mps, self.across_mps];
        [0, 1].map(|k| {
            let speed = slides[k].abs() + 0.5 * bend[k].abs() / h.max(self.tick_dt);
            let most = self.corner_kg[k] * speed / self.dt;
            within(force[k], holds[k].min(0.0) - most, holds[k].max(0.0) + most)
        })
    }

    /// The force along and across from a line at the spin the wheel came to.
    fn force(&self, line: &TyreLine, spin: f32) -> [f32; 2] {
        let force = [line.slope * spin + line.rest, line.across_n];
        let size = (force[0] * force[0] + force[1] * force[1]).sqrt();
        if size > self.limit_n {
            force.map(|f| f * (self.limit_n / size))
        } else {
            force
        }
    }
}

/// One wheel through a step.
#[derive(Default)]
struct Corner<'a> {
    /// On the ground: its tyre, where it stands, and the directions along and across it there.
    ground: Option<(Patch<'a>, Contact, [Vec3; 2])>,
    /// Over a tick, the mean of the tyre's force.
    force: [f32; 2],
    bend: [f32; 2],
    slip: [f32; 2],
    skid: f32,
    slide_mps: f32,
    /// Moment of inertia, and the most its brake and its rolling resistance or bearings hold it with.
    inertia: f32,
    hold_nm: f32,
    /// The brake is on, and ABS may let it go.
    abs: bool,
}

/// How much more of a tyre's force a tick may take as held by what holds the ground. The tyres of a
/// few cars on a raft all but cancel each other, and a jolt then looks like a hold for a tick or two.
const BRACES: f32 = 0.1;

/// What the suspension presses a wheel on the ground with.
#[derive(Clone, Copy)]
struct Load {
    /// On ground that stands still.
    full_n: f32,
    gives: Option<Gives>,
}

/// On ground that gives way: what is held there from the last step, and what the pair's own mass
/// allows on top.
#[derive(Clone, Copy)]
struct Gives {
    held_n: f32,
    own_n: f32,
    kg: f32,
}

impl Load {
    /// With the anti-roll bar's part, for a side that is pressed by `lean` more than the other.
    fn with_bar(self, bar_n: f32, lean_m: f32, dt: f32) -> f32 {
        let full = (self.full_n + bar_n).max(0.0);
        let Some(gives) = self.gives else {
            return full;
        };
        let most = 0.5 * gives.kg * lean_m.abs() / (dt * dt);
        full.min(gives.held_n + (gives.own_n + within(bar_n, -most, most)).max(0.0))
    }
}

/// What more than half of `grounded` wheels stand on.
pub(crate) fn majority<T: Copy + PartialEq>(
    on: impl Iterator<Item = T> + Clone,
    grounded: usize,
) -> Option<T> {
    let mut each = on.clone();
    each.find(|one| 2 * on.clone().filter(|other| other == one).count() > grounded)
}

/// Whether a body with this inverse mass along each axis carries a vehicle that stands on it.
pub(crate) fn is_carrier(inverse_mass: Vec3, vehicle_kg: f32) -> bool {
    let Vec3 { x, y, z } = inverse_mass;
    x.max(y).max(z) <= 1.0 / vehicle_kg
}

/// How far a kinematic body brought its place that is at `point` now. How far it will take that is
/// another way, as the body turns, and tyres that went by it would creep.
fn brought(moved: &BodyMove, point: WorldPos) -> Vec3 {
    let was = moved.turn.inverse().rotate(point.relative_to(moved.to));
    point.relative_to(moved.from.offset(was))
}

/// The body that more than half of the wheels on the ground stand on.
pub(crate) fn beneath(
    ctx: &VehicleStepContext<'_>,
    desc: &VehicleDesc,
    chassis: &ChassisKinematics,
) -> Option<BodyHandle> {
    let turn = chassis.rotation;
    let mut on = [const { None }; MAX_WHEELS];
    for (index, (axle, mount)) in ride::mounts(desc).enumerate() {
        if ctx.damage.is_lost(index) {
            continue;
        }
        let axle = &desc.axles[axle];
        let wheel = Wheel {
            axle,
            radius_m: ctx.damage.radius_m(index, &axle.wheel),
            mount: turn.rotate(mount),
            up: turn.rotate(Vec3::Y),
            across: turn.rotate(Vec3::X),
        };
        on[index] = contact(ctx, Fidelity::Reduced, chassis, &wheel).map(|c| c.body);
    }
    majority(on.iter().flatten().copied(), on.iter().flatten().count())
}

/// How `body` moves at `at`, if it moves and carries a vehicle of this weight, and whether it is a
/// dynamic body. What weighs less than the vehicle does not carry it: a sheet on a road
/// jumps about under its wheels.
pub(crate) fn carrier(
    ctx: &VehicleStepContext<'_>,
    body: BodyHandle,
    at: WorldPos,
    vehicle_kg: f32,
) -> Option<(CarriedGround, bool)> {
    let (ground, dynamic) = match ctx.ground.and_then(|ground| ground.goes(body)) {
        Some((ground, inverse_mass)) => {
            if !is_carrier(inverse_mass, vehicle_kg) {
                return None;
            }
            (ground, true)
        }
        None => {
            let moved = ctx.query.body_move(body)?;
            let per_s = 1.0 / ctx.tick_dt;
            let ground = CarriedGround {
                body,
                linear: brought(&moved, at) * per_s,
                angular: turn_of(moved.turn) * per_s,
                centre: at,
            };
            (ground, false)
        }
    };
    (finite(ground.linear) && finite(ground.angular)).then_some((ground, dynamic))
}

/// How what carries the vehicle moves, where the chassis' centre of mass is: a car that drives
/// straight on a truck that turns is not sliding.
fn carrier_motion(
    ctx: &VehicleStepContext<'_>,
    desc: &VehicleDesc,
    before: &Wheels,
    chassis: &ChassisKinematics,
    com: WorldPos,
) -> (Vec3, Vec3) {
    let body = match before.under {
        Under::Unknown => beneath(ctx, desc, chassis),
        Under::Nothing => None,
        Under::On(body) => Some(body),
    };
    body.and_then(|body| carrier(ctx, body, com, desc.chassis.mass_kg))
        .map_or((Vec3::ZERO, Vec3::ZERO), |(ground, _)| {
            (ground.velocity_at(com), ground.angular)
        })
}

/// Finds which of the contacts are on dynamic bodies that move, how those move there, and keeps
/// the bodies in `wheels` for the next step.
fn stand_on(
    ground: &MovingGround<'_>,
    chassis: &ChassisKinematics,
    before: &Wheels,
    found: &mut [Option<Contact>],
    under: &mut [Option<Yielding>; MAX_WHEELS],
    wheels: &mut Wheels,
    (dampers, dt): (&[f32; MAX_WHEELS], f32),
) {
    let mut kept = 0;
    for index in 0..found.len() {
        let Some(contact) = &mut found[index] else {
            continue;
        };
        let known = (0..index).find_map(|i| under[i].filter(|u| u.body == contact.body));
        let mut slot = 0;
        let mut yielding = match known {
            Some(known) => known,
            None => {
                let Some(motion) = ground.motion(contact.body) else {
                    continue;
                };
                let had = [motion.linear, motion.angular];
                let stood = before.stood.iter().flatten();
                let stood = stood.copied().find(|s| s.body == contact.body);
                let went = stood.and_then(|stood| stood.moved(&motion, before.step_s));
                let motion = went.unwrap_or(motion);
                if kept < MAX_STOOD {
                    wheels.stood[kept] = Some(Stood::new(contact.body, had, &motion));
                    kept += 1;
                    slot = kept as u8;
                }
                Yielding {
                    body: contact.body,
                    motion,
                    sharers: 0.0,
                    stood: stood.filter(|_| went.is_some()),
                    was_on: false,
                    slot,
                }
            }
        };
        yielding.was_on = before.stood_on(index) == Some(contact.body);
        wheels.slots[index] = yielding.slot;
        let at = chassis.position.offset(contact.point);
        contact.ground = yielding.motion.velocity_at(at);
        under[index] = Some(yielding);
    }
    let mut slowest = [0.0f32; MAX_STOOD];
    let own_before = |body| {
        let wheels = 0..usize::from(before.count);
        wheels.filter(|w| before.stood_on(*w) == Some(body)).count() as u32
    };
    for index in 0..found.len() {
        let Some(body) = under[index].map(|under| under.body) else {
            continue;
        };
        let now = under.iter().flatten().filter(|u| u.body == body).count() as u32;
        let others = ground.stood_on(body).saturating_sub(own_before(body));
        if let Some((under, contact)) = under[index].as_mut().zip(found[index].as_ref()) {
            under.sharers = (now + others) as f32;
            if let Some(most) = slowest.get_mut(usize::from(under.slot).wrapping_sub(1)) {
                let at = chassis.position.offset(contact.point);
                let yields = under.motion.yields_at(at, contact.normal) * under.sharers;
                *most = most.max(yields * dampers[index] * dt);
            }
        }
    }
    for (stood, slowest) in wheels.stood.iter_mut().flatten().zip(slowest) {
        let known = under.iter().flatten().find(|u| u.body == stood.body);
        if let Some(before) = known.and_then(|known| known.stood) {
            stood.feel(&before, 1.0 / (1.0 + slowest));
        }
    }
}

/// Steps every wheel of one vehicle and what drives them: contacts, suspension, anti-roll bars,
/// then the drivetrain, the wheels' spin and the tyres in substeps. `wheels` is the state to
/// continue from and receives the new one; from [`Wheels::default`], the wheels start rolling
/// with the ground and the engine idles in neutral. A Kinematic vehicle, or a chassis whose motion
/// is not a number, has no wheels on the ground.
pub fn step_vehicle(
    ctx: &VehicleStepContext<'_>,
    model: &VehicleModel,
    fidelity: Fidelity,
    input: &VehicleInput,
    chassis: &ChassisKinematics,
    wheels: &mut Wheels,
) -> ChassisForces {
    let mut out = ChassisForces::default();
    let desc = model.desc();
    let count = desc.wheel_count();
    // A first step, or a model reloaded with other wheels.
    let new = wheels.last.is_none() || usize::from(wheels.count) != count;
    let before = if new {
        Wheels {
            drivetrain: at_rest(model.driveline(), ctx.damage.engine_is_dead()),
            ..Wheels::default()
        }
    } else {
        *wheels
    };
    *wheels = Wheels {
        count: count as u8,
        drivetrain: before.drivetrain,
        last: Some(WorldTransform {
            position: chassis.position,
            rotation: chassis.rotation,
        }),
        velocity: [array(chassis.linear), array(chassis.angular)],
        step_s: ctx.dt,
        ..Wheels::default()
    };
    // The motion since the last pose took as long as that step was, not as this one is.
    let since_s = if before.step_s > 0.0 {
        before.step_s
    } else {
        ctx.dt
    };
    for (state, before) in wheels.states.iter_mut().zip(&before.states) {
        state.spin_rad_s = before.spin_rad_s;
    }
    let p = chassis.position.0;
    if fidelity == Fidelity::Kinematic
        || !(ctx.dt > 0.0 && ctx.dt.is_finite())
        || !(ctx.tick_dt > 0.0 && ctx.tick_dt.is_finite())
        || !finite(chassis.linear)
        || !finite(chassis.angular)
        || !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        || !chassis.rotation.is_normalized()
    {
        return out;
    }
    let mut input = input.sanitised();
    // What turns the propeller: the brake runs it astern. The wheels' assists have no say in it.
    let throttle = input.throttle - input.brake;
    let on = assists::switched_on(&desc.assists, ctx.assists, &input);
    let turn = chassis.rotation;
    let up = turn.rotate(Vec3::Y);
    let com = turn.rotate(vec3(desc.chassis.com_offset));
    let wheel_count = count.max(1) as f32;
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

    // What each axle's wheels stood on after the last step; where they are now is not known yet, and
    // of an axle in the air nothing is.
    let mut grips = [1.0f32; MAX_WHEELS];
    let mut from = 0;
    for (grip, axle) in grips.iter_mut().zip(&desc.axles) {
        let (mut sum, mut on) = (0.0, 0.0);
        for index in from..from + axle.wheel_count() {
            let wheel = &before.states[index];
            if wheel.grounded && !ctx.damage.is_lost(index) {
                let ground = ctx.surfaces.get(wheel.surface);
                sum += ground.grip_at(ctx.wetness) * ctx.damage.tyre_grip(index);
                on += 1.0;
            }
        }
        from += axle.wheel_count();
        if on > 0.0 {
            *grip = sum / on;
        }
    }
    let still = turn.inverse();
    let (carried, turned) =
        carrier_motion(ctx, desc, &before, chassis, chassis.position.offset(com));
    let mut rider = if desc.class.is_two_wheeler() {
        let weighs = desc.chassis.mass_kg * STANDARD_GRAVITY / wheel_count;
        // From how each tyre is bent, as a vehicle that came by the network knows no more.
        let holds = [0, 1].map(|k| {
            let (axle, state) = (&desc.axles[k], &before.states[k]);
            if !state.grounded || ctx.damage.is_lost(k) {
                return [0.0; 2];
            }
            let radius = ctx.damage.radius_m(k, &axle.wheel);
            let reach = axle.wheel.suspension.rest_length_m + radius;
            let point = turn.rotate(vec3(axle.position)) - up * reach;
            let ahead = turn.rotate(-Vec3::Z);
            let across = ahead.cross(Vec3::Y).normalize_or_zero();
            let kg = [ahead, across].map(|to| moved_kg(point, to) / wheel_count);
            Patch::new(
                ctx.tyres.model(),
                &axle.wheel.tyre,
                radius,
                weighs,
                grips[k],
                [0.0; 2],
                [0.0; 2],
                true,
                kg,
                (ctx.dt, ctx.tick_dt),
            )
            .holding(state.deflection_m)
        });
        let ridden = Ridden {
            desc,
            line: model.driveline(),
            damage: &ctx.damage,
            on,
            linear: chassis.linear - carried,
            angular: chassis.angular - turned,
            grips: [grips[0], grips[1]],
            holds,
            dt: ctx.dt,
        };
        Rider::new(&ridden, &mut input, chassis, &before)
    } else {
        Rider::default()
    };
    wheels.fallen = rider.fallen;
    let stability = Stability::new(
        desc,
        model.turning(),
        on,
        input.steer,
        (
            still.rotate(chassis.linear - carried),
            still.rotate(chassis.angular - turned),
        ),
        before.expected_rad_s,
        grips,
        &ctx.damage,
        ctx.dt,
    );
    input.throttle *= stability.throttle;
    if stability.expected_rad_s.is_finite() {
        wheels.expected_rad_s = stability.expected_rad_s;
    }

    let mut corners: [Corner<'_>; MAX_WHEELS] = Default::default();
    let mut spin = [0.0f32; MAX_WHEELS];
    let mut found: [Option<Contact>; MAX_WHEELS] = Default::default();
    let mut ways = [Vec3::ZERO; MAX_AXLES];
    let mut dampers = [0.0f32; MAX_WHEELS];
    let mut first = 0;
    for (axle_index, axle) in desc.axles.iter().enumerate() {
        let count = axle.wheel_count();
        // To the right is a turn against +Y.
        let steer_rad = match rider.steer_rad.filter(|_| axle_index == 0) {
            Some(angle) => angle,
            None => stability.steer(desc, axle_index, on, input.steer),
        };
        for state in &mut wheels.states[first..first + count] {
            state.steer_rad = steer_rad;
        }
        let steer = Quat::from_axis_angle(Vec3::Y, -steer_rad);
        let across = turn.rotate(steer.rotate(Vec3::X));
        ways[axle_index] = across;
        for side in 0..count {
            let sideways = match (count, side) {
                (1, _) => 0.0,
                (_, 0) => -axle.half_track_m,
                _ => axle.half_track_m,
            };
            if ctx.damage.is_lost(first + side) {
                continue;
            }
            let wheel = Wheel {
                axle,
                radius_m: ctx.damage.radius_m(first + side, &axle.wheel),
                mount: turn.rotate(Vec3::new(
                    axle.position[0] + sideways,
                    axle.position[1],
                    axle.position[2],
                )),
                up,
                across,
            };
            let suspension = &axle.wheel.suspension;
            dampers[first + side] = suspension.bump_damping.max(suspension.rebound_damping);
            found[first + side] = contact(ctx, fidelity, chassis, &wheel);
        }
        first += count;
    }
    let bodies = found.iter().flatten().map(|contact| contact.body);
    wheels.under = majority(bodies.clone(), bodies.count()).map_or(Under::Nothing, Under::On);
    // What a wheel stands on may give way, by how many share it.
    let mut under = [None; MAX_WHEELS];
    if let Some(ground) = &ctx.ground {
        stand_on(
            ground,
            chassis,
            &before,
            &mut found[..first],
            &mut under,
            wheels,
            (&dampers, ctx.dt),
        );
    }

    if desc.class.is_two_wheeler() {
        let normals = [0, 1].map(|k| found[k].as_ref().map(|contact| contact.normal));
        rider.feel(desc, &mut input, chassis, normals);
    }

    first = 0;
    for (axle_index, axle) in desc.axles.iter().enumerate() {
        let count = axle.wheel_count();
        let across = ways[axle_index];
        let mut contacts: [Option<(Contact, Vec3, Load)>; 2] = [None, None];
        for (side, slot) in contacts.iter_mut().enumerate().take(count) {
            let index = first + side;
            let Some(contact) = found[index].take() else {
                continue;
            };
            let speed =
                chassis.linear + chassis.angular.cross(contact.point - com) - contact.ground;
            // How fast the suspension shortens as the hub is carried over the ground's plane.
            let closing = -speed.dot(contact.normal) / contact.normal.dot(up).max(GROUND_COSINE);
            let corner_kg = moved_kg(contact.point, contact.normal).min(share_kg);
            let push = |pushed_kg, closing| {
                let suspension = &axle.wheel.suspension;
                let kg = (pushed_kg, corner_kg);
                suspension_force(suspension, contact.compression_m, closing, kg, ctx.dt)
            };
            let mut load = Load {
                full_n: push(corner_kg, closing),
                gives: None,
            };
            if let Some(under) = &under[index] {
                let at = chassis.position.offset(contact.point);
                if let Some(slot) = usize::from(under.slot).checked_sub(1) {
                    let felt = wheels.stood[slot].map(|s| s.felt_at(&under.motion, at));
                    let late = felt.map_or(0.0, |felt| (felt - contact.ground).dot(contact.normal));
                    let steep = contact.normal.dot(up).max(GROUND_COSINE);
                    load.full_n = push(corner_kg, closing + late / steep);
                }
                let last_n = under.last_n(&before.states[index]);
                let (ground_kg, held) = under.answers(at, contact.normal, last_n, before.step_s);
                let kg = pair_kg(corner_kg, ground_kg);
                load.gives = Some(Gives {
                    held_n: held * last_n,
                    own_n: push(kg, closing),
                    kg,
                });
            }
            *slot = Some((contact, speed, load));
        }
        // The anti-roll bar lifts the side that is pressed more and drops the other.
        let squeeze =
            |c: &Option<(Contact, Vec3, Load)>| c.as_ref().map_or(0.0, |c| c.0.compression_m);
        let lean = squeeze(&contacts[0]) - squeeze(&contacts[1]);
        let lost = (first..first + count).any(|wheel| ctx.damage.is_lost(wheel));
        let bar = if count == 2 && !lost {
            axle.anti_roll_n_per_m
                .min(0.5 * share_kg / (ctx.dt * ctx.dt))
                * lean
        } else {
            0.0
        };
        let locked = axle.handbrake && input.handbrake;
        for (side, slot) in contacts.into_iter().enumerate().take(count) {
            let index = first + side;
            let radius = ctx.damage.radius_m(index, &axle.wheel);
            let corner = &mut corners[index];
            corner.inertia = axle.wheel.inertia;
            let sideways = side as f32 - 0.5;
            let brake = match locked {
                true => 1.0,
                false if count == 2 && stability.brakes(desc, axle, sideways) => {
                    (input.brake + stability.brake).min(1.0)
                }
                false => input.brake,
            };
            let full_nm = match rider.brake_nm.filter(|_| !locked && axle_index < 2) {
                Some(held) => held[axle_index],
                None => brake * axle.brake_torque_nm,
            };
            corner.hold_nm = full_nm * ctx.damage.brake(index);
            corner.abs = on.abs && brake > 0.0 && !locked;
            spin[index] = if new {
                -chassis.linear.dot(turn.rotate(Vec3::Z)) / radius
            } else {
                before.states[index].spin_rad_s
            };
            let Some((contact, speed, load)) = slot else {
                corner.hold_nm += axle.wheel.runs_down_rad_s2 * axle.wheel.inertia;
                continue;
            };
            let load = load.with_bar(if side == 0 { bar } else { -bar }, lean, ctx.dt);
            let n = contact.normal;
            let ahead = n.cross(across).normalize_or_zero();
            let right = ahead.cross(n);
            // The mean velocity of this place on the chassis since the last step.
            let went = before.last.map_or(speed, |last| {
                let local = turn.inverse().rotate(contact.point);
                let from = last.position.offset(last.rotation.rotate(local));
                let now = chassis.position.offset(contact.point);
                let carried = under[index].as_ref().and_then(|under| under.carried(now));
                let ground = carried.map_or(contact.ground, |by| by * (1.0 / since_s));
                now.relative_to(from) * (1.0 / since_s) - ground
            });
            let moved = went;
            let went = if (went - speed).length() <= LARGEST_DRIFT_MPS {
                went
            } else {
                speed
            };
            let was = &before.states[index];
            // A state from the network says that a wheel stood, not how deep in its spring.
            let known = !was.grounded || was.compression_m > 0.0;
            let [linear, angular] = before.velocity.map(vec3);
            let then = linear + angular.cross(contact.point - com) - contact.ground;
            if known && !new && drove(moved, then, speed, up) {
                let falls = -speed.dot(n) / n.dot(up).max(GROUND_COSINE);
                let closing = (contact.compression_m - was.compression_m) * (1.0 / since_s);
                wheels.states[index].closing_mps = closing;
                let stop_m = axle.wheel.suspension.travel_m;
                if was.compression_m <= stop_m && contact.compression_m > stop_m {
                    out.stops_mps[index] = blow(closing, was.closing_mps, falls);
                }
            }
            let grip = ctx.surfaces.get(contact.surface);
            // The table is cheaper than the formula it was baked from, and dearer than the brush.
            let tyre: &dyn TyreModel = match (fidelity, ctx.tyres) {
                (Fidelity::Reduced, TyreModelKind::MagicFormula) => model.tyre_table(axle_index),
                _ => ctx.tyres.model(),
            };
            let resistance = if ctx.damage.is_burst(index) {
                axle.wheel.rim_rolling_resistance
            } else {
                axle.wheel.tyre.rolling_resistance
            };
            corner.hold_nm += resistance * grip.rolling_resistance * load * radius;
            corner.bend = before.states[index].deflection_m;
            if new {
                spin[index] = speed.dot(ahead) / radius;
            }
            let mut patch_kg = [ahead, right].map(|to| moved_kg(contact.point, to) / wheel_count);
            let mut holds_n = None;
            if let Some(under) = &under[index] {
                let at = chassis.position.offset(contact.point);
                let last = under.last_force(&before.states[index]);
                let mut holds = [0.0; 2];
                let braced = if under.was_on {
                    before.braced[index]
                } else {
                    [0.0; 2]
                };
                for (k, to) in [ahead, right].into_iter().enumerate() {
                    let (ground_kg, held) = under.answers(at, to, last[k], before.step_s);
                    let held = held.min(braced[k] + BRACES);
                    wheels.braced[index][k] = held;
                    patch_kg[k] = pair_kg(patch_kg[k], ground_kg / (1.0 - held));
                    holds[k] = held * last[k];
                }
                holds_n = Some(holds);
            }
            let mut patch = Patch::new(
                tyre,
                &axle.wheel.tyre,
                radius,
                load,
                grip.grip_at(ctx.wetness) * ctx.damage.tyre_grip(index),
                [speed.dot(ahead), speed.dot(right)],
                [went.dot(ahead), went.dot(right)],
                before.states[index].grounded,
                // Every wheel leans on the chassis the same way at once.
                patch_kg,
                (ctx.dt, ctx.tick_dt),
            );
            patch.holds_n = holds_n;
            // A tyre relaxes over a length that depends on the step's. Its slip is what holds the
            // vehicle, so the bend changes with the length.
            if since_s != ctx.dt {
                let lengths = patch.relaxation_m.iter().zip(patch.relaxation(since_s));
                for (bend, (now, then)) in corner.bend.iter_mut().zip(lengths) {
                    *bend *= now / then;
                }
            }
            corner.ground = Some((patch, contact, [ahead, right]));
        }
        first += count;
    }

    let mut drivetrain = before.drivetrain;
    let hull = desc.hull.as_ref().map(|hull| Hull::new(ctx, hull, chassis));
    let mut propeller = Propeller::default();
    let (corners, spin) = (&mut corners[..count], &mut spin[..count]);
    if let Some(hull) = hull.as_ref().filter(|_| count == 0) {
        propeller = turn_propeller(
            model.driveline(),
            desc,
            throttle,
            ctx.damage.engine(),
            hull.drives(),
            &mut drivetrain,
            ctx.dt,
            ctx.substeps.clamp(1, MAX_SUBSTEPS),
        );
    } else {
        turn_wheels(
            ctx,
            model,
            fidelity,
            &input,
            on.tcs,
            corners,
            spin,
            &mut drivetrain,
        );
        if hull.is_some() {
            let works = ctx.damage.engine();
            propeller =
                propeller_beside_wheels(model.driveline(), desc, throttle, works, &drivetrain);
        }
    }
    // Everything here is finite for a description that validates; an extreme one may still
    // overflow, and then nothing turns and the wheel does nothing (module invariant 6).
    if drivetrain.engine_rad_s.is_finite() && drivetrain.clutch_nm.is_finite() {
        wheels.drivetrain = drivetrain;
    }
    for (index, ((state, corner), spin)) in
        wheels.states.iter_mut().zip(corners).zip(spin).enumerate()
    {
        if !spin.is_finite() {
            continue;
        }
        state.spin_rad_s = *spin;
        let Some((patch, contact, [ahead, right])) = &corner.ground else {
            continue;
        };
        let (load, n) = (patch.load_n, contact.normal);
        let force = corner.force;
        let impulse = (n * load + *ahead * force[0] + *right * force[1]) * ctx.dt;
        if !finite(impulse)
            || !corner
                .bend
                .iter()
                .chain(&corner.slip)
                .all(|b| b.is_finite())
        {
            continue;
        }
        *state = WheelState {
            deflection_m: corner.bend,
            spin_rad_s: *spin,
            steer_rad: state.steer_rad,
            compression_m: contact.compression_m,
            closing_mps: state.closing_mps,
            load_n: load,
            force_n: force,
            slip: corner.slip,
            skid: corner.skid,
            slide_mps: corner.slide_mps,
            grounded: true,
            surface: contact.surface,
            point: array(contact.point),
            normal: array(n),
        };
        if load > 0.0 {
            let ground = under[index].map(|under| under.body);
            out.push(impulse, chassis.position.offset(contact.point), ground);
        }
    }
    let pressure = turn.rotate(vec3(desc.aero.centre_of_pressure));
    let through = chassis.linear + chassis.angular.cross(pressure - com);
    let [ix, iy, iz] = desc.chassis.inertia;
    let per_kg =
        1.0 / desc.chassis.mass_kg + (pressure - com).dot(pressure - com) / ix.min(iy).min(iz);
    let air = assists::air(
        desc,
        through,
        turn.rotate(-Vec3::Z),
        up,
        (moved_kg(pressure, through.normalize_or_zero()), per_kg),
        ctx.dt,
    );
    rider.push(desc, chassis, &mut out, ctx.dt);
    if finite(air) && air != Vec3::ZERO {
        out.push(air, chassis.position.offset(pressure), None);
    }
    if let Some(hull) = &hull {
        wheels.hull = hull.step(ctx, model, &input, chassis, propeller, &mut out);
    }
    out
}

/// Runs a step's substeps: the wheels' spin, the drivetrain and the tyres' bend, with the contacts
/// and the chassis' motion held.
#[allow(clippy::too_many_arguments)]
fn turn_wheels(
    ctx: &VehicleStepContext<'_>,
    model: &VehicleModel,
    fidelity: Fidelity,
    input: &VehicleInput,
    tcs: bool,
    corners: &mut [Corner<'_>],
    spin: &mut [f32],
    drivetrain: &mut Drivetrain,
) {
    let substeps = if fidelity == Fidelity::Reduced {
        1
    } else {
        ctx.substeps.clamp(1, MAX_SUBSTEPS)
    };
    let (share, h) = (1.0 / substeps as f32, ctx.dt / substeps as f32);
    let count = corners.len();
    let mut drive = DriveStep::new(
        model.driveline(),
        model.desc(),
        input,
        ctx.damage.engine(),
        drivetrain,
        spin,
    );
    let target = model.desc().assists.target_slip_ratio;
    let slip =
        |patch: &Patch<'_>| assists::slip_speed(target, patch.params, patch.grip, patch.went_mps);
    // How slow ABS lets each braked wheel turn.
    let mut least = [0.0f32; MAX_WHEELS];
    for (least, corner) in least.iter_mut().zip(corners.iter()) {
        if let (true, Some((patch, ..))) = (corner.abs, &corner.ground) {
            let along = patch.went_mps[0];
            let floor = (along.abs() - slip(patch)).max(0.0) / patch.radius_m;
            *least = floor.copysign(along);
        }
    }
    let way = drive.direction();
    if tcs && input.throttle > 0.0 && way != 0.0 {
        drive.limit_slip(count, |wheel| {
            let (patch, ..) = corners[wheel].ground.as_ref()?;
            Some((patch.went_mps[0] + way * slip(patch)) / patch.radius_m)
        });
    }
    for _ in 0..substeps {
        let mut lines = [TyreLine::default(); MAX_WHEELS];
        let mut ends = [0.0f32; MAX_WHEELS];
        ends[..count].copy_from_slice(spin);
        for _ in 0..TYRE_ROUNDS {
            let mut axes = [Axis::default(); MAX_WHEELS];
            for (index, corner) in corners.iter().enumerate() {
                let inertia = corner.inertia / h;
                axes[index] = Axis {
                    drag: inertia,
                    push: inertia * spin[index],
                    hold: corner.hold_nm,
                    least: least[index],
                };
                if let Some((patch, ..)) = &corner.ground {
                    let line = patch.line(corner.bend, ends[index], h);
                    axes[index].drag += patch.radius_m * line.slope;
                    axes[index].push -= patch.radius_m * line.rest;
                    lines[index] = line;
                }
            }
            drive.speeds(drivetrain, &axes[..count], spin, h, &mut ends[..count]);
        }
        spin.copy_from_slice(&ends[..count]);
        drive.advance(drivetrain, spin, h);
        for (index, corner) in corners.iter_mut().enumerate() {
            let Some((patch, ..)) = &corner.ground else {
                continue;
            };
            if patch.limit_n <= 0.0 {
                corner.bend = [0.0; 2];
                corner.slip = [0.0; 2];
                continue;
            }
            let force = patch.force(&lines[index], spin[index]);
            let force = patch.given(force, spin[index], corner.bend, h);
            let bent = patch.bent(corner.bend, spin[index], h);
            for (mean, force) in corner.force.iter_mut().zip(force) {
                *mean += force * share;
            }
            corner.bend = [0, 1].map(|k| bent.held[k] * patch.relaxation_m[k]);
            corner.slip = bent.held.map(|s| s * bent.dragged);
            corner.skid = bent.skid;
            corner.slide_mps = bent.slide_mps;
        }
    }
    drive.finish(drivetrain);
}
