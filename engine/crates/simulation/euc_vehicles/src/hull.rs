//! A hull on the water: what it floats by, what the water holds it back with, its propeller and
//! its rudder (vehicles spec, Two-wheelers, boats and aircraft).
//!
//! Each buoyancy point is an upright column of the hull. The step asks the water once for all of
//! them, and then solves the hull's motion at the end of the step together with every push that
//! depends on it: a push is what the water gives a hull that has moved, so no drag turns a motion
//! round, no light hull swings up, and at rest the water carries exactly the weight.
//!
//! A step from tick `t` reads the water as it is at `t`, whichever way the vehicle is stepped.

use euc_ecs::{Resource, World};
use euc_env_water::{WaterQuery, WaterSample, WaterWorld};
use euc_math::{det, DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, PhysicsWorldDesc};
use serde::{Deserialize, Serialize};

use crate::assists::AIR_DENSITY;
use crate::desc::{HullDesc, VehicleDesc, MAX_BUOYANCY_POINTS};
use crate::model::{vec3, VehicleModel};
use crate::ride::{solve, Ride};
use crate::wheels::finite;
use crate::{ChassisForces, ChassisKinematics, VehicleInput, VehicleStepContext};

/// What a cubic metre of water weighs, in kg.
pub const WATER_DENSITY: f32 = 1000.0;
/// The fastest that water is taken to run, and apart from that to rise or fall, where it pushes a
/// hull. A rapid runs at 3 m/s. A level that is moved in 0 ticks rises at its whole height in one,
/// which is no speed to throw a boat up with.
pub const MAX_WATER_MPS: f32 = 10.0;
/// What a plate as low and broad as a rudder is pushed aside with, over the pressure of the water it
/// meets, its area and the sine of the angle.
const RUDDER_LIFT: f32 = 3.0;
/// More drag than this, in N for each m/s, holds a hull no better, and its numbers would overflow.
const HARDEST_DRAG: f32 = 1e9;
/// How far above a hull water is looked for: it may have sunk.
const DEEPEST_M: f64 = 1.0e6;
/// Rounds to where a hull floats, and how near to it, in metres, is near enough.
const ROUNDS: usize = 40;
const NEAR_M: f32 = 1e-5;

/// Which water a world's hulls float on. [`crate::VehiclesPlugin`] inserts the default.
///
/// A world that has a [`WaterWorld`] as a resource floats them on that, and where that has no water
/// it is dry. Without one there is the flat sea of `sea_level_m`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleWater {
    /// World height of the sea in a world without a [`WaterWorld`]; `None` for no sea.
    pub sea_level_m: Option<f64>,
    /// The game's tick that the last vehicle step started from, or the coming one does, where that
    /// is not how many ticks physics has stepped: whoever steps a networked world writes it before
    /// each step. A moving water is at the place it has at that tick.
    pub tick: Option<u64>,
}

impl Default for VehicleWater {
    fn default() -> Self {
        Self {
            sea_level_m: Some(0.0),
            tick: None,
        }
    }
}

impl Resource for VehicleWater {}

/// The water that one step reads.
#[derive(Clone, Copy)]
pub struct StepWater<'a> {
    pub query: &'a dyn WaterQuery,
    /// The tick the step starts from, which `query` is asked at.
    pub tick: u64,
    /// The world's gravity: water is as heavy as what it carries.
    pub gravity: Vec3,
    /// How many substeps physics adds that in, over a tick.
    pub substeps: u32,
}

impl<'a> StepWater<'a> {
    pub fn new(query: &'a dyn WaterQuery, tick: u64, physics: &PhysicsWorldDesc) -> Self {
        Self {
            query,
            tick,
            gravity: physics.gravity,
            substeps: u32::from(physics.substeps),
        }
    }
}

/// The water of a world, asked by the ticks of its physics.
pub(crate) enum WorldWater<'a> {
    Sea(f64),
    World { water: &'a WaterWorld, tick_hz: u32 },
}

