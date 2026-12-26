//! Pursuit: what a chaser's driver does to follow a vehicle or to get ahead of it (vehicles spec,
//! Evolution path v1).
//!
//! Plain functions on plain data. [`pursue`] goes by what the caller says the chaser knows, and gives
//! a [`VehicleInput`]; who gives chase, what they see and which way they may drive is the caller's.
//! Everything is worked out on the level, from the chaser's place, so it is the same anywhere in the
//! world.

use euc_ecs::Component;
use euc_math::{det, DVec3, Vec2, Vec3, WorldPos};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::wheels::within;
use crate::{ChassisKinematics, GearRequest, VehicleCapabilities, VehicleDesc, VehicleInput};

const G: f32 = 9.81;
/// The hardest that anything a chaser drives behind is taken to brake.
const HARDEST_BRAKES_MPS2: f32 = 10.0;
/// How long the driver takes to bring the vehicle to the speed he wants. Shorter, his feet would hunt.
const FEET_S: f32 = 0.35;
/// He lets it roll while it is to slow down by no more than this.
const ROLLS_MPS2: f32 = 1.0;
/// The nearest point to steer for.
const LEAST_LOOK_M: f32 = 4.0;
/// Over this height between two bodies' middles, less what they are high, one passes the other.
const CLEAR_ABOVE_M: f32 = 1.0;

/// A box that moves: another vehicle, or whatever else to keep clear of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub motion: ChassisKinematics,
    /// From its origin: half its width, height and length.
    pub half_extents_m: [f32; 3],
}

/// Whom the chaser is after: where it was when the chaser last knew.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quarry {
    pub body: Body,
    /// How long ago that was. 0 while the chaser sees it.
    pub seen_s_ago: f32,
}

/// The vehicle that gives chase.
#[derive(Clone, Copy, Debug)]
pub struct Chaser<'a> {
    pub desc: &'a VehicleDesc,
    /// What it can do, from [`crate::vehicle_capabilities`]. That costs some 20 µs: keep it, and renew
    /// it on damage, on a change of ground or twice a second.
    pub able: VehicleCapabilities,
    pub motion: ChassisKinematics,
    /// As [`crate::VehicleTelemetry`] has them.
    pub gear: i8,
    pub shifting: bool,
}

/// What a chaser is to do about its quarry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::PursuitGoal")]
#[non_exhaustive]
pub enum PursuitGoal {
    /// Stay behind it, by [`PursuitTuning::gap_m`] and [`PursuitTuning::gap_s`].
    #[default]
    Follow,
    /// Pass it, and stay in front of it by [`PursuitTuning::gap_m`].
    GetAhead,
}

/// A point of the middle of the way that a chaser may drive on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WayPoint {
    pub at: WorldPos,
    pub half_width_m: f32,
}

/// How a chaser is driven. What is out of its range is taken for the nearest in it, and what is no
/// number for the default.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::PursuitTuning")]
#[serde(default)]
pub struct PursuitTuning {
    /// From the chaser's nose to the quarry's tail when both stand.
    #[reflect(hint(unit = "m"))]
    pub gap_m: f32,
    /// And so much more by their speed.
    #[reflect(hint(unit = "s"))]
    pub gap_s: f32,
    /// To what it passes, on either side.
    #[reflect(hint(unit = "m"))]
    pub side_gap_m: f32,
    /// How much of what the vehicle can brake and hold across the driver uses. To avoid a hit he may
    /// use all of the brakes.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub share_of_grip: f32,
    /// How long after it was last seen the quarry is taken to have gone on as it did.
    #[reflect(hint(unit = "s"))]
    pub forgets_s: f32,
    /// How far ahead the driver steers for.
    #[reflect(hint(unit = "s"))]
    pub look_s: f32,
    /// Slower than this for this long, with the throttle down, it is stuck.
    #[reflect(hint(unit = "m/s"))]
    pub stuck_mps: f32,
    #[reflect(hint(unit = "s"))]
    pub stuck_s: f32,
    /// How long it then backs out.
    #[reflect(hint(unit = "s"))]
    pub back_out_s: f32,
}

impl Default for PursuitTuning {
    fn default() -> Self {
        Self {
            gap_m: 5.0,
            gap_s: 1.0,
            side_gap_m: 0.6,
            share_of_grip: 0.8,
            forgets_s: 3.0,
            look_s: 0.6,
            stuck_mps: 1.0,
            stuck_s: 1.0,
            back_out_s: 1.2,
        }
    }
}

