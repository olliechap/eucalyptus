//! Two-wheelers: the rider who leans, balances and holds the vehicle (vehicles spec, Two-wheelers).
//!
//! `steer` is what the rider wants: a turn, for which the vehicle must lean first. A turn's tyre
//! forces push at the ground, under the centre of mass, and so tip the vehicle out of it; its
//! weight tips it in. The rider steers the front tyre to the force that brings the lean to what
//! the turn wants, which for a lean to the right is first one to the left: countersteer. What the
//! tyres do not give, their weight does by leaning, as a couple about the way the nose points.
//!
//! Turning, braking and pulling share what the ground holds, and neither wheel is let off it: a
//! rider brakes with both brakes by the load on each.

use euc_ecs::{Entity, Resource};
use euc_math::{det, Vec3};

use crate::assists::{most_slip_angle, switched_on};
use crate::drivetrain::Driveline;
use crate::model::vec3;
use crate::wheels::{finite, within, ChassisForces, ChassisKinematics, Wheels};
use crate::{AssistMask, DamageEffects, SeatRole, VehicleDesc, VehicleInput};

const G: f32 = 9.81;
/// Slower than this along its nose, the way a wheel goes is no angle to go by.
const LEAST_WAY_MPS: f32 = 1.0;
/// Which way brakes push a two-wheeler: its speed over the first, less the sine of the slope its nose
/// points up over the second. On level ground this speed alone says it, and where it stands a slope this
/// steep does. Up 20 degrees the slope still counts at up to 1.33 m/s.
const STANDS_MPS: f32 = 0.3;
const STANDS_SLOPE: f32 = 0.1;
/// The most that the rider misjudges the tyres' push across by, as a share of what the slope
/// takes in all. Measured with the example bicycle and motorbike.
const MISJUDGED: f32 = 0.35;

/// Whether somebody holds a two-wheeler up.
fn is_held(desc: &VehicleDesc, on: AssistMask) -> bool {
    on.balance && desc.assists.balance > 0.0
}

/// How fast each two-wheeler's rider moved before the physics step of the tick, in entity order:
/// what one that is thrown off goes on with. A crash is in the chassis' velocity after it.
#[derive(Default)]
pub(crate) struct RiderMotions(Vec<(Entity, Vec3)>);

impl Resource for RiderMotions {}

impl RiderMotions {
    /// Notes one that a rider holds in this tick. `allowed` is what its rules let it use.
    pub fn note(
        &mut self,
        vehicle: Entity,
        desc: &VehicleDesc,
        allowed: AssistMask,
        input: &VehicleInput,
        chassis: &ChassisKinematics,
    ) {
        let on = switched_on(&desc.assists, allowed, input);
        if !desc.class.is_two_wheeler() || !is_held(desc, on) {
            return;
        }
        let seat = desc.seats.iter().find(|seat| seat.role == SeatRole::Driver);
        let com = vec3(desc.chassis.com_offset);
        let arm = seat.map_or(Vec3::ZERO, |seat| vec3(seat.position) - com);
        let velocity = chassis.linear + chassis.angular.cross(chassis.rotation.rotate(arm));
        match self.find(vehicle) {
            Ok(index) => self.0[index].1 = velocity,
            Err(index) => self.0.insert(index, (vehicle, velocity)),
        }
    }

    fn find(&self, vehicle: Entity) -> Result<usize, usize> {
        let bits = vehicle.to_bits();
        self.0.binary_search_by_key(&bits, |(e, _)| e.to_bits())
    }

    pub fn of(&self, vehicle: Entity) -> Option<Vec3> {
        self.find(vehicle).ok().map(|index| self.0[index].1)
    }

    /// The tick is over.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// What the rider does in a step.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Rider {
    /// The front wheel's angle to the right, and what each axle is braked with, in place of the
    /// input's.
    pub steer_rad: Option<f32>,
    pub brake_nm: Option<[f32; 2]>,
    /// Nobody holds it any more.
    pub fallen: bool,
    lift: Lift,
    pull: Pull,
}

