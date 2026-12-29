//! Several chasers hold a vehicle between them, or one spins it (VEH-29).

use euc_math::Vec2;

use super::{
    flat, gets_ahead, is_finite, right_of, unit, within, Body, BoxSlot, Driver, Line, Place,
    PursuitGoal, PursuitState, Seen, Touch, Wish, PASSES_WIDE,
};

/// Within this of where it touches the quarry a chaser is in its place, in metres.
const NEAR_M: f32 = 3.0;
/// How far off the quarry it comes up: before and behind it, and beside it.
const WAITS_M: f32 = 1.8;
const WAITS_BESIDE_M: f32 = 2.0;
/// Further behind the quarry than this it drives to where that will be so much later, not along its line.
const FAR_M: f32 = 9.0;
const LEADS_S: f32 = 0.9;
/// So near to its tail and its nose it brakes, in metres.
const LEANS_M: f32 = 0.3;
/// One that is to be in front of the quarry is beside it, not before it, this far from the middle of its
/// line and so much short of its place, in metres: there it would be wedged between the quarry and a mate.
const MISSES_M: f32 = 1.25;
const SHORT_M: f32 = 0.5;
/// The sharpest bend of the quarry's that it steers with, one over its radius in metres.
const BENDS: f32 = 0.1;
/// The bend of one slower than this is not told from its turn on the spot.
const SLOW_MPS: f32 = 3.0;
/// How much of the ramming speed it comes in with from the side.
const COMES_WITH: f32 = 0.8;
/// A new share-out has to save so much of the way in all.
const SAVES_M: f32 = 2.0;
/// How far the nose of one that spins it reaches past the tail, and how near to that it begins.
const OVERLAPS_M: f32 = 0.6;
const BEGINS_M: f32 = 0.4;
/// How far beside the quarry it comes up for that, and from how far it pushes.
const SPINS_FROM_M: f32 = 0.5;
const SPINS_WITHIN_M: f32 = 1.5;
/// How long one push lasts, and how far across it aims.
const PUSHES_S: f32 = 2.5;
const PUSHES_M: f32 = 6.0;
/// In the order in which they are given to too few chasers.
const SLOTS: [BoxSlot; 4] = [
    BoxSlot::Ahead,
    BoxSlot::Left,
    BoxSlot::Right,
    BoxSlot::Behind,
];

/// Gives the four chasers that are nearest to the quarry a place each round it, and the rest none, so
/// that they have the shortest way to go in all. `out` has a place for each chaser and holds the last
/// share-out, which stays unless another saves more than 2 m. Fewer than four are to go ahead of it,
/// to its left and to its right, in that order.
pub fn box_slots(quarry: &Body, chasers: &[Body], out: &mut [Option<BoxSlot>]) {
    let count = chasers.len().min(out.len());
    let (out, rest) = out.split_at_mut(count);
    rest.fill(None);
    let from = quarry.motion.position;
    let Some(seen) = Seen::new(quarry, from) else {
        out.fill(None);
        return;
    };
    // How far a chaser has to each place.
    let far = |chaser: &Body| {
        let at =
            is_finite(&chaser.motion).then(|| flat(chaser.motion.position.relative_to(from)))?;
        let half = Vec2::new(chaser.half_extents_m[0], chaser.half_extents_m[2]);
        let all = SLOTS.map(|slot| {
            let (along, right) = place(slot, half + seen.half);
            let to = seen.ahead * along + right_of(seen.ahead) * right;
            (at - to).length()
        });
        all.iter()
            .all(|far| far.is_finite())
            .then_some((at.length(), all))
    };
    // The four nearest.
    let mut nearest = [None::<(usize, f32, [f32; 4])>; 4];
    for (k, chaser) in chasers[..count].iter().enumerate() {
        let mut found = far(chaser).map(|(off, all)| (k, off, all));
        for place in &mut nearest {
            if found.is_some_and(|(_, off, _)| place.is_none_or(|(_, other, _)| off < other)) {
                std::mem::swap(place, &mut found);
            }
        }
    }
    let filled = nearest.iter().flatten().count();
    let slots = &SLOTS[..filled];
    // Every order of them.
    let mut best = (f32::INFINITY, [None::<usize>; 4]);
    for order in 0..256usize {
        let mut taken = 0u8;
        let (mut sum, mut who) = (0.0, [None; 4]);
        for (k, who) in who.iter_mut().enumerate().take(filled) {
            let of = (order >> (2 * k)) & 3;
            let Some((chaser, _, all)) = nearest[of].filter(|_| taken & (1 << of) == 0) else {
                sum = f32::INFINITY;
                break;
            };
            taken |= 1 << of;
            *who = Some(chaser);
            sum += all[k];
        }
        if sum < best.0 {
            best = (sum, who);
        }
    }
    // What they had, if it is whole.
    let had = slots.iter().enumerate().try_fold(0.0, |sum, (k, slot)| {
        let mut holders = (0..count).filter(|k| out[*k] == Some(*slot));
        let holder = holders.next().filter(|_| holders.next().is_none())?;
        Some(sum + far(&chasers[holder])?.1[k])
    });
    let whole = out.iter().flatten().count() == filled;
    if had.is_some_and(|had| whole && had <= best.0 + SAVES_M) {
        return;
    }
    out.fill(None);
    for (slot, who) in slots.iter().zip(best.1) {
        if let Some(who) = who {
            out[who] = Some(*slot);
        }
    }
}