impl PursuitTuning {
    /// Every field in its range.
    fn in_range(&self) -> Self {
        let or = Self::default();
        let held = |value: f32, or: f32, least: f32, most: f32| {
            within(if value.is_finite() { value } else { or }, least, most)
        };
        Self {
            gap_m: held(self.gap_m, or.gap_m, 0.5, 100.0),
            gap_s: held(self.gap_s, or.gap_s, 0.0, 10.0),
            side_gap_m: held(self.side_gap_m, or.side_gap_m, 0.0, 10.0),
            share_of_grip: held(self.share_of_grip, or.share_of_grip, 0.05, 1.0),
            forgets_s: held(self.forgets_s, or.forgets_s, 0.0, 60.0),
            look_s: held(self.look_s, or.look_s, 0.1, 5.0),
            stuck_mps: held(self.stuck_mps, or.stuck_mps, 0.0, 10.0),
            stuck_s: held(self.stuck_s, or.stuck_s, 0.1, 60.0),
            back_out_s: held(self.back_out_s, or.back_out_s, 0.0, 60.0),
        }
    }
}

/// What [`pursue`] goes by.
#[derive(Clone, Copy, Debug)]
pub struct Pursuit<'a> {
    pub chaser: Chaser<'a>,
    pub quarry: Quarry,
    pub goal: PursuitGoal,
    /// The way the chaser may drive on, in the order of travel, from at or behind it. Its end is a
    /// place to stop, unless the quarry is nearer. Empty, it may drive anywhere.
    pub corridor: &'a [WayPoint],
    /// What else to keep clear of: other chasers, traffic, wrecks. Not the quarry.
    pub neighbours: &'a [Body],
    pub tuning: &'a PursuitTuning,
}

/// What a chaser's driver keeps from tick to tick. One for each chaser, and a new one for each chase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PursuitState {
    /// How long it has not got away, and how long it is still to back out.
    slow_s: f32,
    backs_s: f32,
    /// The side it passes on: -1 left, 1 right, 0 none yet.
    side: i8,
    stuck: bool,
    lost: bool,
    /// Where the quarry was at last, and how fast it went.
    known: Option<([f64; 3], [f32; 2])>,
}

impl Component for PursuitState {}

impl PursuitState {
    /// It does not get away: it backs out, or waits if it cannot.
    pub fn is_stuck(&self) -> bool {
        self.stuck
    }

    /// The quarry was not seen for longer than [`PursuitTuning::forgets_s`]. The chaser drives to
    /// where it may have got to, and stops there.
    pub fn has_lost(&self) -> bool {
        self.lost
    }
}

/// On the level: to the east and to the south, so that right of `(0, -1)` is `(1, 0)`.
fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

fn right_of(ahead: Vec2) -> Vec2 {
    Vec2::new(-ahead.y, ahead.x)
}

fn unit(v: Vec2) -> Option<Vec2> {
    let length = v.length();
    (length > 1e-3 && length.is_finite()).then(|| v * (1.0 / length))
}

fn is_finite(motion: &ChassisKinematics) -> bool {
    let (at, turn) = (motion.position.0, motion.rotation);
    [at.x, at.y, at.z].iter().all(|v| v.is_finite())
        && [turn.x, turn.y, turn.z, turn.w]
            .iter()
            .all(|v| v.is_finite())
        && [motion.linear, motion.angular]
            .iter()
            .all(|v| v.dot(*v).is_finite())
}

/// A number that a description or a measurement gave, if it is one to go by.
fn at_least_none(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// A box as the chaser has it: from its own place, on the level.
#[derive(Clone, Copy)]
struct Seen {
    at: Vec2,
    goes: Vec2,
    ahead: Vec2,
    half: Vec2,
}

impl Seen {
    /// `None` for one that is no box in the world.
    fn new(body: &Body, from: WorldPos) -> Option<Self> {
        let motion = &body.motion;
        if !is_finite(motion) || !body.half_extents_m.iter().all(|v| v.is_finite()) {
            return None;
        }
        let at = flat(motion.position.relative_to(from));
        let ahead = unit(flat(motion.rotation.rotate(-Vec3::Z))).unwrap_or(Vec2::new(0.0, -1.0));
        let [x, _, z] = body.half_extents_m;
        at.length_squared().is_finite().then_some(Self {
            at,
            goes: flat(motion.linear),
            ahead,
            half: Vec2::new(x.max(0.0), z.max(0.0)),
        })
    }

    /// How far it reaches from its middle, this way.
    fn reach(&self, way: Vec2) -> f32 {
        right_of(self.ahead).dot(way).abs() * self.half.x + self.ahead.dot(way).abs() * self.half.y
    }
}

/// The chaser, and what it can do.
struct Driver<'a> {
    chaser: &'a Chaser<'a>,
    tuning: PursuitTuning,
    own: Seen,
    /// Along its nose, and how fast it turns to the right.
    speed: f32,
    yaws: f32,
    /// What it can do, in m/s².
    pulls: f32,
    brakes: f32,
    across: f32,
    tightest_m: f32,
    two_wheeler: bool,
}

/// What the driver has settled on: a point to steer for, from the chaser, and the speed.
#[derive(Clone, Copy)]
struct Aim {
    point: Vec2,
    speed: f32,
}