/// What the rider's weight is to do about the nose, as a torque.
#[derive(Clone, Copy, Debug, Default)]
struct Lift {
    nose: Vec3,
    /// To the right, on level ground, and the most of it.
    wanted: f32,
    most: f32,
    /// What a push across at the ground does, for each m/s², and what the tyres' does.
    by_push: f32,
    by_tyres: f32,
    /// From standing, 0, to on its way, 1.
    moves: f32,
    /// Brakes load the rear wheel.
    falls_back: bool,
}

/// What the throttle does to a two-wheeler, as accelerations.
#[derive(Clone, Copy, Debug, Default)]
struct Pull {
    /// All of it, and the engine's hold with none of it.
    full: f32,
    held: f32,
    /// The most that the ground holds and that leaves the front wheel down.
    most: f32,
    /// How much of the hold is more than the rear wheel can take.
    over: f32,
}

/// What a rider goes by. The vehicle's motion is over the ground that carries it. All of it follows
/// from what a [`crate::VehicleNetState`] keeps, so that a client's rider does the same.
pub(crate) struct Ridden<'a> {
    pub desc: &'a VehicleDesc,
    pub line: &'a Driveline,
    pub damage: &'a DamageEffects,
    pub on: AssistMask,
    pub linear: Vec3,
    pub angular: Vec3,
    /// How the ground under each wheel grips, and what the tyre gives along and across for each
    /// newton on it.
    pub grips: [f32; 2],
    pub holds: [[f32; 2]; 2],
    pub dt: f32,
}

/// How the vehicle leans and goes, and what follows from it alone. To the right is positive.
struct Pose {
    /// The way it points along the ground, and how it leans from upright about it.
    nose: Vec3,
    angle: f32,
    sin: f32,
    cos: f32,
    /// Along the nose, and square to it.
    speed: f32,
    sideways: f32,
    yaws: f32,
    /// How fast it leans over.
    rate: f32,
    /// How far ahead of the centre of mass each axle is, and how far they are apart.
    places: [f32; 2],
    base: f32,
    /// How high the centre of mass is over the ground, along the vehicle's up.
    height: f32,
}

impl Pose {
    /// `None` for one that points at the sky or the ground.
    fn new(ridden: &Ridden<'_>, chassis: &ChassisKinematics) -> Option<Self> {
        let desc = ridden.desc;
        let turn = chassis.rotation;
        let (up, nose) = (turn.rotate(Vec3::Y), turn.rotate(-Vec3::Z));
        let flat = Vec3::new(nose.x, 0.0, nose.z).normalize_or_zero();
        if flat == Vec3::ZERO {
            return None;
        }
        let side = Vec3::new(-flat.z, 0.0, flat.x);
        let angle = det::atan2(up.dot(side), up.y);
        let places = [0, 1].map(|k| desc.chassis.com_offset[2] - desc.axles[k].position[2]);
        let heights = [0, 1].map(|k| {
            let wheel = &desc.axles[k].wheel;
            let sags = 0.5 * desc.chassis.mass_kg * G / wheel.suspension.spring_n_per_m;
            let reach = wheel.suspension.rest_length_m - sags.min(wheel.suspension.travel_m);
            desc.chassis.com_offset[1] - desc.axles[k].position[1]
                + reach
                + ridden.damage.radius_m(k, wheel)
        });
        Some(Self {
            nose,
            angle,
            sin: det::sin(angle),
            cos: det::cos(angle).max(0.1),
            speed: ridden.linear.dot(flat),
            sideways: ridden.linear.dot(side),
            yaws: -ridden.angular.y,
            rate: ridden.angular.dot(nose),
            places,
            base: (places[0] - places[1]).max(0.1),
            height: (0.5 * (heights[0] + heights[1])).max(0.05),
        })
    }

    /// How much of the weight an axle carries at rest.
    fn share(&self, axle: usize) -> f32 {
        (self.places[1 - axle].abs() / self.base).min(1.0)
    }

    /// The same as the vehicle slows down by this.
    fn carries(&self, slowing: f32) -> [f32; 2] {
        let moves = slowing * self.stands() / (self.base * G);
        [self.share(0) + moves, self.share(1) - moves]
    }

    /// Which way brakes push it: 1 rolling ahead or held on its way down a slope, and -1 rolling back
    /// or held with its nose up one.
    fn ahead(&self) -> f32 {
        within(
            self.speed / STANDS_MPS - self.nose.y / STANDS_SLOPE,
            -1.0,
            1.0,
        )
    }