/// How far ahead of the quarry's middle and to the right of it a chaser's is that touches it there.
/// `both` is half the width and half the length of the two together.
fn place(slot: BoxSlot, both: Vec2) -> (f32, f32) {
    match slot {
        BoxSlot::Ahead => (both.y, 0.0),
        BoxSlot::Behind => (-both.y, 0.0),
        BoxSlot::Left => (0.0, -both.x),
        BoxSlot::Right => (0.0, both.x),
    }
}

/// The place on a line that a slot is, whose sides go by the quarry's nose: that points against the
/// line where it backs or goes against the way.
fn along_the_line(slot: BoxSlot, quarry: &Seen, way: Vec2) -> BoxSlot {
    if quarry.ahead.dot(way) >= 0.0 {
        return slot;
    }
    match slot {
        BoxSlot::Ahead => BoxSlot::Behind,
        BoxSlot::Behind => BoxSlot::Ahead,
        BoxSlot::Left => BoxSlot::Right,
        BoxSlot::Right => BoxSlot::Left,
    }
}

/// What a chaser wants with those goals that may not touch the quarry: to pass it, as far as its place.
/// `None` where it is to follow.
pub(super) fn keeps_by(
    driver: &Driver<'_>,
    quarry: &Seen,
    line: &Line<'_>,
    here: &Place,
    goal: PursuitGoal,
    others: impl Iterator<Item = Seen>,
    passes: &mut i8,
) -> Option<Wish> {
    let there = line.nearest(quarry.at)?;
    let slot = match goal {
        PursuitGoal::Box(slot) => Some(along_the_line(slot, quarry, there.way)),
        _ => None,
    };
    let side = match slot {
        Some(BoxSlot::Left) => -1,
        Some(BoxSlot::Right) => 1,
        Some(BoxSlot::Behind) if !driver.two_wheeler => {
            *passes = 0;
            return None;
        }
        _ => 0,
    };
    if side != 0 {
        *passes = side;
    }
    let mut wish = gets_ahead(driver, quarry, line, here, others, passes)?;
    if side != 0 && *passes == -side {
        // There is no room on its own.
        return None;
    }
    if slot == Some(BoxSlot::Ahead) && !driver.two_wheeler {
        return Some(wish);
    }
    let ahead = here.along - there.along;
    let goes = quarry.goes.dot(there.way);
    wish.speed = wish.speed.min(driver.closes(-ahead, goes));
    Some(wish)
}