impl<'a> Driver<'a> {
    fn new(chaser: &'a Chaser<'a>, tuning: &PursuitTuning) -> Option<Self> {
        let motion = chaser.motion;
        let half_extents_m = chaser.desc.chassis.half_extents_m;
        let own = Body {
            motion,
            half_extents_m,
        };
        let own = Seen::new(&own, motion.position)?;
        let able = &chaser.able;
        Some(Self {
            chaser,
            tuning: tuning.in_range(),
            own,
            speed: own.goes.dot(own.ahead),
            yaws: -motion.angular.y,
            pulls: at_least_none(able.max_accel_mps2).max(0.1),
            brakes: at_least_none(able.max_decel_mps2).max(0.1),
            across: at_least_none(able.max_lateral_g) * G,
            tightest_m: able
                .min_turn_radius_m
                .filter(|r| r.is_finite())
                .unwrap_or(1e3)
                .max(0.5),
            two_wheeler: chaser.desc.class.is_two_wheeler(),
        })
    }

    /// The brakes and the ground across that he uses.
    fn brakes_with(&self) -> f32 {
        self.brakes * self.tuning.share_of_grip
    }

    fn holds(&self) -> f32 {
        self.across * self.tuning.share_of_grip
    }

    /// How long a two-wheeler takes to lean before it turns.
    fn leans_s(&self) -> f32 {
        if self.two_wheeler {
            1.0 / self.chaser.desc.lean.pace_rad_s.max(1.0)
        } else {
            0.0
        }
    }

    fn looks_m(&self) -> f32 {
        ((self.tuning.look_s + 2.0 * self.leans_s()) * self.speed.max(0.0)).max(LEAST_LOOK_M)
    }

    /// The speed from which it can brake to another's behind which it drives, `gap` away, should that
    /// brake as hard as can be, and still have `left`.
    fn safe(&self, gap: f32, left: f32, other: f32) -> f32 {
        let brakes = self.brakes_with();
        let other = other.max(0.0);
        let room = 2.0 * brakes * (gap - left);
        (room + other * other * (brakes / HARDEST_BRAKES_MPS2).min(1.0))
            .max(0.0)
            .sqrt()
    }

    /// The speed to close `off` metres in with, on another that goes at `other`.
    fn closes(&self, off: f32, other: f32) -> f32 {
        let by = off / self.tuning.gap_s.max(1.0);
        let most = (2.0 * self.brakes_with() * off.max(0.0)).sqrt();
        other + if off > 0.0 { by.min(most) } else { by }
    }

    /// The bend to a point, to the right, for each metre, and the speed it can be taken at.
    fn bend(&self, point: Vec2) -> (f32, f32) {
        let far = point.length();
        let Some(way) = unit(point) else {
            return (0.0, f32::INFINITY);
        };
        let (along, across) = (way.dot(self.own.ahead), way.dot(right_of(self.own.ahead)));
        // Where it points by the time that it answers.
        let lags = 0.1 + 1.5 * self.leans_s();
        let off = det::atan2(across, along) - self.yaws * lags;
        let off = within(
            off,
            -std::f32::consts::FRAC_PI_2,
            std::f32::consts::FRAC_PI_2,
        );
        let bend = 2.0 * det::sin(off) / far.min(self.looks_m()).max(0.5);
        let fast = self.speed * self.speed;
        let most = (1.0 / self.tightest_m).min(self.holds() / fast.max(0.01));
        // A point to the side or behind is come round to on a circle, taken as fast as it holds. One
        // nearer to ahead than 60 degrees is steered for at any speed.
        let round = if along <= 0.0 {
            0.0
        } else {
            0.5 * far / across.abs().max(1e-3)
        };
        let round = (self.holds() * round.max(1.5 * self.tightest_m)).sqrt();
        let speed = if along < 0.5 {
            round / (1.0 - 2.0 * along.max(0.0))
        } else {
            f32::INFINITY
        };
        (within(bend, -most, most), speed)
    }

    /// The steer that takes a bend.
    fn steers(&self, bend: f32) -> f32 {
        let desc = self.chaser.desc;
        if self.two_wheeler {
            // The rider's steer is a share of the tightest that the ground and the lock allow.
            let tightest = (1.0 / self.tightest_m)
                .min(self.across / (self.speed * self.speed).max(0.01))
                .max(1e-4);
            return bend / tightest;
        }
        let steered = desc
            .axles
            .iter()
            .max_by(|a, b| a.max_steer_rad.abs().total_cmp(&b.max_steer_rad.abs()));
        let Some(axle) = steered.filter(|axle| axle.max_steer_rad.abs() > 1e-3) else {
            return 0.0;
        };
        // Round the middle of those that do not steer.
        let (sum, count) = desc
            .axles
            .iter()
            .filter(|axle| axle.max_steer_rad == 0.0)
            .fold((0.0, 0.0f32), |(sum, n), axle| {
                (sum + axle.position[2], n + 1.0)
            });
        let base = if count > 0.0 {
            sum / count - axle.position[2]
        } else {
            -2.0 * axle.position[2]
        };
        // Fast, its tyres slip, and it turns less than its wheels point: he makes up for it.
        let turns = self.yaws / self.speed.max(1.0);
        let moves = ((self.speed - 1.0) / LEAST_LOOK_M).clamp(0.0, 1.0);
        let bend = bend + moves * (bend - turns);
        det::atan2(base * bend, 1.0) / axle.max_steer_rad
    }