    /// How high the centre of mass is, straight up.
    fn stands(&self) -> f32 {
        (self.height * self.cos).max(0.05)
    }

    /// The push across at the ground, for each kilogram, that holds this lean.
    fn holds_lean(&self) -> f32 {
        G * self.sin / self.cos
    }

    /// The front wheel's angle that turns it with this acceleration, with no tyre slipping.
    fn turns(&self, across: f32) -> f32 {
        det::atan2(across * self.base, (self.speed * self.speed).max(1e-3))
    }

    /// How fast the tyres slow the vehicle down, and how hard they push it across. Every force is
    /// in proportion to its load, and the loads to how fast it slows down.
    fn given(&self, holds: [[f32; 2]; 2]) -> (f32, f32) {
        // A wheel steered far holds the vehicle back with what it gives across.
        let steer = self.turns(self.yaws * self.speed);
        let (sin, cos) = (det::sin(steer), det::cos(steer));
        let [[along, across], rear] = holds;
        let front = [along * cos - across * sin, along * sin + across * cos];
        let rises = self.stands() / self.base;
        let rest = G * (self.share(0) * front[0] + self.share(1) * rear[0]);
        let slowing = -rest / (1.0 + rises * (front[0] - rear[0])).max(0.1);
        let carries = self.carries(slowing);
        (slowing, G * (carries[0] * front[1] + carries[1] * rear[1]))
    }
}

/// The lean, to the right, that a turn to the right at this acceleration calls for.
pub(crate) fn lean_for(across_mps2: f32, most_rad: f32) -> f32 {
    within(det::atan2(across_mps2, G), -most_rad, most_rad)
}

/// What the rider has settled on for this step, for each kilogram.
struct Plan {
    /// Of `steer` and `brake`, after both had to do with one ground.
    steer: f32,
    brake: f32,
    /// How each wheel holds, and what the rider uses of it at most.
    grip: [f32; 2],
    holds: f32,
    /// How the lean is to speed up.
    hastens: f32,
    /// The inertia about the line on the ground that it leans about.
    about: f32,
    /// The push across at the ground that makes it.
    across: f32,
    /// What the tyres give now.
    slowing: f32,
    given: f32,
}

impl Rider {
    pub fn new(
        ridden: &Ridden<'_>,
        input: &mut VehicleInput,
        chassis: &ChassisKinematics,
        before: &Wheels,
    ) -> Self {
        let (desc, lean) = (ridden.desc, &ridden.desc.lean);
        let mut out = Self {
            fallen: before.fallen,
            ..Self::default()
        };
        let grounded = [0, 1].map(|k| before.states[k].grounded);
        let balances = is_held(desc, ridden.on);
        let pose = Pose::new(ridden, chassis);
        if let Some(pose) = &pose {
            let fast = pose.speed.abs();
            let slides = det::atan2(
                pose.sideways + pose.places[1] * pose.yaws,
                fast.max(LEAST_WAY_MPS),
            );
            out.fallen |= pose.angle.abs() > lean.fallen_rad
                || balances && grounded[1] && fast > lean.slow_mps && slides.abs() > lean.slide_rad;
        }
        if out.fallen {
            *input = VehicleInput::default();
            return out;
        }
        let Some(pose) = pose.filter(|_| balances) else {
            return out;
        };
        let plan = Plan::new(ridden, input, &pose);
        out.steer_rad = Some(plan.steers(ridden, &pose));
        out.lift = plan.lift(ridden, &pose, grounded[0] || grounded[1]);
        plan.brakes_and_pulls(ridden, &pose, before, &mut out);
        out
    }

