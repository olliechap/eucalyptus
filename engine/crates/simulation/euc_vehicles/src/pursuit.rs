//! Pursuit: what a chaser's driver does to follow a vehicle or to get ahead of it (vehicles spec,
//! Evolution path v1).
//!
//! Plain functions on plain data. [`pursue`] goes by what the caller says the chaser knows, and gives
//! a [`VehicleInput`]; who gives chase, what they see and which way they may drive is the caller's.
//! Everything is worked out on the level, from the chaser's place, so it is the same anywhere in the
//! world.

mod close_in;
mod turns;

pub use close_in::box_slots;

use euc_ecs::Component;
use euc_math::{det, DVec3, Vec2, Vec3, WorldPos};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::wheels::within;
use crate::{
    AxleDesc, ChassisKinematics, GearRequest, VehicleCapabilities, VehicleDesc, VehicleInput,
};

const G: f32 = 9.81;
/// The hardest that anything a chaser drives behind is taken to brake.
const HARDEST_BRAKES_MPS2: f32 = 10.0;
/// How long the driver takes to bring the vehicle to the speed he wants. Shorter, his feet would hunt.
const FEET_S: f32 = 0.35;
/// He lets it roll while it is to slow down by no more than this.
const ROLLS_MPS2: f32 = 1.0;
/// The nearest point to steer for.
const LEAST_LOOK_M: f32 = 4.0;
/// How long a car takes to turn as it is steered.
const ANSWERS_S: f32 = 0.1;
/// How much of what the engine pulls a pass is reckoned with.
const PASSES_WITH: f32 = 0.5;
/// How many side gaps more there are to what it passes, where there is room.
const PASSES_WIDE: f32 = 1.5;
/// From here on, and in full at twice the speed, he makes up for how his tyres slip.
const SLIPS_MPS: f32 = 5.0;
/// How fast he swings out round what he stands close behind.
const SWINGS_MPS: f32 = 1.5;
/// How far aside he steers for each metre ahead.
const SLANTS: f32 = 0.3;
/// Whoever wants to go no faster than so many times what counts as stuck cannot be.
const GOES_ON: f32 = 2.0;
/// And whoever gets faster by so much of it, in the time that it takes to be stuck, is not.
const GETS_FASTER: f32 = 0.1;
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
    /// Stay behind it, by [`PursuitTuning::gap_m`] and [`PursuitTuning::gap_s`]. From beside the
    /// quarry or in front of it the chaser goes aside and lets it past first. Where the way is too
    /// narrow for that the quarry runs into it: there, ask for [`Self::GetAhead`].
    #[default]
    Follow,
    /// Pass it, and stay in front of it by [`PursuitTuning::gap_m`]. For one chaser of a quarry at a
    /// time: several would all want the same place, and may touch on the way there.
    GetAhead,
    /// Hold it from one side, with others at the other sides, until it stands. [`box_slots`] says who
    /// goes where, as its nose points. Each comes up to its place at a distance and leans on the quarry
    /// once it is within 3 m of it, the one ahead with its brakes. A two-wheeler keeps alongside and
    /// does not touch it. Whoever has a side for which the way is too narrow falls in behind.
    ///
    /// Never give two the same place: those that hold a quarry do not keep clear of each other. Nor
    /// do they always miss each other on the way there: from behind, some touch at over 5 m/s.
    ///
    /// From behind, chasers that are no faster than the quarry hold about every second one: one that
    /// goes straight on they do not catch. Send four, faster ones, or have them begin beside it. Four
    /// faster ones from behind hold more than four in five, three of them three in four.
    ///
    /// With [`PursuitTuning::most_ram_mps`] 0 a chaser goes where it would, for this and to stop it,
    /// but keeps clear of the quarry.
    Box(BoxSlot),
    /// Push its tail aside, so that it spins. One push lasts 2.5 s, and then it comes up again. A
    /// two-wheeler keeps alongside instead. For one chaser at a time.
    Stop,
}

/// Where a chaser goes that holds the quarry with others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::BoxSlot")]
pub enum BoxSlot {
    Ahead,
    Behind,
    Left,
    Right,
}

/// What else to keep clear of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbour {
    pub body: Body,
    /// Its place, if it holds the same quarry.
    pub slot: Option<BoxSlot>,
}

impl From<Body> for Neighbour {
    fn from(body: Body) -> Self {
        Self { body, slot: None }
    }
}

/// A point of the middle of the way that a chaser may drive on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WayPoint {
    pub at: WorldPos,
    /// How far the way goes to each side. A chaser that turns round, and that another beside it shuts
    /// in, may put a corner over the edge by about half a metre and at times by more: where a wall or a
    /// drop is there, give a narrower way.
    pub half_width_m: f32,
}