    /// The feet.
    fn feet(&self, speed: f32, input: &mut VehicleInput) {
        let wants = (speed.max(0.0) - self.speed) / FEET_S;
        if speed < 0.1 && self.speed.abs() < 0.5 {
            input.brake = 0.5;
        } else if wants > 0.0 && self.speed > -0.5 {
            input.throttle = (wants / self.pulls).min(1.0);
        } else if wants.abs() > ROLLS_MPS2 {
            input.brake = ((wants.abs() - ROLLS_MPS2) / self.brakes).min(1.0);
        }
    }

    /// The gear to drive ahead in: out of reverse and neutral, and up and down by hand where the
    /// gearbox does not.
    fn shifts(&self) -> GearRequest {
        let desc = self.chaser.desc;
        let Some(gearbox) = desc.gearbox.as_ref().filter(|_| !self.chaser.shifting) else {
            return GearRequest::None;
        };
        let gear = self.chaser.gear;
        if gearbox.automatic || gear < 0 {
            return if gear < 0 {
                GearRequest::Set(1)
            } else {
                GearRequest::None
            };
        }
        // By how fast the road turns the engine: it is slow itself while the clutch slips.
        let driven = desc.axles.iter().find(|axle| axle.drive_share > 0.0);
        let radius = driven.map_or(0.3, |axle| axle.wheel.radius_m).max(0.01);
        let turns = self.speed.abs() / radius * gearbox.final_drive;
        let rpm = |gear: usize| {
            let ratio = gearbox.ratios.get(gear.max(1) - 1);
            turns * ratio.copied().unwrap_or(0.0) * 60.0 / std::f32::consts::TAU
        };
        let (gear, last) = (gear as usize, gearbox.ratios.len());
        if gear == 0 {
            let above = (1..last).take_while(|gear| rpm(*gear) > 0.7 * gearbox.upshift_rpm);
            GearRequest::Set(above.count() as i32 + 1)
        } else if rpm(gear) > gearbox.upshift_rpm && gear < last {
            GearRequest::Up
        } else if rpm(gear) < gearbox.downshift_rpm && gear > 1 {
            GearRequest::Down
        } else {
            GearRequest::None
        }
    }

    fn drives(&self, aim: Aim) -> VehicleInput {
        let (bend, most) = self.bend(aim.point);
        let mut input = VehicleInput {
            steer: self.steers(bend),
            gear_request: self.shifts(),
            ..VehicleInput::default()
        };
        self.feet(aim.speed.min(most), &mut input);
        input.sanitised()
    }

    /// Whether anything is so near behind that it cannot back out.
    fn blocked_behind(&self, bodies: impl Iterator<Item = Seen>) -> bool {
        let (back, right) = (self.own.ahead * -1.0, right_of(self.own.ahead));
        let mut bodies = bodies;
        bodies.any(|body| {
            let behind = body.at.dot(back);
            let gap = behind - body.reach(back) - self.own.half.y;
            let beside = body.at.dot(right).abs() - body.reach(right) - self.own.half.x;
            behind > 0.0 && gap < self.tuning.side_gap_m.max(0.5) && beside < 0.0
        })
    }
}

/// The way a chaser may drive on, from its own place.
struct Way<'a> {
    points: &'a [WayPoint],
    from: WorldPos,
}

/// A place along the way: how far from its beginning, how far to the right of its middle, which way
/// it goes there and how wide it is.
#[derive(Clone, Copy, Default)]
struct Place {
    along: f32,
    right: f32,
    way: Vec2,
    half: f32,
    middle: Vec2,
}

impl<'a> Way<'a> {
    /// `None` for no way at all, which leaves the chaser to drive anywhere.
    fn new(points: &'a [WayPoint], from: WorldPos) -> Option<Self> {
        if points.is_empty() {
            return None;
        }
        let whole = points.iter().take_while(|point| {
            let at = flat(point.at.relative_to(from));
            at.length_squared().is_finite() && point.half_width_m.is_finite()
        });
        Some(Self {
            points: &points[..whole.count()],
            from,
        })
    }

