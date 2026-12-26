//! What a vehicle can do, for a computer driver that plans its speed and its line (vehicles spec,
//! feature 15).
//!
//! The numbers are worked out from the description by weights and forces, not driven: the simulation
//! comes within a tenth of them (`tests/capabilities.rs`), but for how hard a vehicle pulls away on a
//! driven wheel whose tyre has burst: up to a quarter more than it does. They are of a vehicle on the level, in
//! still air and under standard gravity.

use euc_ecs::{Entity, World};
use euc_math::det;
use euc_physics::SurfaceType;
use serde::{Deserialize, Serialize};

use crate::assists::{Stability, AIR_DENSITY};
use crate::desc::{DiffKind, DiffLocation, WheelDesc};
use crate::drivetrain::propeller_at_full;
use crate::hull::cruise;
use crate::model::vec3;
use crate::ride::mounts;
use crate::tyre_models::{brush_share, friction_limit};
use crate::{
    AssistMask, DamageEffects, SurfaceGripTable, Vehicle, VehicleDesc, VehicleModel, VehicleModels,
    VehicleRules, VehicleSettings, Wheels, MAX_WHEELS,
};

const STANDARD_GRAVITY: f32 = 9.81;
/// Rounds in which the loads settle to the acceleration that they allow.
const ROUNDS: usize = 8;
/// Top speed is looked for in steps of this up to [`FASTEST_MPS`], then between two of them.
const SPEED_STEP_MPS: f32 = 1.0;
const FASTEST_MPS: f32 = 400.0;
const HALVINGS: usize = 8;
/// What a sliding tyre is taken to hold more for a slip, as a share of its limit, in that search.
const SLIDES_UP: f32 = 0.01;
/// Newton's steps to the circle at the steering's lock.
const TURN_ROUNDS: usize = 16;
/// A curve wider than this, in 1/m, is no turn.
const LEAST_CURVE: f32 = 1e-4;

/// What a planner can expect of a vehicle, as its damage leaves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VehicleCapabilities {
    /// The highest speed its engine holds on the level, in the gear that is best for it. 0 for one
    /// whose engine is dead, and for one that has none.
    pub max_speed_mps: f32,
    /// The hardest it pulls away, which is at a low speed: by its engine or by the grip of its
    /// driven wheels. With a burst tyre on one of those it is up to a quarter too high while the
    /// assists are on.
    pub max_accel_mps2: f32,
    /// The hardest it brakes, from a speed at which the air does not count: by its brakes or by its
    /// grip.
    pub max_decel_mps2: f32,
    /// The most it holds across in a steady turn, in g, at a speed at which the air does not count.
    /// A downforce adds to it. A curve of radius `r` can be taken at `sqrt(9.81 * r * max_lateral_g)`.
    pub max_lateral_g: f32,
    /// The radius of the circle that the vehicle's origin goes round at a crawl with the steering at
    /// its lock, to the side that turns less. `None` for one that cannot turn to both sides.
    pub min_turn_radius_m: Option<f32>,
}

/// One wheel that is still on.
#[derive(Clone, Copy)]
struct Corner<'a> {
    desc: &'a WheelDesc,
    axle: usize,
    /// From the centre of mass, along and across.
    z: f32,
    x: f32,
    radius_m: f32,
    grip: f32,
    brake_nm: f32,
    /// How stiff it stands, and against leaning.
    spring: f32,
    against_roll: f32,
}

impl Corner<'_> {
    fn holds(&self, load_n: f32) -> f32 {
        friction_limit(&self.desc.tyre, load_n, self.grip)
    }
}

struct Stand<'a> {
    desc: &'a VehicleDesc,
    corners: [Option<Corner<'a>>; MAX_WHEELS],
    /// The centre of mass over the ground.
    height_m: f32,
    /// Of a two-wheeler: the most that its rider asks of the ground, in m/s².
    rider: Option<f32>,
}

type Loads = [f32; MAX_WHEELS];