impl<'a> WorldWater<'a> {
    pub fn of(world: &'a World, tick_hz: u32) -> Option<Self> {
        if let Some(water) = world.resource::<WaterWorld>() {
            return Some(Self::World { water, tick_hz });
        }
        let sea = world.resource::<VehicleWater>()?.sea_level_m?;
        sea.is_finite().then_some(Self::Sea(sea))
    }

    /// The water's own tick at a tick of physics: the last that has begun.
    fn tick(&self, tick: u64) -> u64 {
        match self {
            Self::World { water, tick_hz } if water.tick_hz() != *tick_hz => {
                let there = u128::from(tick) * u128::from(water.tick_hz());
                u64::try_from(there / u128::from((*tick_hz).max(1))).unwrap_or(u64::MAX)
            }
            _ => tick,
        }
    }
}

fn flat(level_m: f64) -> WaterSample {
    WaterSample {
        surface_height_m: level_m,
        normal: Vec3::Y,
        flow_mps: Vec3::ZERO,
        depth_m: f32::INFINITY,
        body: None,
    }
}

impl WaterQuery for WorldWater<'_> {
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample> {
        match self {
            Self::Sea(level) => Some(flat(*level)),
            Self::World { water, .. } => water.sample(pos, self.tick(tick)),
        }
    }

    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]) {
        match self {
            Self::Sea(level) => {
                let count = positions.len().min(out.len());
                out[..count].fill(Some(flat(*level)));
            }
            Self::World { water, .. } => water.sample_batch(positions, self.tick(tick), out),
        }
    }

    fn has_water(&self, bounds: &DAabb) -> bool {
        match self {
            Self::Sea(level) => bounds.min.0.y <= *level,
            Self::World { water, .. } => water.has_water(bounds),
        }
    }
}

/// The tick that a world's coming step starts from: what the game wrote, or how many ticks physics
/// has `stepped`.
pub(crate) fn tick_of(world: &World, stepped: u64) -> u64 {
    world
        .resource::<VehicleWater>()
        .and_then(|water| water.tick)
        .unwrap_or(stepped)
}

/// A hull after a step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct HullState {
    /// How much of its volume is under water, 0 to 1.
    pub immersed: f32,
    /// Where the rudder stands, to the right.
    pub rudder_rad: f32,
    /// What the propeller pushes with, negative astern.
    pub thrust_n: f32,
}