    /// Its stretches: from where, which way, how long, how far along it begins, and how wide it is at
    /// both ends.
    fn stretches(&self) -> impl Iterator<Item = (Vec2, Vec2, f32, f32, [f32; 2])> + '_ {
        let mut along = 0.0;
        let mut points = self.points.iter().map(|point| {
            let at = flat(point.at.relative_to(self.from));
            (at, point.half_width_m.max(0.0))
        });
        let mut last = points.next();
        points.filter_map(move |to| {
            let from = last.replace(to)?;
            let (by, begins) = (to.0 - from.0, along);
            let long = by.length();
            // Two points in one place are one.
            if long <= 1e-3 || !long.is_finite() {
                return None;
            }
            along += long;
            Some((from.0, by * (1.0 / long), long, begins, [from.1, to.1]))
        })
    }

    /// Where a point is nearest to the way.
    fn nearest(&self, point: Vec2) -> Option<Place> {
        let mut best = None;
        let mut least = f32::INFINITY;
        for stretch in self.stretches() {
            let (from, way, long, ..) = stretch;
            let on = within((point - from).dot(way), 0.0, long);
            let off = (point - (from + way * on)).length_squared();
            if off < least {
                least = off;
                best = Some((stretch, on));
            }
        }
        best.map(|((from, way, long, begins, wide), on)| {
            let middle = from + way * on;
            Place {
                along: begins + on,
                right: (point - middle).dot(right_of(way)),
                way,
                half: wide[0] + (wide[1] - wide[0]) * on / long,
                middle,
            }
        })
    }

    /// The place so far along, or its end.
    fn place(&self, along: f32) -> Option<Place> {
        let mut last = None;
        for stretch in self.stretches() {
            last = Some(stretch);
            if along <= stretch.3 + stretch.2 {
                break;
            }
        }
        last.map(|(from, way, long, begins, wide)| {
            let on = within(along - begins, 0.0, long);
            Place {
                along: begins + on,
                right: 0.0,
                way,
                half: wide[0] + (wide[1] - wide[0]) * on / long,
                middle: from + way * on,
            }
        })
    }

    /// The point to steer for: as far ahead as can be seen without cutting a corner by more than the
    /// way is wide.
    fn point(&self, driver: &Driver<'_>, here: &Place, right: f32) -> Option<Vec2> {
        let half = driver.own.half.x;
        let mut looks = driver.looks_m();
        let mut point = None;
        for _ in 0..6 {
            let to = self.place(here.along + looks)?;
            let spare = (to.half - half).max(0.0);
            let off = within(right, -spare, spare);
            let at = to.middle + right_of(to.way) * off;
            point = Some(at);
            let Some(chord) = unit(at) else {
                break;
            };
            let mut between = self
                .stretches()
                .take_while(|(_, _, _, begins, _)| *begins < to.along)
                .filter(|(_, _, _, begins, _)| *begins > here.along);
            let cuts = between.any(|(from, _, _, _, wide)| {
                let spare = (0.5 * (wide[0] - half)).max(0.2);
                (from.dot(right_of(chord)) + off).abs() > spare
            });
            if !cuts || looks <= LEAST_LOOK_M {
                break;
            }
            looks = (0.75 * looks).max(LEAST_LOOK_M);
        }
        point
    }

    /// The most that the bends ahead and the end of the way allow.
    fn speed(&self, driver: &Driver<'_>, here: &Place) -> f32 {
        let (holds, brakes) = (driver.holds(), driver.brakes_with());
        let mut most = f32::INFINITY;
        let mut before: Option<(Vec2, f32)> = None;
        let mut ends = 0.0;
        // His feet are late by so much.
        let late = driver.speed.max(0.0) * FEET_S;
        for (_, way, long, begins, wide) in self.stretches() {
            ends = begins + long;
            if let Some((was, before_m)) = before {
                // The cosine and the sine of half the turn.
                let cos = (0.5 + 0.5 * was.dot(way)).max(0.0025).sqrt();
                let sin = if was.dot(way) > 0.0 {
                    0.5 * right_of(was).dot(way).abs() / cos
                } else {
                    (0.5 - 0.5 * was.dot(way)).max(0.0).sqrt()
                };
                if begins + long > here.along && sin > 5e-4 {
                    // The rounding that both stretches have room for and that the way is wide enough
                    // to cut the corner by.
                    let room = 0.5 * before_m.min(long) * cos / sin;
                    let spare = 0.5 * (wide[0] - driver.own.half.x).max(0.2);
                    let radius = room.min(spare * cos / (1.0 - cos)).max(driver.tightest_m);
                    let far =
                        (begins - (radius * sin / cos).min(0.5 * before_m) - here.along - late)
                            .max(0.0);
                    most = most.min((holds * radius + 2.0 * brakes * far).sqrt());
                }
            }
            before = Some((way, long));
        }
        let left = ends - here.along - driver.own.half.y - driver.tuning.side_gap_m;
        most.min((2.0 * brakes * left.max(0.0)).sqrt())
    }
}

/// The quarry as the chaser takes it to be now.
struct Known {
    seen: Seen,
    lost: bool,
}