/// How a chaser is driven. What is out of its range is taken for the nearest in it, and what is no
/// number for the default.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::PursuitTuning")]
#[serde(default)]
pub struct PursuitTuning {
    /// From the chaser's nose to the quarry's tail when both stand. Nearer than half of it the driver
    /// brakes as for a hit, and half of it in front of the quarry he counts as past it.
    #[reflect(hint(unit = "m"))]
    pub gap_m: f32,
    /// And so much more by their speed. It is also how long the driver takes to close what is left to
    /// that gap, 1 s at least. He counts on a quarry that brakes at 10 m/s² at most.
    #[reflect(hint(unit = "s"))]
    pub gap_s: f32,
    /// To what it passes, on either side, and to the edge of its way. Past a quarry up to two and a
    /// half times that, where there is room.
    #[reflect(hint(unit = "m"))]
    pub side_gap_m: f32,
    /// How much of what the vehicle can brake and hold across the driver uses. To avoid a hit he may
    /// use all of the brakes. Whoever boxes the quarry in or stops it uses all there is where no way
    /// is given, whatever this says.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub share_of_grip: f32,
    /// How long after it was last seen the quarry is taken to have gone on as it did.
    #[reflect(hint(unit = "s"))]
    pub forgets_s: f32,
    /// How far ahead the driver steers for.
    #[reflect(hint(unit = "s"))]
    pub look_s: f32,
    /// Slower than this for this long, and no faster by the end of it, it is stuck, if the driver
    /// wants to go more than twice as fast.
    #[reflect(hint(unit = "m/s"))]
    pub stuck_mps: f32,
    #[reflect(hint(unit = "s"))]
    pub stuck_s: f32,
    /// How long it then backs out.
    #[reflect(hint(unit = "s"))]
    pub back_out_s: f32,
    /// How fast the driver comes at the quarry's side to push it or to lean on it: across only, not
    /// along. One that swerves towards him meets him faster. At 0 he does not touch it.
    #[reflect(hint(unit = "m/s"))]
    pub most_ram_mps: f32,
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
            most_ram_mps: 4.0,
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
            most_ram_mps: held(self.most_ram_mps, or.most_ram_mps, 0.0, 30.0),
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
    ///
    /// When the quarry turns round, hand it over in the other order. The chaser then comes round too: it
    /// slows down first, and where the way is too narrow to do it in one it goes ahead and back by
    /// turns. It leaves a way that is not 1 m or so wider than it is long by what is missing. A
    /// two-wheeler cannot back: a motorbike needs a way of 7 m, and stands before what is ahead of it.
    /// Shut in, either says so with [`PursuitState::is_stuck`]. Whoever
    /// holds the quarry's side as it turns off the way is pushed off with it.
    ///
    /// Of several that are to turn beside each other the one that is further on goes first. Before it
    /// begins, a chaser drives on from anything near it and further on that does not point along the
    /// way, at up to 3 m/s, and turns when it is 2 m clear of it, or after 5 s: from a wreck, oncoming
    /// traffic and the quarry too. It stops before what is ahead of it as it does. Where too little of the
    /// way is left it waits instead, up to about 2.5 s. One that already turns does neither, and of two
    /// that are exactly level both turn. One that is shut in beside another goes over the edge a little
    /// ([`WayPoint::half_width_m`]).
    ///
    /// A two-wheeler looks further for others that move, for its whole circle has to be clear of theirs,
    /// and one that has begun to wait for such a one goes on with it as it falls behind.
    ///
    /// One that comes the other way where there is no room for two it stands for: whether they touch
    /// is then up to the other.
    ///
    /// Of a long one the driver sees the 44 stretches from where he is on, and more as he goes: at
    /// 5 m from point to point that is 220 m, enough to brake in from any speed. The time of a call
    /// grows with the points and with the neighbours: 400 of the one or 20 of the other double it.
    pub corridor: &'a [WayPoint],
    /// What else to keep clear of: other chasers, traffic, wrecks. Not the quarry.
    /// The driver minds the 12 that he meets soonest; hand him those near him. Turning round he minds the
    /// first 12 in the list that are near enough, and a two-wheeler counts ones further off as near.
    pub neighbours: &'a [Neighbour],
    pub tuning: &'a PursuitTuning,
}

/// What a chaser's driver keeps from tick to tick. One for each chaser, and a new one for each chase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PursuitState {
    /// How long it has got no faster, and how long it is still to back out.
    slow_s: f32,
    backs_s: f32,
    /// The fastest it went since then.
    best_mps: f32,
    /// The side it passes on: -1 left, 1 right, 0 none yet.
    side: i8,
    /// How long it is still to push.
    pushes_s: f32,
    /// Which way it turns round, and whether it backs or goes straight as it does.
    turns: i8,
    turns_back: bool,
    turns_not: bool,
    /// It was shut in at it, and goes over the edge a little.
    turns_wide: bool,
    /// One that cannot back lets another turn first.
    waits: bool,
    /// How far round it got so, and how long it has got no further.
    turned: f32,
    turned_s: f32,
    stuck: bool,
    lost: bool,
    /// Where the quarry was at last, and how fast it went.
    known: Option<([f64; 3], [f32; 2])>,
}

impl Component for PursuitState {}

impl PursuitState {
    fn does_not_turn(&mut self) {
        (self.turns, self.turns_back, self.turns_not) = (0, false, false);
        (self.turns_wide, self.waits) = (false, false);
        (self.turned, self.turned_s) = (0.0, 0.0);
    }

    /// It does not get away, or something that stands keeps it from getting on: it backs out, or waits
    /// if it cannot or if there is no way round.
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
    /// The driver does not count on it to brake hard: one that he is about to touch, or a mate.
    steady: bool,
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
            steady: false,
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
    /// The steepest that he goes aside at.
    slants: Option<f32>,
}

/// What the driver has settled on: a point to steer for, from the chaser, and the speed.
#[derive(Clone, Copy)]
struct Aim {
    point: Vec2,
    speed: f32,
    /// How his line turns to the right. Where it takes a tighter bend than that to come back to it he
    /// runs wide, and slows down.
    turns: f32,
}