    /// Goes by the ground that each wheel has found in this step, by its normal.
    pub fn feel(
        &mut self,
        desc: &VehicleDesc,
        input: &mut VehicleInput,
        chassis: &ChassisKinematics,
        normals: [Option<Vec3>; 2],
    ) {
        // A slope pushes at the wheels from the side too.
        let right = self.lift.nose.cross(Vec3::Y).normalize_or_zero();
        let (mut sum, mut steep, mut on) = (0.0, 0.0, 0.0f32);
        for normal in normals.into_iter().flatten() {
            let up = normal.y.max(0.1);
            sum += normal.dot(right) / up;
            steep += Vec3::new(normal.x, 0.0, normal.z).length() / up;
            on += 1.0;
        }
        let slope = sum / on.max(1.0);
        // Tyres that hold it up the slope take weight off the ground's own push.
        let pushes = (self.lift.by_push * G + self.lift.by_tyres * slope) * slope;
        self.lift.wanted += pushes;
        // How a tyre is bent tells its push only roughly. Where the vehicle stands, what is left over
        // is misjudged, but for what a carrier that turns or speeds up gives it.
        let left = self.lift.by_tyres + pushes;
        let most =
            (1.0 - self.lift.moves) * MISJUDGED * self.lift.by_push * G * steep / on.max(1.0);
        self.lift.wanted -= within(left, -most, most);
        if let Some(normal) = normals[1] {
            let rises = rises(desc, chassis, normal);
            self.keep_down(input, rises);
            // Brakes that hold a vehicle on its way back lift its nose too.
            if self.lift.falls_back && normals[0].is_none() {
                self.brake_nm = self.brake_nm.map(|nm| nm.map(|nm| nm * (1.0 - rises)));
            }
        }
    }

    /// Holds the throttle to what the vehicle can take, its nose as far up as this.
    fn keep_down(&self, input: &mut VehicleInput, rises: f32) {
        let Pull {
            full,
            held,
            most,
            over,
        } = self.pull;
        if self.steer_rad.is_none() || input.throttle <= 0.0 && over <= 0.0 {
            return;
        }
        let most = most * (1.0 - rises);
        // From all of the hold to all of the pull.
        let range = (full + held).max(1e-3);
        let throttle = input.throttle.min((most + held) / range);
        input.throttle = throttle.max((over / range).min(1.0));
    }

    /// The rider's weight, as two impulses about the centre of mass.
    pub fn push(
        &self,
        desc: &VehicleDesc,
        chassis: &ChassisKinematics,
        out: &mut ChassisForces,
        dt: f32,
    ) {
        let up = chassis.rotation.rotate(Vec3::Y);
        let com = chassis.rotation.rotate(vec3(desc.chassis.com_offset));
        let Lift {
            nose, wanted, most, ..
        } = self.lift;
        let couple = nose * (desc.assists.balance * within(wanted, -most, most));
        let force = couple.cross(up) * (0.5 * dt);
        if force == Vec3::ZERO || !finite(force) {
            return;
        }
        for (force, arm) in [(force, up), (-force, -up)] {
            out.push(force, chassis.position.offset(com + arm), None);
        }
    }
}

impl Plan {
    fn new(ridden: &Ridden<'_>, input: &VehicleInput, pose: &Pose) -> Self {
        let (desc, lean) = (ridden.desc, &ridden.desc.lean);
        let grip = [0, 1].map(|k| ridden.grips[k] * desc.axles[k].wheel.tyre.peak_mu);
        let holds = G * lean.grip_share * grip[0].min(grip[1]);
        // One ground: asking for all of two things gets a part of each.
        let whole = (input.steer * input.steer + input.brake * input.brake)
            .sqrt()
            .max(1.0);
        let steer = input.steer / whole;
        let tightest = det::tan(lock(ridden, pose)) / pose.base;
        let most = (lean.turn_share * holds)
            .min(G * det::tan(lean.most_rad))
            .min(pose.speed * pose.speed * tightest);
        let aim = det::atan2(steer * most, G);

        let pace = lean.pace_rad_s.min(0.5 / ridden.dt);
        let leans = 0.5 * pace * (aim - pose.angle);
        let leans = within(leans, -lean.rate_rad_s, lean.rate_rad_s);
        let hastens = 2.0 * pace * (leans - pose.rate);
        let (mass, height) = (desc.chassis.mass_kg, pose.height);
        let about = desc.chassis.inertia[2] + mass * height * height;
        // A push to the right leans it to the left.
        let changes = about * hastens / (mass * height * pose.cos);
        let changes = within(changes, -lean.counter_mps2, lean.counter_mps2);
        let (slowing, given) = pose.given(ridden.holds);
        Self {
            steer,
            brake: input.brake / whole,
            grip,
            holds,
            hastens,
            about,
            across: within(pose.holds_lean() - changes, -holds, holds),
            slowing,
            given,
        }
    }