impl HullState {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The water at a hull's points, and at its propeller last: how high it stands over each.
struct Soundings {
    count: usize,
    /// Metres of water over the point, negative above the surface, and how the water moves.
    found: [Option<(f32, Vec3)>; MAX_BUOYANCY_POINTS + 1],
}

/// Asks the water about a whole hull; nothing where all of it is dry land.
fn sound(
    water: &StepWater<'_>,
    hull: &HullDesc,
    position: WorldPos,
    turn: Quat,
) -> Option<Soundings> {
    let points = &hull.buoyancy_points;
    let count = points.len().min(MAX_BUOYANCY_POINTS);
    let mut places = [position; MAX_BUOYANCY_POINTS + 1];
    let own = points.iter().map(|p| p.position).take(count);
    let mut reach = 0.0f32;
    for (index, point) in own
        .chain(std::iter::once(hull.propeller_position))
        .enumerate()
    {
        let arm = turn.rotate(vec3(point));
        places[index] = position.offset(arm);
        let half = points.get(index).map_or(0.0, |p| 0.5 * p.height_m);
        reach = reach.max(arm.length() + half);
    }
    let reach = f64::from(reach);
    let at = position.0;
    let bounds = DAabb {
        min: WorldPos(DVec3::new(at.x - reach, at.y - reach, at.z - reach)),
        max: WorldPos(DVec3::new(at.x + reach, at.y + DEEPEST_M, at.z + reach)),
    };
    if !water.query.has_water(&bounds) {
        return None;
    }
    let mut samples = [None; MAX_BUOYANCY_POINTS + 1];
    water
        .query
        .sample_batch(&places[..=count], water.tick, &mut samples[..=count]);
    let mut found = [None; MAX_BUOYANCY_POINTS + 1];
    for ((slot, sample), place) in found.iter_mut().zip(&samples).zip(&places) {
        *slot = sample.map(|sample| {
            let over = (sample.surface_height_m - place.0.y) as f32;
            (over, held(sample.flow_mps))
        });
    }
    Some(Soundings { count, found })
}

/// The water's own speed as it counts for a hull: [`MAX_WATER_MPS`].
fn held(flow: Vec3) -> Vec3 {
    if !finite(flow) {
        return Vec3::ZERO;
    }
    let along = Vec3::new(flow.x, 0.0, flow.z);
    let speed = along.length();
    let share = if speed > MAX_WATER_MPS {
        MAX_WATER_MPS / speed
    } else {
        1.0
    };
    let rises = flow.y.clamp(-MAX_WATER_MPS, MAX_WATER_MPS);
    along * share + Vec3::Y * rises
}

/// How much of a hull in a world is under water where it is shown, 0 to 1.
pub(crate) fn immersed(
    world: &World,
    physics: &PhysicsWorld,
    desc: &VehicleDesc,
    chassis: &ChassisKinematics,
) -> f32 {
    let Some((hull, query)) = desc
        .hull
        .as_ref()
        .zip(WorldWater::of(world, physics.desc().tick_hz))
    else {
        return 0.0;
    };
    let water = StepWater::new(&query, tick_of(world, physics.tick()), physics.desc());
    let Some(soundings) = sound(&water, hull, chassis.position, chassis.rotation) else {
        return 0.0;
    };
    let (mut under, mut whole) = (0.0, 0.0);
    for (point, found) in hull.buoyancy_points.iter().zip(&soundings.found) {
        whole += point.volume_m3;
        if let Some((over, _)) = found {
            under += point.volume_m3 * (over / point.height_m + 0.5).clamp(0.0, 1.0);
        }
    }
    if whole > 0.0 && whole.is_finite() {
        under / whole
    } else {
        0.0
    }
}

/// Whether any of the hull is under water, for a vehicle that would rest.
pub(crate) fn is_wet(
    water: Option<&StepWater<'_>>,
    desc: &VehicleDesc,
    chassis: &ChassisKinematics,
) -> bool {
    let (Some(water), Some(hull)) = (water, &desc.hull) else {
        return false;
    };
    let Some(soundings) = sound(water, hull, chassis.position, chassis.rotation) else {
        return false;
    };
    let mut points = hull.buoyancy_points.iter().zip(&soundings.found);
    points.any(|(point, found)| found.is_some_and(|(over, _)| over + 0.5 * point.height_m > 0.0))
}

/// The motion at the end of a step: three numbers of the velocity and three of the spin, in the
/// chassis' axes, with all that pushes the more the faster it goes.
struct Motion {
    /// The lower half of a symmetric matrix: what holds the motion back.
    by: [[f64; 6]; 6],
    /// The lower half of one whose upper half is its negative: what only turns the motion.
    turns: [[f64; 6]; 6],
    to: [f64; 6],
}

impl Motion {
    fn new(mass_kg: f32, inertia: [f32; 3], linear: Vec3, angular: Vec3) -> Self {
        let has = [
            mass_kg, mass_kg, mass_kg, inertia[0], inertia[1], inertia[2],
        ];
        let goes = [
            linear.x, linear.y, linear.z, angular.x, angular.y, angular.z,
        ];
        let mut out = Self {
            by: [[0.0; 6]; 6],
            turns: [[0.0; 6]; 6],
            to: [0.0; 6],
        };
        for k in 0..6 {
            out.by[k][k] = f64::from(has[k]);
            out.to[k] = f64::from(has[k]) * f64::from(goes[k]);
        }
        out
    }

    /// `impulse` at `arm` from the centre of mass, whatever the vehicle does.
    fn push(&mut self, arm: Vec3, impulse: Vec3) {
        let twist = arm.cross(impulse);
        let all = [impulse.x, impulse.y, impulse.z, twist.x, twist.y, twist.z];
        for (to, by) in self.to.iter_mut().zip(all) {
            *to += f64::from(by);
        }
    }