impl<'a> Stand<'a> {
    fn new(model: &'a VehicleModel, damage: &DamageEffects, grip: f32) -> Self {
        let desc: &VehicleDesc = model.desc();
        let com = vec3(desc.chassis.com_offset);
        let mut corners = [const { None }; MAX_WHEELS];
        for (index, (axle, mount)) in mounts(desc).enumerate() {
            if damage.is_lost(index) {
                continue;
            }
            let of = &desc.axles[axle];
            let spring = of.wheel.suspension.spring_n_per_m;
            corners[index] = Some(Corner {
                desc: &of.wheel,
                axle,
                z: mount.z - com.z,
                x: mount.x - com.x,
                radius_m: damage.radius_m(index, &of.wheel),
                grip: grip * damage.tyre_grip(index),
                brake_nm: of.brake_torque_nm * damage.brake(index),
                spring,
                against_roll: spring + 2.0 * of.anti_roll_n_per_m,
            });
        }
        let ride = model.stance().ride();
        let rider = (desc.class.is_two_wheeler() && desc.assists.balance > 0.0).then(|| {
            let least = corners.iter().flatten().fold(f32::INFINITY, |least, c| {
                least.min(c.grip * c.desc.tyre.peak_mu)
            });
            STANDARD_GRAVITY * desc.lean.grip_share * least
        });
        Self {
            desc,
            corners,
            rider,
            height_m: (ride.height_m + com.y + ride.rear * com.z).max(0.0),
        }
    }

    fn corners(&self) -> impl Iterator<Item = (usize, &Corner<'a>)> {
        let on = self.corners.iter().enumerate();
        on.filter_map(|(index, corner)| Some((index, corner.as_ref()?)))
    }

    /// What each wheel carries while the vehicle speeds up by `along` and to its right by `across`,
    /// in m/s². Springs share it out: a wheel carries more where the chassis leans.
    fn loads(&self, along: f32, across: f32) -> Loads {
        let mass = self.desc.chassis.mass_kg;
        // The weight, and the moments that the ground's forces have about the centre of mass.
        let mut rows = [[0.0f32; 4]; 3];
        rows[0][3] = mass * STANDARD_GRAVITY;
        rows[1][3] = mass * self.height_m * along;
        rows[2][3] = -mass * self.height_m * across;
        for (_, c) in self.corners() {
            let by = [c.spring, c.spring * c.z, c.against_roll * c.x];
            for (row, arm) in rows.iter_mut().zip([1.0, c.z, c.x]) {
                for (cell, by) in row.iter_mut().zip(by) {
                    *cell += arm * by;
                }
            }
        }
        let lean = solve(rows);
        let mut loads = [0.0; MAX_WHEELS];
        let mut sum = 0.0;
        for (index, c) in self.corners() {
            let load = c.spring * (lean[0] + lean[1] * c.z) + c.against_roll * lean[2] * c.x;
            loads[index] = load.max(0.0);
            sum += loads[index];
        }
        // Where a wheel lifts, the others carry its share.
        if sum > 0.0 {
            loads = loads.map(|load| load * (mass * STANDARD_GRAVITY / sum));
        }
        loads
    }

    /// The acceleration that `force` gives with the loads that go with it, from none.
    fn settle(&self, loads: impl Fn(f32) -> Loads, force: impl Fn(&Loads) -> f32) -> f32 {
        let mut reached = 0.0;
        for _ in 0..ROUNDS {
            let now = force(&loads(reached)) / self.desc.chassis.mass_kg;
            reached = 0.5 * (reached + now);
        }
        force(&loads(reached)) / self.desc.chassis.mass_kg
    }

    fn decel(&self) -> f32 {
        let force = |loads: &Loads| {
            let each = self.corners().map(|(index, c)| {
                let rolling = c.desc.tyre.rolling_resistance * loads[index];
                (c.brake_nm / c.radius_m + rolling).min(c.holds(loads[index]))
            });
            each.sum()
        };
        let holds = self.settle(|by| self.loads(-by, 0.0), force);
        let kept = self.desc.lean.keep_rear;
        holds
            .min(self.tips(|c| -c.z))
            .min(self.ridden(|c| -c.z, kept))
    }