/// Carries what was last seen on by its speed and its turn.
fn carry_on(quarry: &Quarry, tuning: &PursuitTuning, from: WorldPos) -> Option<Known> {
    let mut seen = Seen::new(&quarry.body, from)?;
    if quarry.seen_s_ago.is_nan() {
        return None;
    }
    let age = quarry.seen_s_ago.max(0.0);
    let (lost, age) = (age > tuning.forgets_s, age.min(tuning.forgets_s));
    if age > 0.0 {
        let turns = -quarry.body.motion.angular.y * age;
        let turned = |v: Vec2, by: f32| {
            let (sin, cos) = (det::sin(by), det::cos(by));
            v * cos + right_of(v) * sin
        };
        let half = 0.5 * turns;
        let chord = if half.abs() > 1e-3 {
            det::sin(half) / half
        } else {
            1.0
        };
        seen.at += turned(seen.goes, half) * (age * chord);
        seen.goes = turned(seen.goes, turns);
        seen.ahead = turned(seen.ahead, turns);
    }
    if lost {
        seen.goes = Vec2::ZERO;
    }
    (seen.at.length_squared().is_finite() && seen.goes.length_squared().is_finite())
        .then_some(Known { seen, lost })
}

/// The input that takes a chaser on: behind its quarry or ahead of it, on the way that it is given,
/// clear of its neighbours.
///
/// Gameplay calls it for a driver whom behaviour has give chase, and writes what it gives:
///
/// ```
/// use euc_math::{Quat, Vec3, WorldPos};
/// use euc_vehicles::{
///     capabilities, examples, pursue, Body, Chaser, ChassisKinematics, DamageEffects, Pursuit,
///     PursuitGoal, PursuitState, PursuitTuning, Quarry, VehicleModel,
/// };
///
/// let model = VehicleModel::new(examples::car().unwrap()).unwrap();
/// // Kept with the chaser: what it can do on this ground, and its driver's state.
/// let able = capabilities(&model, &DamageEffects::default(), 1.0);
/// let mut state = PursuitState::default();
///
/// // Each tick: the chaser from physics and its telemetry, the quarry from perception.
/// let at = |ahead: f32, speed: f32| ChassisKinematics {
///     position: WorldPos::ORIGIN.offset(Vec3::new(0.0, 0.6, -ahead)),
///     rotation: Quat::IDENTITY,
///     linear: Vec3::new(0.0, 0.0, -speed),
///     angular: Vec3::ZERO,
///     body: None,
/// };
/// let half_extents_m = model.desc().chassis.half_extents_m;
/// let pursuit = Pursuit {
///     chaser: Chaser { desc: model.desc(), able, motion: at(0.0, 10.0), gear: 2, shifting: false },
///     quarry: Quarry { body: Body { motion: at(60.0, 20.0), half_extents_m }, seen_s_ago: 0.0 },
///     goal: PursuitGoal::Follow,
///     corridor: &[],
///     neighbours: &[],
///     tuning: &PursuitTuning::default(),
/// };
/// let input = pursue(&pursuit, &mut state, 1.0 / 60.0);
/// assert!(input.throttle > 0.5 && input.steer.abs() < 0.01);
/// // `input` goes into the chaser's `VehicleInput` component; `state` is a component too.
/// if state.is_stuck() || state.has_lost() {
///     // Ask for another way, or have the driver get off.
/// }
/// ```
pub fn pursue(pursuit: &Pursuit<'_>, state: &mut PursuitState, dt: f32) -> VehicleInput {
    let stops = VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    };
    let Some(driver) = Driver::new(&pursuit.chaser, pursuit.tuning) else {
        return stops;
    };
    let dt = within(if dt.is_finite() { dt } else { 0.0 }, 0.0, 0.1);
    let tuning = &driver.tuning;
    let from = pursuit.chaser.motion.position;
    let quarry = match carry_on(&pursuit.quarry, tuning, from) {
        Some(known) => {
            let [x, y] = [known.seen.goes.x, known.seen.goes.y];
            let at = from
                .offset(Vec3::new(known.seen.at.x, 0.0, known.seen.at.y))
                .0;
            state.known = Some(([at.x, at.y, at.z], [x, y]));
            state.lost = known.lost;
            known
        }
        // It goes by the last it knew.
        None => match state.known {
            Some(([east, up, south], [x, y])) => {
                let at = WorldPos(DVec3::new(east, up, south));
                let goes = Vec2::new(x, y);
                let ahead = unit(goes).unwrap_or(driver.own.ahead);
                let seen = Seen {
                    at: flat(at.relative_to(from)),
                    goes,
                    ahead,
                    half: driver.own.half,
                };
                Known {
                    seen,
                    lost: state.lost,
                }
            }
            None => return stops,
        },
    };
    let height = pursuit.chaser.desc.chassis.half_extents_m[1];
    let near = |body: &Body| {
        let up = body.motion.position.relative_to(from).y.abs();
        let clear = up - height - body.half_extents_m[1] > CLEAR_ABOVE_M;
        Seen::new(body, from).filter(|_| !clear)
    };
    let neighbours = || pursuit.neighbours.iter().filter_map(near);

    let way = Way::new(pursuit.corridor, from);
    let here = match &way {
        Some(way) => match way.nearest(Vec2::ZERO) {
            Some(here) => Some((way, here)),
            // A way of one point ends where it begins.
            None => return stops,
        },
        None => None,
    };
    let mut aim = match pursuit.goal {
        PursuitGoal::GetAhead if !quarry.lost => {
            gets_ahead(&driver, &quarry.seen, here, &mut state.side)
        }
        _ => None,
    }
    .unwrap_or_else(|| follows(&driver, &quarry, here));
    if let Some((way, here)) = here {
        aim.speed = aim.speed.min(way.speed(&driver, &here));
    }
    keeps_clear(&driver, neighbours(), here.map(|(_, here)| here), &mut aim);

    let mut input = driver.drives(aim);
    backs_out(&driver, state, &mut input, dt, || {
        driver.blocked_behind(neighbours().chain([quarry.seen]))
    });
    input
}