    /// At `arm`, an impulse along `way` of `per_mps` for each metre a second that the vehicle goes
    /// slower that way there than `goal`.
    fn hold(&mut self, arm: Vec3, way: Vec3, per_mps: f32, goal: f32) {
        let twist = arm.cross(way);
        let all = [way.x, way.y, way.z, twist.x, twist.y, twist.z].map(f64::from);
        let per = f64::from(per_mps);
        for row in 0..6 {
            let part = per * all[row];
            for (by, all) in self.by[row].iter_mut().zip(all).take(row + 1) {
                *by += part * all;
            }
            self.to[row] += part * f64::from(goal);
        }
    }

    /// At `arm`, a lift of `per_mps` for each metre a second that the vehicle goes there through
    /// water that moves as `flow`, square to that motion and to the chassis' right: up for one that
    /// goes ahead. It is square to the motion at the end of the step too, so it does no work and no
    /// hull gains from it.
    fn lift(&mut self, arm: Vec3, per_mps: f32, flow: Vec3) {
        let part = |way: Vec3| {
            let twist = arm.cross(way);
            [way.x, way.y, way.z, twist.x, twist.y, twist.z].map(f64::from)
        };
        let (up, back) = (part(Vec3::Y), part(Vec3::Z));
        let per = f64::from(per_mps);
        for row in 0..6 {
            for column in 0..row {
                self.turns[row][column] += per * (up[row] * back[column] - back[row] * up[column]);
            }
            self.to[row] += per * (up[row] * f64::from(flow.z) - back[row] * f64::from(flow.y));
        }
    }

    /// The velocity and the spin, by elimination. What holds the motion back is never negative and
    /// the rest only turns it, so no pivot is 0. Nothing if the numbers overflowed.
    fn solve(self) -> Option<[Vec3; 2]> {
        let mut all = [[0.0f64; 6]; 6];
        for (row, (by, turns)) in self.by.iter().zip(&self.turns).enumerate() {
            all[row][row] = by[row];
            for (column, (by, turns)) in by.iter().zip(turns).enumerate().take(row) {
                all[row][column] = by + turns;
                all[column][row] = by - turns;
            }
        }
        let mut x = self.to;
        for k in 0..6 {
            let from = all[k];
            if !(from[k] > 0.0 && from[k].is_finite()) {
                return None;
            }
            for row in k + 1..6 {
                let share = all[row][k] / from[k];
                for (to, from) in all[row].iter_mut().zip(from).skip(k) {
                    *to -= share * from;
                }
                x[row] -= share * x[k];
            }
        }
        for row in (0..6).rev() {
            for k in row + 1..6 {
                x[row] -= all[row][k] * x[k];
            }
            x[row] /= all[row][row];
        }
        let x = x.map(|x| x as f32);
        let out = [Vec3::new(x[0], x[1], x[2]), Vec3::new(x[3], x[4], x[5])];
        (finite(out[0]) && finite(out[1])).then_some(out)
    }
}

fn axis(k: usize) -> Vec3 {
    [Vec3::X, Vec3::Y, Vec3::Z][k]
}

/// What a point's drag is, whole under water and for all of the hull, at this speed through the
/// water: across, up and along, in N for each m/s.
fn drags(hull: &HullDesc, through: Vec3) -> [f32; 3] {
    let along = hull.linear_drag + hull.quadratic_drag * through.length();
    [along * hull.side_drag, hull.heave_drag, along].map(|drag| drag.min(HARDEST_DRAG))
}

/// What planing lifts a whole hull with for each square metre it lies on the water with.
fn lifts(hull: &HullDesc, ahead_mps: f32) -> f32 {
    let over = ahead_mps * ahead_mps - hull.planing_speed_mps * hull.planing_speed_mps;
    if ahead_mps > 0.0 && over > 0.0 {
        0.5 * WATER_DENSITY * hull.planing_lift * over
    } else {
        0.0
    }
}

/// How a propeller turns in one step.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Propeller {
    /// Its speed as a share of what it has at the redline, negative astern.
    pub turns: f32,
    /// What the engine gives it, in W. `None` for a hull without one, which has no shaft to give
    /// out.
    pub power_w: Option<f32>,
}