/// What the driver wants: so far to the right of his line, and the speed.
#[derive(Clone, Copy)]
struct Wish {
    right: f32,
    speed: f32,
    /// He goes on to his line, not aside of it.
    keeps: bool,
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
            slants: None,
        })
    }

    /// The brakes and the ground across that he uses.
    fn brakes_with(&self) -> f32 {
        self.brakes * self.tuning.share_of_grip
    }

    /// Whether it may touch the quarry at all.
    fn rams(&self) -> bool {
        self.tuning.most_ram_mps > 0.0 && !self.two_wheeler
    }

    fn holds(&self) -> f32 {
        self.across * self.tuning.share_of_grip
    }

    /// How much of that he uses to go aside.
    fn goes_aside_with(&self) -> f32 {
        let share = if self.two_wheeler {
            LEANS_ASIDE
        } else {
            ASIDE_MPS * ASIDE_MPS / (self.speed * self.speed).max(0.1)
        };
        self.holds() * share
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
        // A long one that steers for a point nearer than its own length swings from lock to lock.
        let least = LEAST_LOOK_M.max(2.0 * self.own.half.y);
        ((self.tuning.look_s + 2.0 * self.leans_s()) * self.speed.max(0.0)).max(least)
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

    /// The same behind any other.
    fn safe_behind(&self, gap: f32, left: f32, other: f32, steady: bool) -> f32 {
        if steady {
            other.max(0.0) + (2.0 * self.brakes_with() * (gap - left).max(0.0)).sqrt()
        } else {
            self.safe(gap, left, other)
        }
    }

    /// The speed from which it stands before something meets it that comes at `comes`, `gap` away.
    fn stands_before(&self, gap: f32, comes: f32) -> f32 {
        let room = 2.0 * self.brakes_with() * (gap - STANDS_OFF_M).max(0.0);
        (comes * comes + room).sqrt() - comes
    }

    /// The speed with which it comes, `gap` further on, only after `over_s`.
    fn lets_pass(&self, gap: f32, over_s: f32) -> f32 {
        let gap = (gap - self.tuning.side_gap_m).max(0.0);
        gap / (over_s + LETS_PASS_S)
    }

    /// The speed to close `off` metres in with, on another that goes at `other`.
    fn closes(&self, off: f32, other: f32) -> f32 {
        let by = off / self.tuning.gap_s.max(1.0);
        let most = (2.0 * self.brakes_with() * off.max(0.0)).sqrt();
        other + if off > 0.0 { by.min(most) } else { by }
    }

    /// The bend to a point, to the right, for each metre, and the speed it can be taken at.
    fn bend(&self, aim: &Aim) -> (f32, f32) {
        let point = aim.point;
        let far = point.length();
        let Some(way) = unit(point) else {
            return (0.0, f32::INFINITY);
        };
        let (along, across) = (way.dot(self.own.ahead), way.dot(right_of(self.own.ahead)));
        // Where it points by the time that it answers, beside how its line turns. A rider who did so would weave: he leans first.
        let lags = if self.two_wheeler { 0.0 } else { ANSWERS_S };
        let off = det::atan2(across, along) - (self.yaws - self.speed * aim.turns) * lags;
        let off = within(
            off,
            -std::f32::consts::FRAC_PI_2,
            std::f32::consts::FRAC_PI_2,
        );
        let bend = 2.0 * det::sin(off) / far.min(self.looks_m()).max(0.5);
        let fast = self.speed * self.speed;
        // The speed leaves some of the grip, and that is what he corrects with.
        let most = (1.0 / self.tightest_m).min(self.across / fast.max(0.01));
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
        } else if bend * aim.turns > 0.0 {
            let bend = bend.abs().min(2.0 * aim.turns.abs());
            (self.holds() / bend.max(1e-6)).sqrt()
        } else {
            f32::INFINITY
        };
        (within(bend, -most, most), speed)
    }

    /// The axle that steers the most.
    fn steered(&self) -> Option<&AxleDesc> {
        let axles = self.chaser.desc.axles.iter();
        let most = axles.max_by(|a, b| a.max_steer_rad.abs().total_cmp(&b.max_steer_rad.abs()));
        most.filter(|axle| axle.max_steer_rad.abs() > 1e-3)
    }

    /// How far behind its middle those wheels are that do not steer. Where all do, as far as the ones
    /// that steer are ahead of it.
    fn base_m(&self) -> f32 {
        let axles = &self.chaser.desc.axles;
        let still = axles.iter().filter(|axle| axle.max_steer_rad == 0.0);
        let (sum, count) = still.fold((0.0, 0.0f32), |(sum, n), axle| {
            (sum + axle.position[2], n + 1.0)
        });
        if count > 0.0 {
            sum / count
        } else {
            self.steered().map_or(0.0, |axle| -axle.position[2])
        }
    }

    /// The steer that takes a bend.
    fn steers(&self, bend: f32) -> f32 {
        if self.two_wheeler {
            // The rider's steer is a share of the tightest that the ground and the lock allow.
            let tightest = (1.0 / self.tightest_m)
                .min(self.across / (self.speed * self.speed).max(0.01))
                .max(1e-4);
            return bend / tightest;
        }
        let Some(axle) = self.steered() else {
            return 0.0;
        };
        // Round the middle of those that do not steer.
        let base = self.base_m() - axle.position[2];
        // Fast, its tyres slip, and it turns less than its wheels point: he makes up for it.
        let turns = self.yaws / self.speed.max(1.0);
        let moves = ((self.speed - SLIPS_MPS) / SLIPS_MPS).clamp(0.0, 1.0);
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

    /// The input, and the speed that he wants.
    fn drives(&self, aim: Aim) -> (VehicleInput, f32) {
        let (bend, most) = self.bend(&aim);
        let mut input = VehicleInput {
            steer: self.steers(bend),
            gear_request: self.shifts(),
            ..VehicleInput::default()
        };
        let speed = aim.speed.min(most);
        self.feet(speed, &mut input);
        (input.sanitised(), speed)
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

/// How many stretches of its way the chaser sees at once, and how many of them behind it.
const SEES: usize = 48;
const SEES_BEHIND: usize = 4;

/// Between two points of the way: from where, which way, how long, how far along it begins, and how
/// wide it is at both ends.
#[derive(Clone, Copy, Default)]
struct Stretch {
    from: Vec2,
    way: Vec2,
    long: f32,
    begins: f32,
    half: [f32; 2],
}

/// The way a chaser may drive on, from its own place: as much of it as it sees.
#[derive(Clone, Copy)]
struct Way {
    stretches: [Stretch; SEES],
    count: usize,
    /// It goes on after them.
    goes_on: bool,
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

impl Stretch {
    fn place(&self, on: f32) -> Place {
        Place {
            along: self.begins + on,
            right: 0.0,
            way: self.way,
            half: self.half[0] + (self.half[1] - self.half[0]) * on / self.long,
            middle: self.from + self.way * on,
        }
    }
}

impl Way {
    /// `None` for no way at all, which leaves the chaser to drive anywhere.
    fn new(points: &[WayPoint], from: WorldPos) -> Option<Self> {
        if points.is_empty() {
            return None;
        }
        let at = |point: &WayPoint| {
            let at = flat(point.at.relative_to(from));
            (at.length_squared().is_finite() && point.half_width_m.is_finite())
                .then_some((at, point.half_width_m.max(0.0)))
        };
        // Of a long one, from a little behind the stretch that is nearest.
        let mut first = 0;
        if points.len() > SEES + 1 {
            let mut least = f32::INFINITY;
            for (k, pair) in points.windows(2).enumerate() {
                let (Some((a, _)), Some((b, _))) = (at(&pair[0]), at(&pair[1])) else {
                    break;
                };
                let by = b - a;
                let on = within(-a.dot(by) / by.length_squared().max(1e-6), 0.0, 1.0);
                let off = (a + by * on).length_squared();
                if off < least {
                    (first, least) = (k, off);
                }
            }
            first = first.saturating_sub(SEES_BEHIND);
        }
        let mut way = Self {
            stretches: [Stretch::default(); SEES],
            count: 0,
            goes_on: false,
        };
        let mut along = 0.0;
        let mut points = points[first..].iter().map_while(at);
        let mut last = points.next();
        for to in points {
            let Some(from) = last.replace(to) else {
                break;
            };
            let by = to.0 - from.0;
            let long = by.length();
            // Two points in one place are one.
            if long <= 1e-3 || !long.is_finite() {
                continue;
            }
            if way.count == SEES {
                way.goes_on = true;
                break;
            }
            way.stretches[way.count] = Stretch {
                from: from.0,
                way: by * (1.0 / long),
                long,
                begins: along,
                half: [from.1, to.1],
            };
            way.count += 1;
            along += long;
        }
        Some(way)
    }

    /// The part of it that is within so far of a place on it, and straight on back from where it begins.
    fn around(&self, along: f32, by: f32) -> Self {
        let mut near = Self {
            stretches: [Stretch::default(); SEES],
            count: 0,
            goes_on: self.goes_on,
        };
        if let Some(first) = self.stretches().next().filter(|_| along < by) {
            let long = by + first.from.length();
            near.stretches[0] = Stretch {
                from: first.from - first.way * long,
                long,
                begins: -long,
                half: [first.half[0]; 2],
                ..*first
            };
            near.count = 1;
        }
        for stretch in self.stretches() {
            let within =
                stretch.begins + stretch.long >= along - by && stretch.begins <= along + by;
            if within && near.count < SEES {
                near.stretches[near.count] = *stretch;
                near.count += 1;
            }
        }
        near
    }

    fn stretches(&self) -> impl Iterator<Item = &Stretch> {
        self.stretches[..self.count].iter()
    }

    /// Where a point is nearest to the way.
    fn nearest(&self, point: Vec2) -> Option<Place> {
        let mut best = None;
        let mut least = f32::INFINITY;
        for stretch in self.stretches() {
            // One that begins so far off is no nearer than what it has: most are, and this is most of
            // what a call costs.
            let begins = (point - stretch.from).length_squared();
            if begins > 4.0 * least && begins > 4.0 * stretch.long * stretch.long {
                continue;
            }
            let on = within((point - stretch.from).dot(stretch.way), 0.0, stretch.long);
            let off = (point - (stretch.from + stretch.way * on)).length_squared();
            if off < least {
                least = off;
                best = Some((stretch, on));
            }
        }
        best.map(|(stretch, on)| {
            let mut place = stretch.place(on);
            place.right = (point - place.middle).dot(right_of(place.way));
            place
        })
    }

    /// How much of a step any of its stretches goes on this way: the cosine of its greatest turn from it.
    fn least_along(&self, way: Vec2) -> f32 {
        let along = self.stretches().map(|stretch| stretch.way.dot(way));
        along.fold(1.0, f32::min)
    }

    /// Half its width where it is narrowest, from so far along to so far.
    fn narrowest(&self, from: f32, to: f32) -> f32 {
        let within = |s: &&Stretch| s.begins + s.long > from && s.begins < to;
        let half = self.stretches().filter(within).flat_map(|s| s.half);
        half.fold(f32::INFINITY, f32::min)
    }

    /// The place so far along, or its end.
    fn place(&self, along: f32) -> Option<Place> {
        let mut last = None;
        for stretch in self.stretches() {
            last = Some(stretch);
            if along <= stretch.begins + stretch.long {
                break;
            }
        }
        last.map(|stretch| stretch.place(within(along - stretch.begins, 0.0, stretch.long)))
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
                .take_while(|stretch| stretch.begins < to.along)
                .filter(|stretch| stretch.begins > here.along);
            let cuts = between.any(|stretch| {
                let spare = (0.5 * (stretch.half[0] - half)).max(0.2);
                (stretch.from.dot(right_of(chord)) + off).abs() > spare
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
        for stretch in self.stretches() {
            let (way, long, begins) = (stretch.way, stretch.long, stretch.begins);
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
                    let spare = 0.5 * (stretch.half[0] - driver.own.half.x).max(0.2);
                    let radius = room.min(spare * cos / (1.0 - cos)).max(driver.tightest_m);
                    let far =
                        (begins - (radius * sin / cos).min(0.5 * before_m) - here.along).max(0.0);
                    most = most.min((holds * radius + 2.0 * brakes * far).sqrt());
                }
            }
            before = Some((way, long));
        }
        if self.goes_on {
            return most;
        }
        let left = ends
            - here.along
            - driver.own.half.y
            - driver.tuning.side_gap_m
            - driver.speed.max(0.0) * (FEET_S + ANSWERS_S);
        most.min((2.0 * brakes * left.max(0.0)).sqrt())
    }
}

/// What the chaser drives along: how far along it and how far to the right of it anything is.
enum Line<'a> {
    Way(&'a Way),
    /// Through a point, straight on.
    Straight(Vec2, Vec2),
    /// Through a point, that way there, and round by so much to the right for each metre.
    Round(Vec2, Vec2, f32),
}

impl Line<'_> {
    /// `None` only for a way that has no length.
    fn nearest(&self, point: Vec2) -> Option<Place> {
        let on = |from: Vec2, way: Vec2| {
            let along = (point - from).dot(way);
            Place {
                along,
                right: (point - from).dot(right_of(way)),
                way,
                half: f32::INFINITY,
                middle: from + way * along,
            }
        };
        match *self {
            Self::Way(way) => way.nearest(point),
            Self::Straight(from, way) => Some(on(from, way)),
            Self::Round(from, way, turns) => {
                let radius = 1.0 / turns;
                let centre = from + right_of(way) * radius;
                let Some(out) = unit(point - centre) else {
                    return Some(on(from, way));
                };
                let across = out * -radius.signum();
                let there = right_of(across) * -1.0;
                let middle = centre - across * radius;
                Some(Place {
                    along: det::atan2(there.dot(right_of(way)), there.dot(way)) * radius,
                    right: (point - middle).dot(across),
                    way: there,
                    half: f32::INFINITY,
                    middle,
                })
            }
        }
    }

    /// How much it turns to the right for each metre, over so far from a place.
    fn turns(&self, from: &Place, over: f32) -> f32 {
        match *self {
            Self::Way(way) => way.place(from.along + over).map_or(0.0, |to| {
                det::atan2(to.way.dot(right_of(from.way)), to.way.dot(from.way)) / over
            }),
            Self::Straight(..) => 0.0,
            Self::Round(_, _, turns) => turns,
        }
    }

    /// The point to steer for from `here`, so far to the right of the line.
    fn point(&self, driver: &Driver<'_>, here: &Place, right: f32) -> Option<Vec2> {
        match *self {
            Self::Way(way) => way.point(driver, here, right),
            Self::Straight(..) => {
                Some(here.middle + here.way * driver.looks_m() + right_of(here.way) * right)
            }
            Self::Round(_, _, turns) => {
                let turned = within(driver.looks_m() * turns, -1.5, 1.5);
                let (sin, cos) = (det::sin(turned), det::cos(turned));
                let (way, across) = (here.way, right_of(here.way));
                let radius = 1.0 / turns;
                let middle = here.middle + way * (sin * radius) + across * ((1.0 - cos) * radius);
                Some(middle + (across * cos - way * sin) * right)
            }
        }
    }
}

/// The quarry as the chaser takes it to be now.
struct Known {
    seen: Seen,
    /// How fast it turns to the right.
    yaws: f32,
    lost: bool,
}

impl Known {
    /// Its line, on which it goes on as it does.
    fn line<'a>(&self) -> Line<'a> {
        let goes = self.seen.goes.length();
        match unit(self.seen.goes).filter(|_| goes > 1.0) {
            Some(way) if (self.yaws / goes).abs() > 1e-3 => {
                Line::Round(self.seen.at, way, within(self.yaws / goes, -0.2, 0.2))
            }
            Some(way) => Line::Straight(self.seen.at, way),
            None => Line::Straight(self.seen.at, self.seen.ahead),
        }
    }

    /// Straight on, however it turns now, and the way that its nose points where it backs.
    fn straight<'a>(&self) -> Line<'a> {
        let on = |way: &Vec2| self.seen.goes.length() > 1.0 && way.dot(self.seen.ahead) > 0.0;
        let way = unit(self.seen.goes).filter(on);
        Line::Straight(self.seen.at, way.unwrap_or(self.seen.ahead))
    }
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
    (seen.at.length_squared().is_finite() && seen.goes.length_squared().is_finite()).then_some(
        Known {
            seen,
            yaws: -quarry.body.motion.angular.y,
            lost,
        },
    )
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
    let from = pursuit.chaser.motion.position;
    let quarry = match carry_on(&pursuit.quarry, &driver.tuning, from) {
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
                    steady: false,
                };
                Known {
                    seen,
                    yaws: 0.0,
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
    let neighbours = || pursuit.neighbours.iter().filter_map(|n| near(&n.body));

    // A way of one point ends where it begins.
    let goal = if quarry.lost {
        PursuitGoal::Follow
    } else {
        pursuit.goal
    };
    let seen = &quarry.seen;
    // Where it may drive anywhere, it goes by the quarry's own line.
    let way = Way::new(pursuit.corridor, from);
    let boxes = driver.rams() && matches!(goal, PursuitGoal::Box(_) | PursuitGoal::Stop);
    let mut driver = driver;
    if boxes {
        driver.slants = Some(close_in::slants(goal));
        if way.is_none() {
            // All of the grip: what flees does not spare it either.
            driver.tuning.share_of_grip = 1.0;
        }
    }
    // A push ends with whatever else he does.
    let pushes_s = std::mem::take(&mut state.pushes_s);
    let far = (boxes && way.is_none())
        .then(|| close_in::from_afar(&driver, seen, goal))
        .flatten();
    let line = way.as_ref().map_or_else(
        || {
            if let Some(to) = far {
                Line::Straight(Vec2::ZERO, unit(to).unwrap_or(driver.own.ahead))
            } else if boxes {
                quarry.straight()
            } else {
                quarry.line()
            }
        },
        Line::Way,
    );
    let Some(here) = line.nearest(Vec2::ZERO) else {
        return stops;
    };
    if let Line::Way(way) = &line {
        if let Some(input) =
            turns::comes_round(&driver, way, &here, neighbours().chain([*seen]), state, dt)
        {
            return input;
        }
    } else {
        state.does_not_turn();
    }
    let on_way = matches!(line, Line::Way(_));
    let begins_beside = !quarry.lost && is_beside(&driver, seen);
    let wish = match goal {
        PursuitGoal::GetAhead => {
            gets_ahead(&driver, seen, &line, &here, neighbours(), &mut state.side)
                .map(|wish| (wish, Touch::Not))
        }
        PursuitGoal::Box(_) | PursuitGoal::Stop if !boxes => {
            let side = &mut state.side;
            close_in::keeps_by(&driver, seen, &line, &here, goal, neighbours(), side)
                .map(|wish| (wish, Touch::Not))
        }
        PursuitGoal::Box(_) | PursuitGoal::Stop if far.is_some() => {
            let to = far.unwrap_or(Vec2::ZERO);
            let wish = Wish {
                right: 0.0,
                speed: driver.closes(to.length(), seen.goes.length()),
                keeps: false,
            };
            Some((wish, Touch::Not))
        }
        PursuitGoal::Box(_) | PursuitGoal::Stop => {
            let push = (pushes_s, dt);
            close_in::closes_in(&driver, seen, &line, &here, goal, neighbours(), state, push)
        }
        PursuitGoal::Follow if begins_beside => {
            falls_in(&driver, seen, &line, &here).map(|wish| (wish, Touch::Not))
        }
        PursuitGoal::Follow => None,
    };
    let touch = wish.as_ref().map_or(Touch::Not, |(_, touch)| *touch);
    let touches = touch != Touch::Not;
    let wish = wish.map(|(wish, _)| wish);
    let passes = wish.is_some();
    let mut wish =
        wish.unwrap_or_else(|| follows(&driver, &quarry, on_way.then_some((&line, &here))));
    // Or, where it is not behind it on that, by the line to it.
    let behind = here.along < 0.0
        && here.right.abs() < -here.along
        && here.way.dot(unit(seen.goes).unwrap_or(here.way * -1.0)) > 0.5;
    let (line, here) = if on_way || passes || behind {
        (line, here)
    } else {
        let to = Line::Straight(Vec2::ZERO, unit(seen.at).unwrap_or(driver.own.ahead));
        let here = to.nearest(Vec2::ZERO).unwrap_or(here);
        (to, here)
    };
    if let Line::Way(way) = &line {
        wish.speed = wish.speed.min(way.speed(&driver, &here));
    }
    // One that gives a pass up beside the quarry keeps clear of it too.
    let minds = goal != PursuitGoal::Follow && !touches;
    let mates = |n: &&Neighbour| !(touches && n.slot.is_some());
    let bodies = pursuit.neighbours.iter().filter(mates);
    let steady = |n: &Neighbour| {
        let seen = near(&n.body)?;
        Some(Seen {
            steady: boxes && n.slot.is_some(),
            ..seen
        })
    };
    let quarry_too = minds.then_some(Seen {
        steady: boxes,
        ..*seen
    });
    let bodies = bodies.filter_map(steady).chain(quarry_too);
    let close = keeps_clear(
        &driver,
        bodies,
        &line,
        &here,
        &mut wish,
        if on_way {
            seen.goes.dot(here.way).max(0.0)
        } else {
            f32::INFINITY
        },
    );
    let straight_to = wish.keeps && !passes && !on_way;
    let point = if close.nose_first {
        Some(driver.own.ahead * driver.looks_m())
    } else if straight_to {
        Some(seen.at)
    } else {
        let bends = match goal {
            PursuitGoal::Box(slot) if boxes && !on_way && far.is_none() => {
                close_in::bends(&driver, seen, quarry.yaws, slot, touches)
            }
            _ => 0.0,
        };
        line.point(&driver, &here, wish.right + bends)
    };
    let aim = Aim {
        point: point.unwrap_or(Vec2::ZERO),
        speed: wish.speed,
        turns: line.turns(&here, driver.looks_m()),
    };

    let (mut input, wants) = driver.drives(aim);
    if touches {
        if touch == Touch::Brakes {
            (input.throttle, input.brake) = (0.0, 1.0);
        }
        // Whoever pushes is not stuck.
        (state.slow_s, state.best_mps, state.backs_s) = (0.0, 0.0, 0.0);
        state.stuck = false;
        return input;
    }
    backs_out(&driver, state, &mut input, wants, close, dt, || {
        driver.blocked_behind(neighbours().chain([*seen]))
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
        turns: 0.0,
    };
    let driver = Driver::new(chaser, tuning)
        .filter(|_| aim.point.length_squared().is_finite() && speed_mps.is_finite());
    match driver {
        Some(driver) => driver.drives(aim).0,
        None => VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        },
    }
}

/// Whether it is beside a quarry that goes on, or in front of it, and so has to fall in first.
fn is_beside(driver: &Driver<'_>, quarry: &Seen) -> bool {
    // One that backs is not falling in with anyone.
    let way = unit(quarry.goes).filter(|_| quarry.goes.dot(quarry.ahead) > 1.0);
    way.is_some_and(|way| quarry.at.dot(way) < driver.own.reach(way) + quarry.reach(way))
}

/// Beside the quarry, and slower than it, until it is behind it. Not where the quarry is well ahead on
/// the way, round a bend.
fn falls_in(driver: &Driver<'_>, quarry: &Seen, line: &Line<'_>, here: &Place) -> Option<Wish> {
    let there = line.nearest(quarry.at)?;
    let goes = quarry.goes.dot(there.way);
    let right = here.right - there.right;
    let ahead = there.along - here.along;
    let long = driver.own.reach(here.way) + quarry.reach(there.way);
    if matches!(line, Line::Way(_)) && ahead > long {
        return None;
    }
    let gap_m = driver.tuning.side_gap_m;
    let wide = quarry.reach(right_of(there.way));
    let beside = driver.own.half.x + wide;
    let mut side = if right < 0.0 { -1.0 } else { 1.0 };
    // In front of it he goes aside first, to the side that has room for him.
    let fits =
        |side: f32| there.half - side * there.right - wide >= 2.0 * (driver.own.half.x + gap_m);
    if ahead < -long && !fits(side) && fits(-side) {
        side = -side;
    }
    let speed = if side * right > beside + 0.5 * gap_m {
        (goes - FALLS_IN_MPS).max(0.0)
    } else {
        goes + 1.0
    };
    Some(Wish {
        right: there.right + side * (beside + 2.0 * gap_m),
        speed,
        keeps: false,
    })
}

/// Behind the quarry, or to where it was lost.
fn follows(driver: &Driver<'_>, quarry: &Known, on: Option<(&Line<'_>, &Place)>) -> Wish {
    let (tuning, seen) = (&driver.tuning, &quarry.seen);
    let to = unit(seen.at).unwrap_or(driver.own.ahead);
    let (mut far, mut goes) = (seen.at.length(), seen.goes.dot(to));
    let mut ends = [to, to];
    if let Some((there, here)) = on.and_then(|(line, here)| Some((line.nearest(seen.at)?, here))) {
        // Round a bend it is further than it looks. Off the way, or as good as beside it, not.
        let along = there.along - here.along;
        if along > far || seen.at.dot(here.way) < 0.0 {
            far = along;
            goes = seen.goes.dot(there.way);
            ends = [here.way, there.way];
        }
    }
    let speed = if quarry.lost {
        // To the place itself.
        if far < 1.0 {
            0.0
        } else {
            driver.closes(far, 0.0)
        }
    } else {
        let gap = far - driver.own.reach(ends[0]) - seen.reach(ends[1]);
        let asked = tuning.gap_m + tuning.gap_s * goes.max(0.0);
        driver
            .closes(gap - asked, goes)
            .min(driver.safe(gap, 0.5 * tuning.gap_m, goes))
    };
    Wish {
        right: 0.0,
        speed,
        keeps: true,
    }
}

/// Past the quarry and in front of it; `None` where there is no room to pass.
fn gets_ahead(
    driver: &Driver<'_>,
    quarry: &Seen,
    line: &Line<'_>,
    here: &Place,
    others: impl Iterator<Item = Seen>,
    side: &mut i8,
) -> Option<Wish> {
    let tuning = &driver.tuning;
    let there = line.nearest(quarry.at)?;
    let (way, across) = (there.way, right_of(there.way));
    // How far ahead of the quarry the chaser is.
    let ahead = here.along - there.along;
    let long = driver.own.reach(here.way) + quarry.reach(way);
    let beside = driver.own.half.x + quarry.reach(across);
    let goes = quarry.goes.dot(way);
    let mut speed = driver.closes(long + tuning.gap_m - ahead, goes);
    if ahead > long + 0.5 * tuning.gap_m {
        // On its line: on a road of two lanes, in its lane.
        *side = 0;
        return Some(Wish {
            right: there.right,
            speed,
            keeps: true,
        });
    }
    // As far as the pass goes on.
    let looks = driver.looks_m();
    let turns = [1.0, 2.0, 4.0]
        .map(|k| line.turns(&there, k * looks))
        .into_iter()
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0);
    let needs = 2.0 * (driver.own.half.x + tuning.side_gap_m);
    // How long until it is past.
    let (left, faster) = (long + 0.5 * tuning.gap_m - ahead, driver.speed - goes);
    let pulls = PASSES_WITH * driver.pulls;
    let takes_s = ((faster * faster + 2.0 * pulls * left).max(0.0).sqrt() - faster) / pulls;
    let takes_s = takes_s + 2.0 * tuning.look_s;
    // As wide as the way is all that while, beside a quarry that goes on as it swings.
    let half = match line {
        Line::Way(way) if ahead < long => {
            let over = goes.max(0.0) * takes_s + left;
            way.narrowest(there.along - long, there.along + over)
        }
        _ => there.half,
    };
    let sways = SWAYS_S * quarry.goes.dot(across).abs();
    let room = |to: f32| half - to * there.right - quarry.reach(across) - sways;
    let [left_m, right_m] = [room(-1.0), room(1.0)];
    if *side == 0 || room(f32::from(*side)) < needs {
        let to_right = if left_m == right_m {
            here.right > there.right
        } else {
            right_m > left_m
        };
        *side = if to_right { 1 } else { -1 };
    }
    let to = f32::from(*side);
    if room(to) < needs && ahead < -long {
        *side = 0;
        return None;
    }
    // Wide of it where there is room, for should it turn towards the chaser, that takes time to answer.
    let spare = 0.5 * (room(to) - needs).max(0.0);
    let off = to * (beside + tuning.side_gap_m + spare.min(PASSES_WIDE * tuning.side_gap_m));
    if ahead < 0.0 {
        // Not into what comes the other way before it is past and back in its lane.
        let turned = match line {
            Line::Way(way) => way.least_along(there.way),
            _ => -1.0,
        };
        let meets = |other: Seen| {
            // Most go the same way, and to look up where they are is what costs. On a way that turns
            // by less than a right angle they come at a slant at most, and he minds that as he goes.
            if turned > 0.0 && other.goes.dot(way) > 0.0 {
                return false;
            }
            let Some(place) = line.nearest(other.at) else {
                return false;
            };
            let comes = -other.goes.dot(place.way);
            let far = place.along - here.along;
            let reach = driver.own.half.x + other.reach(right_of(place.way));
            comes > COMES_MPS
                && far > 0.0
                && (place.right - there.right - off).abs() < reach + tuning.side_gap_m
                && far < (comes + goes) * takes_s + left + driver.own.reach(way) + other.reach(way)
        };
        if others.into_iter().any(meets) {
            *side = 0;
            return None;
        }
    }
    // Its own bend, beside the line.
    if turns.abs() > 1e-4 {
        for right in [there.right + off, here.right] {
            let radius = (1.0 / turns - right).abs().max(driver.tightest_m);
            speed = speed.min((driver.holds() * radius).sqrt());
        }
    }
    Some(Wish {
        right: there.right + off,
        speed,
        keeps: false,
    })
}

/// The most of what is near that the driver minds at once.
const MINDS: usize = 12;

/// What is in the way: until the chaser meets it, and from where to where it then is, to the right.
#[derive(Clone, Copy)]
struct Blocks {
    meets_s: f32,
    from: f32,
    to: f32,
    gap: f32,
    goes: f32,
    /// From middle to middle where they touch.
    beside: f32,
    right: f32,
    misses: bool,
    steady: bool,
}

/// How much slower than the quarry he goes until he is behind it.
const FALLS_IN_MPS: f32 = 4.0;

/// What a chaser that closes in does about the quarry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Touch {
    Not,
    Pushes,
    /// Leans on it with all of the brakes.
    Brakes,
}