/// The input that takes a vehicle towards a point at a speed: what a request to drive somewhere comes
/// down to. It looks out for nothing and keeps nothing.
pub fn drive_towards(
    chaser: &Chaser<'_>,
    point: WorldPos,
    speed_mps: f32,
    tuning: &PursuitTuning,
) -> VehicleInput {
    let aim = Aim {
        point: flat(point.relative_to(chaser.motion.position)),
        speed: speed_mps,
    };
    let driver = Driver::new(chaser, tuning)
        .filter(|_| aim.point.length_squared().is_finite() && speed_mps.is_finite());
    match driver {
        Some(driver) => driver.drives(aim),
        None => VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        },
    }
}

/// Behind the quarry, or to where it was lost.
fn follows(driver: &Driver<'_>, quarry: &Known, here: Option<(&Way<'_>, Place)>) -> Aim {
    let (tuning, seen) = (&driver.tuning, &quarry.seen);
    let to = unit(seen.at).unwrap_or(driver.own.ahead);
    let (mut far, mut goes) = (seen.at.length(), seen.goes.dot(to));
    let mut ends = [to, to];
    let mut point = seen.at;
    if let Some((way, here)) = here {
        if let Some(there) = way.nearest(seen.at) {
            // Round a bend it is further than it looks. Off the way, or as good as beside it, not.
            let along = there.along - here.along;
            if along > far || seen.at.dot(here.way) < 0.0 {
                far = along;
                goes = seen.goes.dot(there.way);
                ends = [here.way, there.way];
            }
        }
        point = way.point(driver, &here, 0.0).unwrap_or(point);
    }
    if quarry.lost {
        // To the place itself.
        return Aim {
            point,
            speed: if far < 1.0 {
                0.0
            } else {
                driver.closes(far, 0.0)
            },
        };
    }
    let gap = far - driver.own.reach(ends[0]) - seen.reach(ends[1]);
    let asked = tuning.gap_m + tuning.gap_s * goes.max(0.0);
    let speed = driver
        .closes(gap - asked, goes)
        .min(driver.safe(gap, 0.5 * tuning.gap_m, goes));
    Aim { point, speed }
}