    /// The front wheel's angle.
    fn steers(&self, ridden: &Ridden<'_>, pose: &Pose) -> f32 {
        let (desc, lean) = (ridden.desc, &ridden.desc.lean);
        let fast = pose.speed.abs();
        // Slowly the lock says how it turns, but no more and no less than the rider can lean
        // against.
        let turns = |by: f32| pose.turns(within(pose.holds_lean() + by, -self.holds, self.holds));
        let by_lock = within(
            self.steer * lock(ridden, pose),
            turns(-lean.counter_mps2),
            turns(lean.counter_mps2),
        );
        // Fast it is the slip of the front tyre that says it. Braking moves load to the front, and
        // pulls at the ground beside a leaned vehicle's centre of mass, which turns it out of its
        // turn: the front makes up for it, and the rear eases.
        let carries = pose.carries(self.slowing).map(|c| c.clamp(0.05, 1.0));
        let evens = self.slowing * pose.height * pose.sin / pose.base;
        let needs = [
            pose.share(0) * self.across + evens,
            pose.share(1) * self.across - evens,
        ];
        // The brush's slip for a share of what it holds, from none to where all of it slides. A tyre
        // that brakes slips along too, and gives less across for each part of its slip.
        let slip = |k: usize| {
            let across = needs[k] / (G * carries[k] * self.grip[k]).max(1e-3);
            let along = self.slowing / (G * self.grip[k]).max(1e-3);
            let part = (across * across + along * along).sqrt().max(1e-3);
            let slip = 1.0 - det::pow(1.0 - part.min(lean.slip_share), 1.0 / 3.0);
            let most = most_slip_angle(&desc.axles[k].wheel.tyre, ridden.grips[k]);
            slip * most * across / part
        };
        // The front wheel's way over the ground, and what it is once the rear has followed.
        let way = det::atan2(
            pose.sideways + pose.places[0] * pose.yaws,
            fast.max(LEAST_WAY_MPS),
        );
        let settled = pose.turns(self.across) - slip(1);
        let yaws = self.across / fast.max(lean.slow_mps);
        let by_slip =
            settled + (way - settled) * lean.follow + slip(0) + lean.steady_s * (yaws - pose.yaws);
        let angle = by_lock + (by_slip - by_lock) * blend(ridden, pose);
        let most = whole_lock(ridden);
        let angle = within(angle, -most, most) + ridden.damage.misaligned_rad();
        // Numbers past any vehicle's may cancel out to none.
        if angle.is_finite() {
            angle
        } else {
            0.0
        }
    }

    /// What the rider's weight does about the nose: all that the tyres do not.
    fn lift(&self, ridden: &Ridden<'_>, pose: &Pose, on_ground: bool) -> Lift {
        let (desc, lean) = (ridden.desc, &ridden.desc.lean);
        let mass = desc.chassis.mass_kg;
        let by_push = mass * pose.height * pose.cos;
        let tips = mass * G * pose.height;
        let (wanted, most) = if on_ground {
            let falls = pose.height * mass * (G * pose.sin - self.given * pose.cos);
            (self.about * self.hastens - falls, lean.couple_share * tips)
        } else {
            let own = desc.chassis.inertia[2];
            (own * self.hastens, lean.air_share * tips)
        };
        Lift {
            nose: pose.nose,
            wanted,
            most,
            by_push,
            by_tyres: if on_ground { by_push * self.given } else { 0.0 },
            moves: (pose.speed.abs().max(pose.sideways.abs()) / STANDS_MPS).min(1.0),
            falls_back: pose.ahead() < 0.0,
        }
    }