/// What a chaser wants that boxes the quarry in or stops it, and whether it is to touch it now.
/// `None` where it is to fall in behind.
#[allow(clippy::too_many_arguments)]
pub(super) fn closes_in(
    driver: &Driver<'_>,
    quarry: &Seen,
    line: &Line<'_>,
    here: &Place,
    goal: PursuitGoal,
    neighbours: impl Iterator<Item = Seen>,
    state: &mut PursuitState,
    push: (f32, f32),
) -> Option<(Wish, Touch)> {
    let tuning = &driver.tuning;
    let there = line.nearest(quarry.at)?;
    let across = right_of(there.way);
    let both = |other: &Seen| {
        Vec2::new(
            other.reach(across) + quarry.reach(across),
            other.reach(there.way) + quarry.reach(there.way),
        )
    };
    let own = both(&driver.own);
    let goes = quarry.goes.dot(there.way);
    let ahead = here.along - there.along;
    let right = here.right - there.right;
    let ram = tuning.most_ram_mps;
    let nearer = if right < 0.0 {
        BoxSlot::Left
    } else {
        BoxSlot::Right
    };
    let slot = match goal {
        PursuitGoal::Box(slot) => along_the_line(slot, quarry, there.way),
        _ => nearer,
    };
    // Sideways it comes at the quarry no faster than it may ram it. How near, and how hard it holds back:
    let (beside_m, along_m, hard) = if goal == PursuitGoal::Stop {
        (3.0, 3.0, 3.0)
    } else {
        (5.0, 1.0, 1.0)
    };
    let nears = (driver.own.goes - quarry.goes).dot(across) * -right.signum();
    let looks_s = driver.looks_m() / driver.speed.max(1.0);
    let gap = right.abs() - own.x;
    let hurries = ahead.abs() < own.y + along_m && gap < beside_m && gap > -1.0;
    let least = right.abs() - hard * (COMES_WITH * ram - nears) * looks_s;
    let wish = |to: f32, speed: f32| Wish {
        right: there.right
            + if hurries && to * right.signum() < least {
                least * right.signum()
            } else {
                to
            },
        speed,
        keeps: false,
    };
    let side = if slot == BoxSlot::Left { -1.0 } else { 1.0 };
    if matches!(slot, BoxSlot::Left | BoxSlot::Right) {
        let room = there.half - side * there.right - quarry.reach(across);
        if room < 2.0 * (driver.own.half.x + tuning.side_gap_m) {
            return None;
        }
    }
    if goal == PursuitGoal::Stop {
        return Some(spins(
            driver,
            state,
            (ahead, right),
            own,
            goes,
            side,
            push,
            wish,
        ));
    }
    let (to_along, to_right) = place(slot, own);
    let off = Vec2::new(ahead - to_along, right - to_right).length();
    let beside = slot == BoxSlot::Ahead && right.abs() > MISSES_M && ahead < to_along - SHORT_M;
    let closed = off < NEAR_M && !beside;
    if closed {
        let wish = match slot {
            // It brakes in front of it, gently until they touch.
            BoxSlot::Ahead => {
                let gap = ahead - to_along;
                if gap < LEANS_M {
                    return Some((wish(0.0, 0.0), Touch::Brakes));
                }
                wish(0.0, goes - 0.5 * ram)
            }
            BoxSlot::Behind => wish(0.0, driver.closes(to_along - LEANS_M - ahead, goes)),
            _ => {
                let presses = (0.3 * ram * tuning.look_s).min(0.5);
                wish(
                    to_right - side * presses,
                    driver.closes(to_along - ahead, goes),
                )
            }
        };
        return Some((wish, Touch::Pushes));
    }
    let wish = match slot {
        BoxSlot::Ahead if ahead < to_along && there.half == f32::INFINITY => {
            // Past those beside the quarry.
            if state.side == 0 {
                state.side = if right < 0.0 { -1 } else { 1 };
            }
            let off = own.x + 2.0 * driver.own.half.x + PASSES_WIDE * tuning.side_gap_m;
            let off = f32::from(state.side) * off;
            wish(off, driver.closes(to_along + 2.0 * WAITS_M - ahead, goes))
        }
        BoxSlot::Ahead if ahead < to_along => {
            return gets_ahead(driver, quarry, line, here, neighbours, &mut state.side)
                .map(|wish| (wish, Touch::Not));
        }
        BoxSlot::Ahead => {
            state.side = 0;
            wish(0.0, driver.closes(to_along + WAITS_M - ahead, goes))
        }
        BoxSlot::Behind => wish(0.0, driver.closes(to_along - WAITS_M - ahead, goes)),
        _ => wish(
            to_right + side * WAITS_BESIDE_M,
            driver.closes(to_along - ahead, goes),
        ),
    };
    Some((wish, Touch::Not))
}