/// Past the quarry and in front of it; `None` where there is no room to pass.
fn gets_ahead(
    driver: &Driver<'_>,
    quarry: &Seen,
    here: Option<(&Way<'_>, Place)>,
    side: &mut i8,
) -> Option<Aim> {
    let tuning = &driver.tuning;
    let there = here.and_then(|(way, _)| way.nearest(quarry.at));
    let way = match there {
        Some(there) => there.way,
        None => unit(quarry.goes)
            .filter(|_| quarry.goes.length() > 1.0)
            .unwrap_or(quarry.ahead),
    };
    let across = right_of(way);
    // How far ahead of the quarry the chaser is, and how far to the right of it.
    let (ahead, right) = match (here, there) {
        (Some((_, here)), Some(there)) => (here.along - there.along, here.right - there.right),
        _ => (-quarry.at.dot(way), -quarry.at.dot(across)),
    };
    let long = driver.own.reach(way) + quarry.reach(way);
    let beside = driver.own.half.x + quarry.reach(across);
    let passed = ahead > long + 0.5 * tuning.gap_m;
    let mut off = 0.0;
    if !passed {
        let needs = 2.0 * (driver.own.half.x + tuning.side_gap_m);
        let room = |to: f32| {
            there.map_or(f32::INFINITY, |there| {
                there.half - to * there.right - quarry.reach(across)
            })
        };
        if *side == 0 || room(f32::from(*side)) < needs {
            let [left_m, right_m] = [room(-1.0), room(1.0)];
            let to_right = if left_m == right_m {
                right > 0.0
            } else {
                right_m > left_m
            };
            *side = if to_right { 1 } else { -1 };
        }
        if room(f32::from(*side)) < needs && ahead < -long {
            *side = 0;
            return None;
        }
        off = f32::from(*side) * (beside + tuning.side_gap_m);
    } else {
        *side = 0;
    }
    let goes = quarry.goes.dot(way);
    let mut speed = driver.closes(long + tuning.gap_m - ahead, goes);
    if ahead < 0.0 && right.abs() < beside + 0.5 * tuning.side_gap_m {
        speed = speed.min(driver.safe(-ahead - long, tuning.side_gap_m, goes));
    }
    let point = match (here, there) {
        (Some((way, here)), Some(there)) => {
            let right = if passed { 0.0 } else { there.right + off };
            way.point(driver, &here, right)?
        }
        _ => quarry.at + way * (ahead + driver.looks_m()) + across * off,
    };
    Some(Aim { point, speed })
}

/// Steers beside whatever is in the way, and slows down behind it.
fn keeps_clear(
    driver: &Driver<'_>,
    neighbours: impl Iterator<Item = Seen>,
    here: Option<Place>,
    aim: &mut Aim,
) {
    let tuning = &driver.tuning;
    let Some(way) = unit(aim.point) else {
        return;
    };
    let across = right_of(way);
    // As far ahead as it takes to stop.
    let soon = driver.speed.max(0.0) / driver.brakes_with() + tuning.look_s;
    let mut nearest = f32::INFINITY;
    for other in neighbours {
        let (ahead, right) = (other.at.dot(way), other.at.dot(across));
        let gap = ahead - other.reach(way) - driver.own.reach(way);
        let beside = other.reach(across) + driver.own.reach(across);
        if ahead <= 0.0 {
            continue;
        }
        let goes = other.goes - driver.own.goes;
        let closes = -goes.dot(way);
        let meets = if gap <= 0.0 {
            0.0
        } else if closes > 0.1 {
            gap / closes
        } else {
            f32::INFINITY
        };
        if right.abs() < beside + 0.5 * tuning.side_gap_m && gap > -driver.own.half.y {
            let other = other.goes.dot(way);
            aim.speed = aim.speed.min(driver.safe(gap, tuning.side_gap_m, other));
        }
        if meets > soon || gap > nearest {
            continue;
        }
        let then = right + goes.dot(across) * meets;
        let needs = beside + tuning.side_gap_m;
        if then.abs() < needs {
            nearest = gap;
            // By the side on which it is not.
            let mut to = if then > 0.0 {
                then - needs
            } else {
                then + needs
            };
            if let Some(here) = here {
                let spare = (here.half - driver.own.half.x).max(0.0);
                let most = |side: f32| spare - side * here.right;
                if to.signum() * to > most(to.signum()) {
                    let other = if then > 0.0 {
                        then + needs
                    } else {
                        then - needs
                    };
                    if other.signum() * other > most(other.signum()) {
                        continue;
                    }
                    to = other;
                }
            }
            aim.point = way * ahead.max(LEAST_LOOK_M) + across * to;
        }
    }
}

/// Notices that it does not get away, and backs out with the wheels the other way.
fn backs_out(
    driver: &Driver<'_>,
    state: &mut PursuitState,
    input: &mut VehicleInput,
    dt: f32,
    blocked: impl Fn() -> bool,
) {
    let (tuning, chaser) = (&driver.tuning, driver.chaser);
    let backs = !driver.two_wheeler
        && chaser
            .desc
            .gearbox
            .as_ref()
            .is_some_and(|gearbox| gearbox.reverse_ratio > 0.0);
    if state.backs_s > 0.0 {
        if blocked() {
            state.backs_s = 0.0;
        } else {
            let steer = if input.steer < 0.0 { 1.0 } else { -1.0 };
            *input = VehicleInput {
                steer,
                ..VehicleInput::default()
            };
            if chaser.gear < 0 {
                input.throttle = 1.0;
                state.backs_s -= dt;
            } else if !chaser.shifting {
                input.gear_request = GearRequest::Set(-1);
            }
            return;
        }
    }
    let in_gear = chaser.desc.gearbox.is_none() || chaser.gear > 0 && !chaser.shifting;
    if input.throttle > 0.0 && driver.speed.abs() < tuning.stuck_mps {
        if in_gear {
            state.slow_s = (state.slow_s + dt).min(tuning.stuck_s);
        }
    } else {
        state.slow_s = 0.0;
        state.stuck = false;
    }
    if state.slow_s >= tuning.stuck_s {
        state.stuck = true;
        if backs && tuning.back_out_s > 0.0 && !blocked() {
            state.backs_s = tuning.back_out_s;
            state.slow_s = 0.0;
        }
    }
}