    /// The most that a two-wheeler's rider speeds up or slows down by: one keeps some weight on the
    /// wheel that lifts.
    fn ridden(&self, out: impl Fn(&Corner<'_>) -> f32, keeps: f32) -> f32 {
        self.rider.map_or(f32::INFINITY, |holds| {
            holds.min((1.0 - keeps) * self.tips(out))
        })
    }

    /// The acceleration at which it stands on its outermost wheels alone, those furthest `out`, and
    /// tips over them.
    fn tips(&self, out: impl Fn(&Corner<'_>) -> f32) -> f32 {
        let outer = self.corners().map(|(_, c)| out(c)).fold(0.0f32, f32::max);
        if outer > 0.0 && self.height_m > 0.0 {
            STANDARD_GRAVITY * outer / self.height_m
        } else {
            f32::INFINITY
        }
    }

    /// In m/s². Each end of the vehicle holds its own share of the mass across, and the one that
    /// gives first decides.
    fn across(&self) -> f32 {
        let force = |loads: &Loads| {
            // What the wheels ahead of the centre of mass and those behind it hold, and where.
            let mut ends = [(0.0f32, 0.0f32); 2];
            for (index, c) in self.corners() {
                let holds = c.holds(loads[index]);
                let end = &mut ends[usize::from(c.z > 0.0)];
                end.0 += holds;
                end.1 += holds * c.z.abs();
            }
            let arms = ends.map(|(holds, moment)| if holds > 0.0 { moment / holds } else { 0.0 });
            let base = arms[0] + arms[1];
            if base <= 0.0 {
                return ends[0].0.min(ends[1].0);
            }
            let whole = |end: usize| {
                let share = arms[1 - end] / base;
                if share > 0.0 {
                    ends[end].0 / share
                } else {
                    f32::INFINITY
                }
            };
            whole(0).min(whole(1))
        };
        // To each side: a wheel may be missing on one.
        let to = |side: f32| {
            let holds = self.settle(|by| self.loads(0.0, side * by), force);
            // One whose wheels are in one line leans instead.
            let tips = self.tips(|c| -side * c.x);
            holds.min(tips)
        };
        if let Some(holds) = self.rider {
            let lean = &self.desc.lean;
            let leans = STANDARD_GRAVITY * det::tan(lean.most_rad);
            return self
                .settle(|by| self.loads(0.0, by), force)
                .min(leans)
                .min(lean.turn_share * holds);
        }
        to(1.0).min(to(-1.0))
    }

    /// The most torque from the gearbox that the driven wheels bring to the ground.
    fn traction_nm(&self, loads: &Loads) -> f32 {
        // What a differential brings to the ground of what its two sides take. An open one gives
        // both as much as the weaker takes; the lock of a limited-slip one adds to the other.
        let both = |at: DiffLocation, weaker: f32, sum: f32| {
            let diff = self.desc.differentials.iter().find(|d| d.location == at);
            match diff.map(|d| (d.kind, d.preload_nm, d.lock_ratio)) {
                Some((DiffKind::Locked, ..)) => sum,
                Some((DiffKind::LimitedSlip, preload, part)) if part < 1.0 => {
                    ((weaker + preload) / (1.0 - part)).min(sum)
                }
                Some((DiffKind::LimitedSlip, ..)) => sum,
                _ => weaker,
            }
        };
        let (mut least, mut sum) = (f32::INFINITY, 0.0);
        for (index, axle) in self.desc.axles.iter().enumerate() {
            if axle.drive_share <= 0.0 {
                continue;
            }
            let mut wheels = [0.0f32; 2];
            let on = self.corners().filter(|(_, c)| c.axle == index);
            for (wheel, (at, c)) in wheels.iter_mut().zip(on) {
                *wheel = c.holds(loads[at]) * c.radius_m;
            }
            let sum_nm = wheels[0] + wheels[1];
            let takes = if axle.wheel_count() == 1 {
                sum_nm
            } else {
                let weaker = 2.0 * wheels[0].min(wheels[1]);
                both(DiffLocation::Axle(index as u8), weaker, sum_nm)
            };
            least = least.min(takes / axle.drive_share);
            sum += takes;
        }
        // Between the axles, or the one axle there is.
        both(DiffLocation::Centre, least.min(sum), sum)
    }
}

/// Solves three equations; an unknown that none of them fixes is 0.
fn solve(mut rows: [[f32; 4]; 3]) -> [f32; 3] {
    let scale = rows[0][0].abs().max(f32::MIN_POSITIVE);
    let mut fixed = [false; 3];
    for column in 0..3 {
        // The matrix is symmetric and positive but for a lost wheel, so its diagonal is as good a
        // pivot as any.
        let pivot = rows[column][column];
        if pivot.abs() <= 1e-4 * scale {
            continue;
        }
        fixed[column] = true;
        let by = rows[column];
        for (index, row) in rows.iter_mut().enumerate() {
            if index != column {
                let times = row[column] / pivot;
                for (cell, by) in row.iter_mut().zip(by) {
                    *cell -= times * by;
                }
            }
        }
    }
    [0, 1, 2].map(|at| {
        if fixed[at] {
            rows[at][3] / rows[at][at]
        } else {
            0.0
        }
    })
}

/// The same three for a boat on still water: its speed, how it pulls away, and how its propeller
/// stops it astern.
fn afloat(model: &VehicleModel, damage: &DamageEffects) -> (f32, f32, f32) {
    let desc = model.desc();
    let propeller = propeller_at_full(model.driveline(), desc, damage.engine());
    let (speed, hardest) = cruise(desc, damage.hull(), propeller);
    let astern = desc.hull.as_ref().map_or(0.0, |hull| hull.astern_share);
    (speed, hardest, hardest * astern)
}

/// The highest speed and the greatest acceleration by the vehicle's own engine.
fn drive(model: &VehicleModel, stand: &Stand<'_>, works: f32) -> (f32, f32) {
    let desc = stand.desc;
    let line = model.driveline();
    if desc.engine.is_none() || works <= 0.0 {
        return (0.0, 0.0);
    }
    let mass = desc.chassis.mass_kg;
    let gears = desc.gearbox.as_ref().map_or(1, |g| g.ratios.len()) as i8;
    let still = stand.loads(0.0, 0.0);
    // The gearbox's output for each metre a second, its torque as a force on the ground, the
    // wheels' inertia as a mass, and what holds the wheels back.
    let (mut turns, mut turned_kg, mut rolling_n) = (0.0f32, 0.0f32, 0.0f32);
    for (index, c) in stand.corners() {
        turns += line.shares()[index] / c.radius_m;
        turned_kg += c.desc.inertia / (c.radius_m * c.radius_m);
        let resistance = if c.radius_m < c.desc.radius_m {
            c.desc.rim_rolling_resistance
        } else {
            c.desc.tyre.rolling_resistance
        };
        rolling_n += resistance * still[index];
    }
    if turns <= 0.0 {
        return (0.0, 0.0);
    }
    let held = stand.settle(
        |by| stand.loads(by, 0.0),
        |loads| stand.traction_nm(loads) * turns,
    );
    let held = held.min(stand.tips(|c| c.z));
    let held = held.min(stand.ridden(|c| c.z, desc.lean.keep_front)) * mass;
    let drag = 0.5 * AIR_DENSITY * desc.aero.drag_coefficient * desc.aero.frontal_area_m2;
    // The best over the gears at a speed; nothing past every redline.
    let best = |speed: f32| {
        let against = drag * speed * speed + rolling_n;
        (1..=gears)
            .filter_map(|gear| line.pull(desc, gear, speed * turns))
            .map(|(nm, inertia)| {
                let push = nm * works * turns;
                let by_engine = (push - against) / (mass + turned_kg + inertia * turns * turns);
                by_engine.min((held - against) / mass)
            })
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let (mut hardest, mut speed) = (best(0.0), 0.0);
    if hardest.is_nan() || hardest <= 0.0 {
        return (0.0, 0.0);
    }
    while speed < FASTEST_MPS {
        let next = best(speed + SPEED_STEP_MPS);
        if next.is_nan() || next < 0.0 {
            break;
        }
        hardest = hardest.max(next);
        speed += SPEED_STEP_MPS;
    }
    let mut step = SPEED_STEP_MPS;
    for _ in 0..HALVINGS {
        step *= 0.5;
        if best(speed + step) >= 0.0 {
            speed += step;
        }
    }
    (speed, hardest)
}

/// The circle at the steering's lock to one side.
///
/// Both wheels of an axle are steered alike, so one of them scrubs, and the circle is wider than the
/// one that the angle alone draws. What is looked for is the drift and the yaw rate, for each metre
/// a second ahead, at which the tyres' forces across cancel.
fn turn_radius(stand: &Stand<'_>, damage: &DamageEffects, side: f32) -> Option<f32> {
    let desc = stand.desc;
    let steering = Stability::at_rest(damage);
    let loads = stand.loads(0.0, 0.0);
    // The force to the right, and how it turns the vehicle to the right, of a drift and a yaw rate
    // to the right.
    let forces = |[drift, yaw]: [f32; 2]| {
        let mut out = [0.0f32; 2];
        for (index, c) in stand.corners() {
            let angle = steering.steer(desc, c.axle, AssistMask::NONE, side);
            let way = det::atan2(drift - yaw * c.z, 1.0 - yaw * c.x);
            let tyre = &c.desc.tyre;
            let most = c.holds(loads[index]);
            if most <= 0.0 {
                continue;
            }
            let bent = det::tan((way - angle).clamp(-1.0, 1.0));
            let stiff = tyre.cornering_stiffness * loads[index] / tyre.nominal_load_n;
            let slip = stiff * bent.abs() / most;
            // One that slides holds a little more the further it is turned, or nothing would say
            // which way is back.
            let force = -(most * (brush_share(slip) + SLIDES_UP * slip)).copysign(bent);
            let (cos, sin) = (det::cos(angle), det::sin(angle));
            out[0] += force * cos;
            out[1] += force * (c.x * sin - c.z * cos);
        }
        out
    };
    // To start, the circle that the first and the last axle draw by their angles alone.
    let mut ends = [None::<(f32, f32)>; 2];
    for (_, c) in stand.corners() {
        let tan = det::tan(steering.steer(desc, c.axle, AssistMask::NONE, side));
        for (end, way) in ends.iter_mut().zip([1.0, -1.0]) {
            if end.is_none_or(|(z, _)| c.z * way < z * way) {
                *end = Some((c.z, tan));
            }
        }
    }
    let [(front, ahead), (rear, behind)] = [ends[0]?, ends[1]?];
    if rear <= front {
        return None;
    }
    let yaw = (ahead - behind) / (rear - front);
    let mut at = [behind + yaw * rear, yaw];
    let size = |at| {
        let [push, turn] = forces(at);
        push.abs() * (rear - front) + turn.abs()
    };
    for _ in 0..TURN_ROUNDS {
        const STEP: f32 = 1e-3;
        let now = forces(at);
        let [by_drift, by_yaw] = [[STEP, 0.0], [0.0, STEP]].map(|step| {
            let then = forces([at[0] + step[0], at[1] + step[1]]);
            [(then[0] - now[0]) / STEP, (then[1] - now[1]) / STEP]
        });
        let whole = by_drift[0] * by_yaw[1] - by_yaw[0] * by_drift[1];
        if whole == 0.0 {
            break;
        }
        let change = [
            (now[0] * by_yaw[1] - by_yaw[0] * now[1]) / whole,
            (by_drift[0] * now[1] - now[0] * by_drift[1]) / whole,
        ];
        // A step across the bend of the tyres' curve may go too far. One that makes it worse is halved.
        let was = size(at);
        let mut share = 1.0;
        let better = (0..TURN_ROUNDS).find_map(|_| {
            let to = [at[0] - share * change[0], at[1] - share * change[1]];
            share *= 0.5;
            (size(to) < was).then_some(to)
        });
        let Some(better) = better else { break };
        at = better;
    }
    let [drift, yaw] = at;
    let turns = side * yaw;
    if turns.is_nan() || turns < LEAST_CURVE {
        return None;
    }
    let com = desc.chassis.com_offset;
    let across = drift + yaw * com[2];
    let ahead = 1.0 + yaw * com[0];
    Some((across * across + ahead * ahead).sqrt() / turns)
}

/// What a vehicle of this model can do with its damage, on ground whose grip is `grip`: 1 is a dry
/// road, and what [`crate::SurfaceGrip`] says anywhere else. A grip that is negative or not a number
/// counts as 0. A boat has its speed, how it pulls away and how it stops astern, on still water; how
/// it turns is not worked out, and reads 0 and `None`.
///
/// It is worked out anew on each call, which takes some tens of microseconds. It changes only with
/// its arguments, so a driver asks again when one of them does.
pub fn capabilities(
    model: &VehicleModel,
    damage: &DamageEffects,
    grip: f32,
) -> VehicleCapabilities {
    let grip = if grip.is_finite() { grip.max(0.0) } else { 0.0 };
    let stand = Stand::new(model, damage, grip);
    if stand.corners().next().is_none() {
        let (speed, accel, decel) = afloat(model, damage);
        return VehicleCapabilities {
            max_speed_mps: speed,
            max_accel_mps2: accel,
            max_decel_mps2: decel,
            ..VehicleCapabilities::default()
        };
    }
    let (max_speed_mps, max_accel_mps2) = drive(model, &stand, damage.engine());
    let turns = [1.0, -1.0].map(|side| turn_radius(&stand, damage, side));
    let out = VehicleCapabilities {
        max_speed_mps,
        max_accel_mps2,
        max_decel_mps2: stand.decel(),
        max_lateral_g: stand.across() / STANDARD_GRAVITY,
        min_turn_radius_m: turns[0].zip(turns[1]).map(|(a, b)| a.max(b)),
    };
    // A description that validates may still overflow (module invariant 6).
    let number = |value: f32| if value.is_finite() { value } else { 0.0 };
    VehicleCapabilities {
        max_speed_mps: number(out.max_speed_mps),
        max_accel_mps2: number(out.max_accel_mps2),
        max_decel_mps2: number(out.max_decel_mps2),
        max_lateral_g: number(out.max_lateral_g),
        min_turn_radius_m: out.min_turn_radius_m.filter(|r| r.is_finite()),
    }
}

/// [`capabilities`] of a vehicle in the world, as damaged as it is, on what its wheels stand on now
/// and as wet as that is. One that stands on nothing is taken to be on ground of no surface.
pub fn vehicle_capabilities(world: &World, vehicle: Entity) -> Option<VehicleCapabilities> {
    let v = world.get::<Vehicle>(vehicle)?;
    let model = world.resource::<VehicleModels>()?.get(v.model)?;
    let surfaces = world.resource::<SurfaceGripTable>()?;
    let rules = world
        .get::<VehicleRules>(vehicle)
        .copied()
        .or_else(|| world.resource::<VehicleSettings>().map(VehicleRules::of))?;
    let grip = |surface: SurfaceType| surfaces.get(surface).grip_at(rules.wetness);
    let states = world.get::<Wheels>(vehicle).map(Wheels::states);
    let (mut sum, mut on) = (0.0, 0.0);
    for wheel in states.into_iter().flatten().filter(|w| w.grounded) {
        sum += grip(wheel.surface);
        on += 1.0;
    }
    let grip = if on > 0.0 {
        sum / on
    } else {
        grip(SurfaceType::default())
    };
    let damage = DamageEffects::in_world(world, vehicle, model);
    Some(capabilities(model, &damage, grip))
}