/// How far aside the quarry's bend takes it, to the right of the straight line that the places round it
/// go by, by the time that a chaser is where it looks. One in front of it goes round with it, and so
/// does one that comes up beside it, until it leans on it: then it presses straight.
pub(super) fn bends(
    driver: &Driver<'_>,
    quarry: &Seen,
    yaws: f32,
    slot: BoxSlot,
    touches: bool,
) -> f32 {
    let with = match slot {
        BoxSlot::Ahead => true,
        BoxSlot::Left | BoxSlot::Right => !touches,
        BoxSlot::Behind => false,
    };
    if !with {
        return 0.0;
    }
    let looks = driver.looks_m();
    let turns = within(yaws / quarry.goes.length().max(SLOW_MPS), -BENDS, BENDS);
    0.5 * turns * looks * looks
}

/// The steepest that it goes aside at for one goal or the other.
pub(super) fn slants(goal: PursuitGoal) -> f32 {
    if goal == PursuitGoal::Stop {
        0.2
    } else {
        0.15
    }
}

/// Where one that is still far behind the quarry drives to: straight there, not along its line, that
/// swings with every turn of the quarry's.
pub(super) fn from_afar(driver: &Driver<'_>, quarry: &Seen, goal: PursuitGoal) -> Option<Vec2> {
    let way = unit(quarry.goes).filter(|_| quarry.goes.length() > 1.0)?;
    let across = right_of(way);
    let long = driver.own.reach(way) + quarry.reach(way);
    let ahead = -quarry.at.dot(way);
    if ahead > -long - FAR_M {
        return None;
    }
    let beside = driver.own.half.x + quarry.reach(across) + WAITS_BESIDE_M;
    let nearer = -quarry.at.dot(across).signum();
    let right = match goal {
        PursuitGoal::Box(slot) => match along_the_line(slot, quarry, way) {
            BoxSlot::Behind => 0.0,
            BoxSlot::Left => -beside,
            BoxSlot::Right => beside,
            BoxSlot::Ahead => nearer * beside * 2.0,
        },
        _ => nearer * beside,
    };
    Some(quarry.at + quarry.goes * LEADS_S + across * right - way * long)
}

/// Beside its tail, and then across it.
#[allow(clippy::too_many_arguments)]
fn spins(
    driver: &Driver<'_>,
    state: &mut PursuitState,
    (ahead, right): (f32, f32),
    both: Vec2,
    goes: f32,
    side: f32,
    (pushes_s, dt): (f32, f32),
    wish: impl Fn(f32, f32) -> Wish,
) -> (Wish, Touch) {
    let to_along = OVERLAPS_M - both.y;
    let left = side * right - both.x;
    if pushes_s > 0.0 {
        state.pushes_s = pushes_s - dt;
        return (wish(right - side * PUSHES_M, goes), Touch::Pushes);
    }
    if (ahead - to_along).abs() < BEGINS_M && left < SPINS_WITHIN_M {
        state.pushes_s = PUSHES_S;
    }
    let speed = driver.closes(to_along - ahead, goes);
    (wish(side * (both.x + SPINS_FROM_M), speed), Touch::Not)
}