/// Faster than this across the way, and twice as fast as along it, something crosses it, in m/s.
const CROSSES_MPS: f32 = 2.0;
/// He lets that be past by so long, in seconds, and minds it for so long.
const LETS_PASS_S: f32 = 0.2;
const CROSSES_WITHIN_S: f32 = 12.0;
/// Up to this he goes aside with all the grip that he uses. Faster, a vehicle swings on when he
/// straightens it, and he uses less, by the square of the speed. In m/s. A rider, who has to lean
/// first, always uses this share of it.
const ASIDE_MPS: f32 = 17.0;
const LEANS_ASIDE: f32 = 0.5;
/// For so long he counts on a quarry that swings to go on to that side.
const SWAYS_S: f32 = 0.6;
/// Something that comes towards him as fast as this he stands for, in m/s, so far from it.
const COMES_MPS: f32 = 1.0;
const STANDS_OFF_M: f32 = 3.5;

/// How much faster than a mate he may go beside it, in m/s.
const MATES_MPS: f32 = 5.0;

/// What something that stands close by means for the driver.
#[derive(Clone, Copy, Default)]
struct Close {
    /// It keeps him from getting on.
    holds: bool,
    /// There is a way round it.
    round: bool,
    /// It is beside him, so near that he goes on as his nose points until he is past it.
    nose_first: bool,
}