impl Propeller {
    /// Its push while it goes ahead through the water at `ahead_mps`: by its speed, and never more
    /// than its power moves it with.
    fn thrust(&self, hull: &HullDesc, ahead_mps: f32) -> f32 {
        let share = if self.turns < 0.0 {
            hull.astern_share
        } else {
            1.0
        };
        let most = hull.max_thrust_n * share * self.turns * self.turns.abs();
        let with = ahead_mps * self.turns.signum();
        match self.power_w {
            Some(power) if with > 0.0 => {
                let held = (power / with).max(0.0);
                most.clamp(-held, held)
            }
            _ => most,
        }
    }
}

/// A hull in one step, with the water it found.
pub(crate) struct Hull {
    soundings: Option<Soundings>,
}

impl Hull {
    pub fn new(ctx: &VehicleStepContext<'_>, hull: &HullDesc, chassis: &ChassisKinematics) -> Self {
        let soundings = ctx
            .water
            .as_ref()
            .and_then(|water| sound(water, hull, chassis.position, chassis.rotation));
        Self { soundings }
    }

    /// The propeller bites.
    pub fn drives(&self) -> bool {
        self.soundings
            .as_ref()
            .and_then(|s| s.found[s.count])
            .is_some_and(|(over, _)| over > 0.0)
    }

    /// The water's pushes in one step, with the propeller as it turns in it.
    pub fn step(
        &self,
        ctx: &VehicleStepContext<'_>,
        model: &VehicleModel,
        input: &VehicleInput,
        chassis: &ChassisKinematics,
        propeller: Propeller,
        out: &mut ChassisForces,
    ) -> HullState {
        let desc = model.desc();
        let mut state = HullState::default();
        let (Some(hull), Some(water)) = (&desc.hull, &ctx.water) else {
            return state;
        };
        state.rudder_rad = (input.steer * ctx.damage.steering() + ctx.damage.misaligned_rad())
            .clamp(-1.0, 1.0)
            * hull.max_rudder_rad;
        let Some(soundings) = &self.soundings else {
            return state;
        };
        let back = chassis.rotation.inverse();
        let com = vec3(desc.chassis.com_offset);
        let up = back.rotate(Vec3::Y);
        let falls = back.rotate(water.gravity) * ctx.dt;
        // Physics adds gravity a substep at a time, so a body that is held up ends each tick with a
        // part of its fall. What it goes on with is the rest of its velocity.
        let part = 0.5 - 0.5 / water.substeps.max(1) as f32;
        let linear = back.rotate(chassis.linear) - falls * part;
        let angular = back.rotate(chassis.angular);
        let (mass, inertia) = (desc.chassis.mass_kg, desc.chassis.inertia);
        let mut motion = Motion::new(mass, inertia, linear + falls, angular);
        let whole: f32 = hull.buoyancy_points.iter().map(|p| p.volume_m3).sum();
        let heavy = WATER_DENSITY * -water.gravity.y.min(0.0) * ctx.damage.hull();
        let goes = |arm: Vec3, flow: Vec3| linear + angular.cross(arm) - flow;
        for (point, found) in hull.buoyancy_points.iter().zip(&soundings.found) {
            let Some((over, flow)) = *found else { continue };
            let height = point.height_m;
            let depth = over + 0.5 * height;
            let arm = vec3(point.position) - com;
            let flow = back.rotate(flow);
            let through = goes(arm, flow);
            // Where it will be if nothing pushed it.
            let then = depth - ctx.dt * through.dot(up);
            if then <= 0.0 {
                continue;
            }
            let share = point.volume_m3 / whole;
            let under = (depth / height).clamp(0.0, 1.0);
            state.immersed += share * under;
            let area = point.volume_m3 / height;
            let carries = heavy * point.volume_m3;
            let ahead_mps = -through.z;
            let lift = lifts(hull, ahead_mps) * area * up.y.max(0.0) * (then / height).min(1.0);
            if lift > 0.0 {
                let per = (lift / ahead_mps).min(HARDEST_DRAG);
                motion.lift(arm, per * ctx.dt, flow);
            }
            if then >= height {
                motion.push(arm, up * (carries * ctx.dt));
            } else {
                let stiff = carries / height;
                motion.push(arm, up * (stiff * depth * ctx.dt));
                motion.hold(arm, up, stiff * ctx.dt * ctx.dt, flow.dot(up));
            }
            let mut drags = drags(hull, through);
            if then >= height {
                drags[1] = drags[2];
            }
            for (k, drag) in drags.into_iter().enumerate() {
                let way = axis(k);
                motion.hold(arm, way, drag * share * under * ctx.dt, flow.dot(way));
            }
        }
        if let Some((_, flow)) = soundings.found[soundings.count].filter(|(over, _)| *over > 0.0) {
            let arm = vec3(hull.propeller_position) - com;
            let (sin, cos) = (det::sin(state.rudder_rad), det::cos(state.rudder_rad));
            let ahead = Vec3::new(-sin, 0.0, -cos);
            let flow = back.rotate(flow);
            let through = goes(arm, flow);
            state.thrust_n = propeller.thrust(hull, through.dot(ahead));
            motion.push(arm, ahead * (state.thrust_n * ctx.dt));
            let meets = through.length();
            let plate = 0.5 * WATER_DENSITY * RUDDER_LIFT * hull.rudder_area_m2 * meets;
            let plate = plate.min(HARDEST_DRAG);
            let face = Vec3::new(cos, 0.0, -sin);
            motion.hold(arm, face, plate * ctx.dt, flow.dot(face));
        }
        let Some([to, spins]) = motion.solve() else {
            return HullState {
                rudder_rad: state.rudder_rad,
                ..HullState::default()
            };
        };
        let impulse = (to - linear - falls) * mass;
        let [ix, iy, iz] = inertia;
        let by = spins - angular;
        let twist = Vec3::new(by.x * ix, by.y * iy, by.z * iz);
        let turn = chassis.rotation;
        let (impulse, twist) = (turn.rotate(impulse), turn.rotate(twist));
        if finite(impulse) && finite(twist) && (impulse, twist) != (Vec3::ZERO, Vec3::ZERO) {
            out.push_and_twist(impulse, twist, chassis.position.offset(turn.rotate(com)));
        }
        state
    }
}

