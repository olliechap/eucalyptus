//! Turning round on a way whose order was turned about (VEH-31).

use euc_math::{det, Vec2};

use super::{
    right_of, Aim, Driver, Place, PursuitState, Seen, Way, FEET_S, GETS_FASTER, MINDS, SLANTS,
};
use crate::{GearRequest, VehicleInput};

/// The cosine of its nose to the way from which on it turns round, and at which it has.
const BEGINS: f32 = -0.3;
/// The first for one that all but stands: across the way it has no room to come round as it goes on.
const ACROSS: f32 = 0.5;
const ENDS: f32 = 0.96;
/// How far from the edge of the way it stops, in metres.
const SPARES_M: f32 = 0.25;
/// And how far beyond it, where another that turns beside it leaves it no room.
const OVER_M: f32 = 0.5;
/// Across the way it needs so much more than it is long, on each side.
const ROOM_M: f32 = 0.38;
/// How much tighter it turns with its wheels at the stop than it may at speed.
const TIGHTER: f32 = 0.9;
/// And how much wider a two-wheeler does, for it leans first.
const WIDER: f32 = 1.05;
/// Slower than this it changes from ahead to back.
const STANDS_MPS: f32 = 0.3;
/// How fast a two-wheeler goes round, for how fast it could.
const LEANS: f32 = 0.6;
/// Slower than this, and about to stop, it changes to back or to ahead.
const CHANGES_MPS: f32 = 2.0;
/// Faster than this it is not held, and ought to come round.
const GOES_MPS: f32 = 1.0;
/// How far it goes at least before it changes again, if it can.
const SWINGS_M: f32 = 0.5;
/// How near another that turns it waits for, beyond both of their lengths, and how long for one that
/// stands.
const LEAVES_M: f32 = 2.0;
const WAITS_S: f32 = 2.5;
/// The first for one that cannot back, in radii of its turn: its circle and the other's are to be clear
/// of each other.
const SWEEPS: f32 = 2.5;
/// Where its nose still points against the way it does not wait beside that one, where it would be in
/// its way, but drives on from it so fast at most, until it takes itself to be shut in, and turns there.
const DRIVES_ON: f32 = -0.9;
const DRIVES_ON_MPS: f32 = 3.0;
/// Slower than this it does not drive on.
const CREEPS_MPS: f32 = 0.3;
/// How long the brakes take when it is to stand.
const ENDS_S: f32 = 0.05;
/// How long its feet and its brakes take.
const LATE_S: f32 = 0.2;
/// How much further round it gets at least in so long, or something shuts it in: 1 is a right angle.
const GAINS: f32 = 0.03;
const SHUT_IN_S: f32 = 5.0;
/// From how far to how far along its turn it looks.
const STEP_M: f32 = 0.4;

/// A turn on the spot: round to the right (1) or to the left (-1), ahead or back.
struct Turn<'a> {
    driver: &'a Driver<'a>,
    way: Way,
    round: f32,
    radius: f32,
    /// The middle of the wheels that do not steer, behind its own.
    base_m: f32,
    half: f32,
    /// What else is near.
    others: [Option<Seen>; MINDS],
}