/// Steers beside whatever is in the way, and slows down behind it.
fn keeps_clear(
    driver: &Driver<'_>,
    bodies: impl Iterator<Item = Seen>,
    line: &Line<'_>,
    here: &Place,
    wish: &mut Wish,
    slows: f32,
) -> Close {
    let tuning = &driver.tuning;
    let own = driver.own;
    // As far ahead as it takes to stop.
    let soon = driver.speed.max(0.0) / driver.brakes_with() + 2.0 * tuning.look_s;
    // Standing behind it he still means to go on.
    let speed = driver.speed.max(
        wish.speed
            .min(driver.speed + driver.brakes_with() * tuning.look_s),
    );
    let sways = own.goes.dot(right_of(here.way));
    // One that swings out slowly stands across its line for a while, but not for long.
    let reach = if own.goes.length() < 2.0 * SWINGS_MPS {
        own.half.x
    } else {
        own.reach(right_of(here.way))
    };
    let spare = (here.half - reach - tuning.side_gap_m).max(0.0);
    // To the right of where it is now, as all that follows.
    let edges = (-spare - here.right, spare - here.right);
    let (mut least, mut most) = edges;
    let mut close = Close::default();
    let mut blocks = [None::<Blocks>; MINDS];
    let mut count = 0;
    for other in bodies {
        if other.at.length()
            > 10.0 + 2.0 * (other.half.x + other.half.y) + soon * (speed + other.goes.length())
        {
            continue;
        }
        let Some(there) = line.nearest(other.at) else {
            continue;
        };
        let across = right_of(there.way);
        let ahead = there.along - here.along;
        let right = there.right - here.right;
        let long = own.reach(here.way) + other.reach(there.way);
        let beside = reach + other.reach(across);
        let needs = beside + tuning.side_gap_m;
        let (mut goes, drifts) = (other.goes.dot(there.way), other.goes.dot(across));
        // One that he does not hang back from he keeps up with, also while it goes aside.
        if other.steady && goes > drifts.abs() {
            goes = other.goes.length();
        }
        // One that stands is missed by whoever only goes on the way that its nose points.
        let points = right_of(own.ahead);
        let stands = goes.abs() < tuning.stuck_mps;
        let clears = other.at.dot(points).abs() - other.reach(points) - own.half.x;
        let misses = |by: f32| stands && clears > by * tuning.side_gap_m;
        if ahead.abs() < long {
            // Beside it: not across its line, and whoever is behind gives way, the more the further he
            // has to drop back.
            if right > 0.0 {
                most = most.min(right - needs);
            } else {
                least = least.max(right + needs);
            }
            let nears = (sways - drifts) * right.signum();
            let left = right.abs() - beside;
            if stands && clears > 0.0 && !misses(0.5) {
                close.nose_first = true;
            }
            // Beside a mate that does the same he does not hang back.
            let on = if other.steady { MATES_MPS } else { 0.0 };
            // As long as it takes him to drop back from one that goes along with him.
            let drops_s = if goes > drifts.abs() {
                (2.0 * (long - ahead) / driver.brakes_with()).sqrt() + FEET_S
            } else {
                tuning.look_s
            };
            if ahead > 0.0 && left - nears.max(0.0) * drops_s < 0.25 * tuning.side_gap_m {
                let slowly = if misses(0.2) { SWINGS_MPS } else { 0.0 };
                let speed = driver
                    .safe_behind(ahead - long, 0.0, goes + on, other.steady)
                    .max(slowly);
                if stands && speed == 0.0 && wish.speed > GOES_ON * tuning.stuck_mps {
                    (close.holds, close.round) = (true, true);
                }
                wish.speed = wish.speed.min(speed);
            }
            continue;
        }
        let gap = ahead - long;
        if gap < 0.0 {
            continue;
        }
        if drifts.abs() > CROSSES_MPS.max(2.0 * goes.abs()) {
            // In front of it only where he is past before it comes.
            let nears = -right * drifts.signum();
            let [from_s, over_s] = [-needs, needs].map(|by| (nears + by) / drifts.abs());
            let through_s = (gap + 2.0 * long) / driver.speed.max(1.0);
            if (0.0..CROSSES_WITHIN_S).contains(&over_s) && through_s + LETS_PASS_S > from_s {
                wish.speed = wish.speed.min(driver.lets_pass(gap, over_s));
            }
            continue;
        }
        let closes = speed - goes;
        let meets_s = if closes > 0.1 {
            gap / closes
        } else {
            f32::INFINITY
        };
        let leaves_s = if closes > 0.1 {
            (ahead + long) / closes
        } else {
            f32::INFINITY
        };
        let [a, b] = [meets_s.min(soon), leaves_s.min(soon)].map(|t| right + drifts * t);
        let found = Blocks {
            meets_s,
            from: a.min(b) - needs,
            to: a.max(b) + needs,
            gap,
            goes,
            beside,
            right,
            misses: misses(0.5),
            steady: other.steady,
        };
        if count < MINDS {
            blocks[count] = Some(found);
            count += 1;
        } else if let Some(last) = blocks
            .iter_mut()
            .flatten()
            .max_by(|a, b| a.meets_s.total_cmp(&b.meets_s))
            .filter(|last| last.meets_s > meets_s)
        {
            *last = found;
        }
    }
    let wanted = wish.right - here.right;
    if least > most {
        // No room between what is beside it, or beside that: in the middle of it, but on the way.
        let middle = within(0.5 * (least + most), edges.0, edges.1);
        (least, most) = (middle, middle);
    }
    let soonest = || blocks.iter().flatten().filter(|b| b.meets_s < soon);
    // How far aside of one it still has to go, and how long that takes.
    let aside = |b: &Blocks, takes: f32| {
        let off = if takes > b.right { b.right } else { -b.right };
        let aside = (off + b.beside).max(0.0);
        aside + 0.5 * tuning.side_gap_m.min(aside)
    };
    let takes_s = |aside: f32| {
        let with = driver.goes_aside_with().min(driver.holds());
        let swings = (aside / with.max(0.1)).sqrt();
        2.0 * (swings + driver.leans_s()) + swings.min(tuning.look_s)
    };
    // Past everything on one side or the other: the nearest to where it wants to be and to where it is,
    // and not across what it meets before it is over.
    let mut takes = within(wanted, least, most);
    let mut clear = false;
    let mut least_cost = f32::INFINITY;
    let sides = soonest().flat_map(|b| [b.from, b.to]);
    for right in [takes].into_iter().chain(sides) {
        if right < least - 0.01 || right > most + 0.01 {
            continue;
        }
        if soonest().any(|b| right > b.from + 1e-3 && right < b.to - 1e-3) {
            continue;
        }
        let cost = (right - wanted).abs() + right.abs();
        if cost < least_cost {
            (takes, least_cost, clear) = (right, cost, true);
        }
    }
    let (wished, mut swings_out) = (wish.speed, false);
    for b in blocks.iter().flatten() {
        let aside = aside(b, takes);
        let passes = clear && b.meets_s < soon;
        if aside <= 0.0 || passes && takes_s(aside) < b.meets_s {
            continue;
        }
        // His feet are late.
        let lags = if b.steady { b.goes } else { 0.0 };
        let gap = b.gap - (driver.speed - lags).max(0.0) * FEET_S;
        let mut speed = if b.goes < -COMES_MPS && b.from < edges.0 && b.to > edges.1 {
            driver.stands_before(gap, -b.goes)
        } else {
            // A mate slows down as the quarry does.
            let goes = if b.steady { b.goes.min(slows) } else { b.goes };
            driver.safe_behind(gap, tuning.side_gap_m, goes, b.steady)
        };
        if passes {
            swings_out |= speed < SWINGS_MPS && !b.misses;
            if b.misses {
                speed = speed.max(SWINGS_MPS);
            }
        }
        if speed < wish.speed {
            wish.speed = speed;
            let stands = b.goes.abs() < tuning.stuck_mps && speed < tuning.stuck_mps;
            if stands && wished > GOES_ON * tuning.stuck_mps {
                (close.holds, close.round) = (true, passes);
            }
        }
    }
    if (takes - wanted).abs() > 0.01 {
        wish.keeps = false;
    }
    // Aside at a slant, not across the way; but round what it stands close behind as hard as it can.
    let looks = driver.looks_m();
    wish.right = here.right
        + if swings_out {
            looks * takes.signum()
        } else {
            // Fast, it holds less of a slant than it can steer.
            let most = driver.slants.unwrap_or_else(|| {
                let fast = (driver.speed * driver.speed).max(0.1);
                SLANTS.min(0.5 * driver.goes_aside_with() * looks / fast)
            });
            within(takes, -most * looks, most * looks)
        };
    close
}

/// Notices that it does not get away, and backs out with the wheels the other way.
fn backs_out(
    driver: &Driver<'_>,
    state: &mut PursuitState,
    input: &mut VehicleInput,
    wants: f32,
    close: Close,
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
    let goes_on = wants > GOES_ON * tuning.stuck_mps && input.throttle > 0.0;
    if (goes_on || close.holds) && driver.speed.abs() < tuning.stuck_mps {
        // Slowly on ice, but it gets away.
        if driver.speed > state.best_mps + GETS_FASTER * tuning.stuck_mps {
            state.best_mps = driver.speed;
            state.slow_s = 0.0;
        } else if in_gear {
            state.slow_s = (state.slow_s + dt).min(tuning.stuck_s);
        }
    } else {
        state.slow_s = 0.0;
        state.best_mps = 0.0;
        state.stuck = false;
    }
    if state.slow_s >= tuning.stuck_s {
        state.stuck = true;
        // Where there is no way round, that would not help.
        if backs && (!close.holds || close.round) && tuning.back_out_s > 0.0 && !blocked() {
            state.backs_s = tuning.back_out_s;
            state.slow_s = 0.0;
        }
    }
}