/// Where a hull that keeps `keeps` of its buoyancy floats at rest: how high its origin is, and its
/// trim and its heel, over water that stands `levels` high at each point, all along the chassis'
/// up. Nothing if it sinks.
pub(crate) fn floats(
    desc: &VehicleDesc,
    keeps: f32,
    levels: &[Option<f32>; MAX_BUOYANCY_POINTS],
) -> Option<Ride> {
    let hull = desc.hull.as_ref()?;
    let level = |index: usize| levels.get(index).copied().flatten();
    let com = vec3(desc.chassis.com_offset);
    let weight = desc.chassis.mass_kg;
    let under = |ride: &Ride, index: usize| {
        let point = &hull.buoyancy_points[index];
        let [x, y, z] = point.position;
        let at = ride.height_m + y + ride.rear * z + ride.right * x;
        let depth = level(index)? - (at - 0.5 * point.height_m);
        Some((depth / point.height_m).clamp(0.0, 1.0))
    };
    let count = hull.buoyancy_points.len();
    let holds = |ride: &Ride, index: usize| {
        let volume = hull.buoyancy_points[index].volume_m3;
        WATER_DENSITY * keeps * volume * under(ride, index).unwrap_or(0.0)
    };
    let all = |height_m: f32| {
        let ride = Ride {
            height_m,
            ..Ride::default()
        };
        (0..count).map(|index| holds(&ride, index)).sum::<f32>()
    };
    // Between where all of it is under and where none is.
    let ends = |index: usize| {
        let point = &hull.buoyancy_points[index];
        let at = level(index)? - point.position[1];
        Some((at - 0.5 * point.height_m, at + 0.5 * point.height_m))
    };
    let (mut low, mut high) = (0..count)
        .filter_map(ends)
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), e| {
            (l.min(e.0), h.max(e.1))
        });
    if low >= high || all(low) <= weight {
        return None;
    }
    for _ in 0..ROUNDS {
        let middle = 0.5 * (low + high);
        if all(middle) > weight {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mut ride = Ride {
        height_m: 0.5 * (low + high),
        ..Ride::default()
    };
    for _ in 0..ROUNDS {
        let mut missing = [weight, 0.0, 0.0];
        let mut rates = [[0.0f32; 3]; 3];
        for (index, point) in hull.buoyancy_points.iter().enumerate() {
            let Some(share) = under(&ride, index) else {
                continue;
            };
            let force = holds(&ride, index);
            let rate = if share > 0.0 && share < 1.0 {
                WATER_DENSITY * keeps * point.volume_m3 / point.height_m
            } else {
                0.0
            };
            let from = vec3(point.position) - com;
            let arm = [
                1.0,
                from.z - ride.rear * from.y,
                from.x - ride.right * from.y,
            ];
            let moves = [1.0, point.position[2], point.position[0]];
            for row in 0..3 {
                missing[row] -= force * arm[row];
                for column in 0..3 {
                    rates[row][column] += rate * arm[row] * moves[column];
                }
            }
        }
        // A hull of points in one line does not say how it heels.
        for held in 1..3 {
            if rates[held][held] <= 1e-6 * rates[0][0] {
                rates[held] = [0.0; 3];
                rates[held][held] = 1.0;
                missing[held] = 0.0;
            }
        }
        let by = solve(rates, missing)?;
        ride.height_m -= by[0];
        ride.rear -= by[1];
        ride.right -= by[2];
        if by.iter().all(|by| by.abs() < NEAR_M) {
            return Some(ride);
        }
    }
    None
}

/// Where a hull whose origin is at `position` floats on the water that is there, from the chassis
/// as it is: [`floats`]. Nothing where some of it is over no water.
pub(crate) fn floats_at(
    water: &StepWater<'_>,
    desc: &VehicleDesc,
    keeps: f32,
    position: WorldPos,
    turn: Quat,
) -> Option<Ride> {
    let hull = desc.hull.as_ref()?;
    let soundings = sound(water, hull, position, turn)?;
    let found = &soundings.found[..soundings.count];
    let up = turn.rotate(Vec3::Y).y;
    if up <= 0.0 || found.iter().any(Option::is_none) {
        return None;
    }
    let mut levels = [None; MAX_BUOYANCY_POINTS];
    let points = hull.buoyancy_points.iter().zip(found);
    for (level, (point, found)) in levels.iter_mut().zip(points) {
        *level = found.map(|(over, _)| point.position[1] + over / up);
    }
    floats(desc, keeps, &levels)
}

/// How fast a boat goes on flat water with its propeller turning so, and how hard it pulls away. For [`crate::capabilities`].
pub(crate) fn cruise(desc: &VehicleDesc, keeps: f32, propeller: Propeller) -> (f32, f32) {
    let Some(hull) = &desc.hull else {
        return (0.0, 0.0);
    };
    let whole: f32 = hull.buoyancy_points.iter().map(|p| p.volume_m3).sum();
    let points = hull.buoyancy_points.iter();
    let area: f32 = points.map(|p| p.volume_m3 / p.height_m).sum();
    let mass = desc.chassis.mass_kg;
    let air = 0.5 * AIR_DENSITY * desc.aero.drag_coefficient * desc.aero.frontal_area_m2;
    const GRAVITY: f32 = 9.81;
    let left = |speed: f32| {
        let carries = WATER_DENSITY * GRAVITY * whole * keeps + lifts(hull, speed) * area;
        let under = (mass * GRAVITY / carries).min(1.0);
        let [_, _, along] = drags(hull, Vec3::new(0.0, 0.0, speed));
        propeller.thrust(hull, speed) - along * under * speed - air * speed * speed
    };
    let hardest = propeller.thrust(hull, 0.0) / mass;
    if !(hardest > 0.0 && hardest.is_finite()) {
        return (0.0, 0.0);
    }
    // The drag may fall as the hull comes up to plane, so the first speed it cannot pass counts.
    let mut speed = 0.0;
    while speed < 200.0 && left(speed + 0.1) > 0.0 {
        speed += 0.1;
    }
    (speed, hardest)
}