impl Turn<'_> {
    /// It, after so much of the turn, that goes ahead (1) or back (-1), or straight on.
    fn after(&self, goes: f32, straight: bool, by_m: f32) -> Seen {
        let own = self.driver.own;
        if straight {
            return Seen {
                at: own.ahead * (goes * by_m),
                ..own
            };
        }
        let base = own.ahead * -self.base_m;
        let centre = base + right_of(own.ahead) * (self.round * goes * self.radius);
        let by = self.round * by_m / self.radius;
        let (sin, cos) = (det::sin(by), det::cos(by));
        let turned = |v: Vec2| v * cos + right_of(v) * sin;
        Seen {
            at: centre - turned(centre),
            ahead: turned(own.ahead),
            ..own
        }
    }

    /// How far off the middle of the way its corners are, in the order of [`corners`].
    fn off(&self, at: &Seen) -> [f32; 4] {
        corners(at).map(|corner| self.way.nearest(corner).map_or(0.0, |p| p.right.abs()))
    }

    /// Whether it is on something else by then that it is clear of now.
    fn meets(&self, at: &Seen, by_m: f32) -> bool {
        let after_s = by_m / self.driver.speed.abs().max(CHANGES_MPS);
        self.others.iter().flatten().any(|other| {
            let then = Seen {
                at: other.at + other.goes * after_s,
                ..*other
            };
            let nears =
                |by_m: f32| touches(at, &then, by_m) && !touches(&self.driver.own, other, by_m);
            [SPARES_M, 0.4 * SPARES_M, 0.16 * SPARES_M]
                .into_iter()
                .any(nears)
        })
    }

    /// How far it can go on so before a corner is off the way or it is round, up to `most`.
    fn free(&self, goes: f32, straight: bool, most: f32) -> f32 {
        let now = self.off(&self.driver.own);
        let on = |by_m: f32| {
            let then = self.after(goes, straight, by_m);
            let stays = |(off, now): (f32, f32)| off <= now.max(self.half);
            self.off(&then).into_iter().zip(now).all(stays) && !self.meets(&then, by_m)
        };
        let (mut free, mut step) = (0.0, STEP_M);
        while free < most && step > 0.02 {
            if on(free + step) {
                free += step;
            } else {
                step *= 0.5;
            }
        }
        free
    }

    /// The same, and how fast it may go on so.
    fn going(&self, goes: f32, straight: bool) -> (f32, f32) {
        let (speed, brakes) = (
            (goes * self.driver.speed).max(0.0),
            self.driver.brakes_with(),
        );
        let looks = speed * speed / (2.0 * brakes) + speed * FEET_S + 1.5;
        let free = self.free(goes, straight, looks);
        let slows = (free - speed * LATE_S).max(0.0);
        (free, (2.0 * brakes * slows).sqrt())
    }

    /// How fast it goes ahead by what is there alone, wherever the way ends, and how hard it brakes
    /// for it.
    fn before(&self, straight: bool) -> (f32, f32) {
        let turn = Turn {
            half: f32::INFINITY,
            ..*self
        };
        let (free, most) = turn.going(1.0, straight);
        let speed = self.driver.speed.max(0.0);
        let needs = 0.5 * speed * speed / free.max(0.01);
        let brake = if needs > 0.5 * self.driver.brakes_with() {
            (needs / self.driver.brakes).min(1.0)
        } else {
            0.0
        };
        (most, brake)
    }
}

/// Whether two boxes are nearer to each other than this.
fn touches(a: &Seen, b: &Seen, by_m: f32) -> bool {
    let by = b.at - a.at;
    [a.ahead, right_of(a.ahead), b.ahead, right_of(b.ahead)]
        .into_iter()
        .all(|way| by.dot(way).abs() < a.reach(way) + b.reach(way) + by_m)
}

fn corners(of: &Seen) -> [Vec2; 4] {
    let (along, across) = (of.ahead * of.half.y, right_of(of.ahead) * of.half.x);
    [
        of.at + along + across,
        of.at + along - across,
        of.at - along + across,
        of.at - along - across,
    ]
}

/// Brakes at least so hard, and straight where that takes all that it has.
fn stands_before(input: &mut VehicleInput, brake: f32) {
    if brake > input.brake {
        (input.brake, input.throttle) = (brake, 0.0);
    }
    if brake >= 1.0 {
        input.steer = 0.0;
    }
}