    /// What is left of the ground to brake and to pull with, as far as both wheels stay on it.
    fn brakes_and_pulls(&self, ridden: &Ridden<'_>, pose: &Pose, before: &Wheels, out: &mut Rider) {
        let (desc, lean) = (ridden.desc, &ridden.desc.lean);
        let wheels = [0, 1].map(|k| &desc.axles[k].wheel);
        let mass = desc.chassis.mass_kg;
        let uses = pose
            .holds_lean()
            .abs()
            .max(self.given.abs())
            .min(self.holds);
        let left = (self.holds * self.holds - uses * uses).max(0.0).sqrt();
        // The more of the ground the turn uses, the more the rear needs to hold it with.
        let eases = 1.0 - lean.ease_rear * uses / self.holds.max(1e-3);
        let lifts = |arm: f32| G * arm.max(0.0) / pose.stands();
        // Brakes load the wheel that is ahead on its way: the rear one of a vehicle that rolls back, or
        // that stands with its nose up a slope. Between the two ways neither is loaded much.
        let ahead = pose.ahead();
        let lifted = if ahead >= 0.0 {
            eases * (1.0 - lean.keep_rear) * lifts(pose.places[0])
        } else {
            (1.0 - lean.keep_front) * lifts(-pose.places[1])
        };
        let stops = left.min(lifted / ahead.abs().max(0.1));
        let pulls = left.min((1.0 - lean.keep_front) * lifts(-pose.places[1]));

        let slows = self.brake * stops;
        let parts = pose.carries(ahead * slows).map(|part| part.max(0.0));
        let slowed = parts.map(|part| slows * part);
        // The engine holds the rear wheel back too. The rear brakes with that first, and a touch of
        // throttle takes off what is too much.
        let train = &before.drivetrain;
        let radius = wheels[1].radius_m;
        let output = pose.speed.abs() / radius;
        let turning = before.states[1].spin_rad_s.max(output);
        let held = ridden.line.held_back(desc, train.gear, turning) / radius / mass;
        let (nm, turns) = ridden
            .line
            .pull(desc, train.gear.max(1), output)
            .unwrap_or_default();
        let with = [0.0, if train.gear > 0 { turns } else { 0.0 }];
        out.brake_nm = Some([0, 1].map(|k| {
            let by_engine = if k == 1 { held.min(slowed[1]) } else { 0.0 };
            // What turns with a wheel slows down with it.
            let inertia = wheels[k].inertia + with[k];
            let turns = inertia * self.slowing.clamp(0.0, slows) / wheels[k].radius_m;
            let brakes = (slowed[k] - by_engine) * mass * wheels[k].radius_m + turns;
            brakes.min(desc.axles[k].brake_torque_nm)
        }));
        // A clutch that slips takes what the engine gives at its own speed.
        let nm = nm * ridden.line.slipping(desc, train);
        let turns = with[1] + wheels[0].inertia + wheels[1].inertia;
        // A light brake never lets through less than none does.
        let may = slowed[1].max(lean.coast_share * left * parts[1]);
        out.pull = Pull {
            full: nm / radius / (mass + turns / (radius * radius)),
            held,
            most: pulls,
            over: (held - may).max(0.0),
        };
    }
}

/// How far up the nose soon is, from 0, on the ground, to 1, as far as the rider lets it. `normal` is
/// the ground's under the rear wheel: over a crest or a bump, or as the vehicle is thrown upright, the
/// nose may still rise.
fn rises(desc: &VehicleDesc, chassis: &ChassisKinematics, normal: Vec3) -> f32 {
    let [up, nose, right] = [Vec3::Y, -Vec3::Z, Vec3::X].map(|to| chassis.rotation.rotate(to));
    let lifts = det::atan2(nose.dot(normal), up.dot(normal));
    let soon = lifts + desc.lean.look_s * chassis.angular.dot(right);
    (soon / desc.lean.lift_rad).clamp(0.0, 1.0)
}

/// How far a two-wheeler is from being steered by its lock, 0, to being steered by its lean, 1.
fn blend(ridden: &Ridden<'_>, pose: &Pose) -> f32 {
    let slow = ridden.desc.lean.slow_mps;
    ((pose.speed.abs() - slow) / slow).clamp(0.0, 1.0)
}

fn whole_lock(ridden: &Ridden<'_>) -> f32 {
    ridden.desc.axles[0].max_steer_rad.abs() * ridden.damage.steering()
}

/// The lock that a turn takes: at a speed at which the ground holds the tightest one, some is left
/// to balance with.
fn lock(ridden: &Ridden<'_>, pose: &Pose) -> f32 {
    whole_lock(ridden) * (1.0 - ridden.desc.lean.spare_lock * blend(ridden, pose))
}