/// What a chaser does whose nose points against its way: it slows down beside the edge, and comes round
/// ahead and back by turns. `None` where it has come round or needs not.
pub(super) fn comes_round(
    driver: &Driver<'_>,
    way: &Way,
    here: &Place,
    bodies: impl Iterator<Item = Seen>,
    state: &mut PursuitState,
    dt: f32,
) -> Option<VehicleInput> {
    let (own, tuning, chaser) = (&driver.own, &driver.tuning, driver.chaser);
    let along = own.ahead.dot(here.way);
    let begins = if driver.speed.abs() < CHANGES_MPS {
        ACROSS
    } else {
        BEGINS
    };
    if along > if state.turns == 0 { begins } else { ENDS } {
        state.does_not_turn();
        return None;
    }
    let gearbox = chaser.desc.gearbox.as_ref();
    let backs = !driver.two_wheeler && gearbox.is_some_and(|gearbox| gearbox.reverse_ratio > 0.0);
    // The shorter way round, or to the side that has more room.
    let points = right_of(own.ahead).dot(here.way);
    let side = if points.abs() > 0.3 {
        points
    } else if state.turns != 0 {
        f32::from(state.turns)
    } else {
        here.right
    };
    let round = if side < 0.0 { -1.0 } else { 1.0 };
    let mut others = [None; MINDS];
    // One that cannot back needs to see those that its circle may meet.
    let sees_m = 3.0 + if backs { 0.0 } else { 2.0 * driver.tightest_m };
    let near = bodies.filter(|other| {
        let far = own.half.y + other.half.y + own.half.x + other.half.x;
        other.at.length() < far + 0.5 * other.goes.length() + sees_m
    });
    for (place, other) in others.iter_mut().zip(near) {
        *place = Some(other);
    }
    (state.backs_s, state.best_mps) = (0.0, 0.0);
    // Its nose from against the way (-1) over across it (0) to along it (1).
    let turned = along / (along.abs() + points.abs()).max(1e-3);
    if state.turned_s == 0.0 || turned > state.turned + GAINS {
        (state.turned, state.turned_s, state.stuck) = (turned, 0.0, false);
    }
    state.turned_s = (state.turned_s + dt).min(SHUT_IN_S);
    state.stuck = state.turned_s >= SHUT_IN_S;
    // To look up where its corners are is what costs.
    let looks = driver.looks_m();
    let way = way.around(
        here.along,
        (4.0 * driver.tightest_m + 2.0 * own.half.y).max(looks),
    );
    let here = way.nearest(Vec2::ZERO)?;
    let turn = Turn {
        others,
        driver,
        way,
        round,
        radius: driver.tightest_m * if driver.two_wheeler { WIDER } else { TIGHTER },
        base_m: driver.base_m(),
        // One for which the way is too narrow leaves it by no more than it must.
        half: (here.half + if state.turns_wide { OVER_M } else { -SPARES_M })
            .max(own.half.length() + ROOM_M),
    };
    let speed = driver.speed;
    // A rider has it lie over in no time only where he goes slowly.
    let slow = (driver.holds() * turn.radius).sqrt() * if driver.two_wheeler { LEANS } else { 1.0 };
    if speed > 1.3 * slow {
        // Too fast for it, or no longer at it.
        state.does_not_turn();
    }
    if state.turns == 0 {
        let whole = std::f32::consts::PI * turn.radius;
        let fits = backs || turn.free(1.0, false, whole) >= whole;
        let outside = round * (here.half - own.half.x - tuning.side_gap_m).max(0.0);
        let at_the_edge = (here.right - outside).abs() < 0.3;
        if speed > slow || !fits && !at_the_edge {
            // On as it goes, to the edge that it turns away from.
            let to = turn.way.place(here.along - looks)?;
            let (most, brake) = turn.before(true);
            let right = here.right + (outside - here.right).clamp(-SLANTS * looks, SLANTS * looks);
            let aim = Aim {
                point: to.middle + right_of(to.way) * right,
                speed: most.min(0.9 * slow),
                turns: 0.0,
            };
            let mut input = driver.drives(aim).0;
            stands_before(&mut input, brake);
            return Some(input);
        }
        // Two that turn beside each other end nose to nose: whoever is further on goes first.
        // One that cannot back needs its whole circle free of the other's. As it waits it falls behind
        // that one, and still waits. What stands it sees on its own circle.
        let waits = others.iter().flatten().any(|other| {
            let sweeps = !backs && other.goes.length() > STANDS_MPS;
            let leaves = if sweeps {
                SWEEPS * turn.radius
            } else {
                LEAVES_M
            };
            (other.at.dot(here.way) > 0.0 || sweeps && state.waits)
                && other.ahead.dot(here.way) < ENDS
                && other.at.length() < own.half.length() + other.half.length() + leaves
        });
        state.waits = waits && !backs;
        // Not off the beginning of the way.
        let room = here.along > looks + 4.0 * own.half.y;
        if waits && room && along < DRIVES_ON && state.turned_s < SHUT_IN_S {
            let most = turn.going(1.0, true).1;
            if most > CREEPS_MPS {
                let to = turn.way.place(here.along - looks)?;
                let aim = Aim {
                    point: to.middle + right_of(to.way) * here.right,
                    speed: most.min(DRIVES_ON_MPS),
                    turns: 0.0,
                };
                return Some(driver.drives(aim).0);
            }
        }
        if waits && state.turned_s < WAITS_S {
            return Some(VehicleInput {
                brake: 1.0,
                gear_request: driver.shifts(),
                ..VehicleInput::default()
            });
        }
        // What it waited does not count.
        (state.turns, state.turned_s) = (round as i8, 0.0);
    }
    // Two that stand across the way nose to nose have no room to swing: over the edge there is some.
    let beside =
        |other: &&Seen| other.at.length() < own.half.length() + other.half.length() + LEAVES_M;
    let mut beside = others.iter().flatten().filter(beside);
    state.turns_wide |= state.turned_s >= WAITS_S
        && beside
            .clone()
            .any(|other| other.ahead.dot(here.way).abs() < ENDS);
    let mut goes = if state.turns_back { -1.0 } else { 1.0 };
    // It has gone straight until there is room to turn.
    state.turns_not &= turn.free(goes, false, SWINGS_M) < SWINGS_M;
    let (free, mut wants) = turn.going(goes, state.turns_not);
    let mut brake = 0.0;
    if !backs {
        // It has no other way than on, and leaves the way sooner than that it rides into something.
        let most;
        (most, brake) = turn.before(false);
        wants = wants.max(0.5 * slow).min(most);
    }
    wants = wants.min(slow);
    // Something may hold it that it does not see.
    let in_gear = !chaser.shifting && (chaser.gear < 0) == state.turns_back;
    if in_gear && wants > 0.0 && speed.abs() < GETS_FASTER * tuning.stuck_mps {
        state.slow_s += dt;
    } else {
        state.slow_s = 0.0;
    }
    let mut on = goes * speed;
    let ends =
        on < CHANGES_MPS && free <= on.max(0.0) * (0.5 * on / driver.brakes_with() + ENDS_S) + 0.02;
    // Both drive and it comes no further round: they turn against each other, flank to flank.
    let leans = goes > 0.0
        && on > GOES_MPS
        && state.turned_s > WAITS_S
        && beside.any(|other| other.goes.length() > GOES_MPS);
    if backs && (ends || leans || state.slow_s > tuning.stuck_s) {
        state.turns_back = !state.turns_back;
        state.slow_s = 0.0;
        goes = -goes;
        on = -on;
        // Beside the edge its tail or its nose has no room to swing: it goes straight first.
        state.turns_not = turn.free(goes, false, SWINGS_M) < 0.5 * SWINGS_M
            && turn.free(goes, true, SWINGS_M) >= SWINGS_M;
        wants = turn.going(goes, state.turns_not).1.min(slow);
    }
    // Its wheels point the other way as soon as it stands.
    let steers = if on < -STANDS_MPS { -goes } else { goes };
    let mut input = VehicleInput {
        steer: if state.turns_not {
            0.0
        } else {
            driver.steers(2.0 * steers * round / turn.radius)
        },
        gear_request: if goes > 0.0 {
            driver.shifts()
        } else if chaser.gear >= 0 && !chaser.shifting {
            GearRequest::Set(-1)
        } else {
            GearRequest::None
        },
        ..VehicleInput::default()
    };
    if on < -0.05 || (chaser.gear < 0) != (goes < 0.0) {
        // So hard that it stands where the way ends.
        input.brake = if on < -STANDS_MPS {
            let left = turn.free(-goes, false, 1.5) + ENDS_S * on;
            (0.5 * on * on / left.max(0.01) / driver.brakes).min(1.0)
        } else {
            1.0
        };
    } else if goes > 0.0 {
        driver.feet(wants, &mut input);
        stands_before(&mut input, brake);
    } else {
        let more = (wants - on) / FEET_S;
        if more > 0.0 {
            input.throttle = (more / driver.pulls).min(1.0);
        } else {
            input.brake = (-more / driver.brakes).min(1.0);
        }
    }
    Some(input.sanitised())
}
