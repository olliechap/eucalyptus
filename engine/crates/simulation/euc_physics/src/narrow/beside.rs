//! Seams between separate colliders (PHYS-09d). A contact is found knowing two shapes and nothing of what
//! lies beside either. Where one of them is ground, the next piece of ground may be another collider, laid
//! flush with it, and then a body that slides from one to the other is stopped by the side of the second,
//! which nothing can touch.
//!
//! [`weigh`] does to such a contact what `narrow/midphase.rs` does to those of one shape's parts. One that
//! pushes along or into a piece of ground that meets it where it pushes from is needless when another piece's
//! contact, which does not, already keeps what it touches clear of the body. So a wall, a step and a lip are
//! still felt: no push off the ground beside them clears them. Where a corner has come down on the seam
//! itself, and both pieces push it sideways, each is taken again out of a face of its own.
//!
//! A push put in place of a deep contact has to clear what that contact touched. And a deep contact is never
//! just dropped: it pushes as the one that clears it does, or as the last does where that goes for another
//! ([`last_of`]).
//!
//! A body that rests on pieces a little higher and lower than each other leans, and its contacts with it. They
//! are its feet, so none is dropped for one that pushes nearly the same way ([`LEAN`]): it is set upright.
//!
//! A mesh or a height field has a rim, and does not know what lies past it. A contact there is taken again
//! from its triangle alone ([`at_rim`]), and a deep one over the rim to the next tile ([`over_rim`]).

use euc_math::Vec3;

use super::midphase::{contacts, nearest, Patch, Shape};
use super::sat::push_along;
use super::shape::{Convex, Core};
use super::tree::Bounds;
use super::vec::{Frame, V};
use super::{Placement, Scratch};

/// Pieces of ground nearer than this, in metres, meet.
const TOUCH: f64 = 1e-3;
/// How far out of a contact is looked, in metres.
const AHEAD: f64 = 0.1;
/// How far the nearest place of the ground beside a push may move as the push goes [`AHEAD`], in metres,
/// before the push is one to weigh.
const MOVED: f64 = 1e-6;
/// Pushes nearer than this, as unit vectors apart, are one.
const SAME_WAY: f64 = 1e-4;
/// Ground that stands this much proud of the piece beside it, in metres, is still flush. Two colliders are
/// placed in `f32`, each on its own.
const FLUSH: f64 = 5e-4;
/// Pushes nearer than this, as unit vectors apart, hold a body up alike: it stands on both. A body on pieces that
/// are a little proud of each other leans, and its contacts with it.
const LEAN: f64 = 0.02;
/// A body farther than this in a triangle, in metres, may be one that a triangle beside it pushes out by
/// less.
const DEEP: f64 = 2e-3;
/// Thirds a quarter turn is cut into again and again, for the way over a rim that pushes least: to 1e-5 of it.
const STEPS: usize = 30;
/// How far to either side of that way the body's lowest points are looked for, in quarter turns.
const ASIDE: f64 = 1e-4;

/// A shape and where it is.
#[derive(Clone, Copy)]
pub(crate) struct Placed<'a> {
    pub shape: Shape<'a>,
    pub at: Placement,
}

/// A contact between a piece of ground and a body, in the region's axes.
#[derive(Clone, Copy)]
pub(crate) struct Push<'a> {
    /// The unit direction from the ground to the body.
    pub normal: Vec3,
    /// How far apart they are along it; negative where they overlap.
    pub gap: f32,
    /// How far apart they are at the farthest of its points.
    pub reach: f32,
    /// Where it pushes from, on the ground.
    pub points: &'a [Vec3],
}

/// What weighing works in, kept so a warm one allocates nothing.
#[derive(Default)]
pub(crate) struct Memory {
    near: Vec<u32>,
    parts: Vec<u32>,
    /// The contacts of each body with each piece of ground near it that were looked for so far.
    found: Vec<Found>,
}

impl Memory {
    /// Forgets the contacts that were found, for bodies or ground that have moved.
    pub fn start(&mut self) {
        self.found.clear();
    }
}

/// Where in a [`Memory`] the contacts of one body with one piece of ground are. Every contact of the body is
/// weighed against them, so they are found once.
#[derive(Clone, Copy, Default)]
pub(crate) struct Seen {
    /// How near they were looked for, in metres; 0 before they were.
    within: f32,
    found: [u32; 2],
}

struct Found {
    normal: Vec3,
    gap: f32,
    /// Where it pushes from, on the ground.
    places: [Vec3; 4],
    /// The gap at each.
    gaps: [f32; 4],
    count: usize,
    /// What [`most_moved`] says of it.
    met: Option<f64>,
    /// What [`at_rim`] makes of it, once that is asked.
    real: Option<Option<Turned>>,
}

/// What a contact is once the ground beside it is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Weighed {
    /// As it was found.
    Kept,
    /// As it was found, but it pushes this way.
    Leaned(Vec3),
    /// Another holds the body clear of all it touches.
    Needless,
    /// The ground does hold the body there, but another way.
    Turned(Turned),
}

/// A contact in place of the one that was found.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Turned {
    pub normal: Vec3,
    points: [(Vec3, f32); 4],
    count: usize,
}

impl Turned {
    /// Where it is on the ground, and the gap there, the least first.
    pub fn points(&self) -> &[(Vec3, f32)] {
        &self.points[..self.count]
    }

    pub fn gap(&self) -> f32 {
        self.points[0].1
    }
}

/// Weighs `push`, a contact of the piece `own` of `ground` with `body`, against the other pieces. `ground`
/// is what lies near the body, and `seen` what `memory` knows of each.
pub(crate) fn weigh(
    ground: &[Placed<'_>],
    own: usize,
    body: &Placed<'_>,
    push: &Push<'_>,
    seen: &mut [Seen],
    memory: &mut Memory,
    scratch: &mut Scratch,
) -> Weighed {
    let Memory { near, parts, found } = memory;
    let mut known = Known {
        seen,
        found,
        near,
        parts,
        turns: TURNS,
    };
    let mut push = *push;
    let mut met = most_moved(ground, own, push.points, push.normal, known.near, scratch);
    let is_leaning = met.is_some_and(|m| m > MOVED);
    if is_leaning
        && let Some((n, m)) = upright(ground, own, push.points, push.normal, known.near, scratch)
    {
        (push.normal, met) = (n, m);
    }
    if met.is_some_and(|m| m > MOVED) {
        // The others are weighed against this contact as it is found here, which may be at other points. It
        // is the better of the two for both, so of two that clear each other one is always left.
        let within = push.gap.max(0.0) + TOUCH as f32;
        for k in known.find(ground, own, body, within, scratch) {
            let twin = &known.found[k];
            if (V::of(twin.normal) - V::of(push.normal)).len() <= SAME_WAY {
                met = met.zip(twin.met).map(|(a, b)| a.min(b));
            }
        }
    }
    let weighed = judge(ground, own, body, &push, met, &mut known, scratch);
    match weighed {
        Weighed::Kept if is_leaning => Weighed::Leaned(push.normal),
        _ => weighed,
    }
}

/// Whether a push along `normal` from `place`, on the ground, is straight out of it there, its own piece as well as the others.
pub(crate) fn is_free(
    ground: &[Placed<'_>],
    (place, normal): (Vec3, Vec3),
    memory: &mut Memory,
    scratch: &mut Scratch,
) -> bool {
    let near = &mut memory.near;
    most_moved(ground, usize::MAX, &[place], normal, near, scratch).is_none_or(|m| m <= MOVED)
}

/// [`weigh`] for a push that is as upright as it gets.
fn judge(
    ground: &[Placed<'_>],
    own: usize,
    body: &Placed<'_>,
    push: &Push<'_>,
    met: Option<f64>,
    known: &mut Known<'_>,
    scratch: &mut Scratch,
) -> Weighed {
    // The rim of a surface is an edge of nothing where other ground meets it.
    let is_rim = is_surface(&ground[own]);
    // Deep in, a triangle pushes out of its front however far that is, where one beside it may push less.
    let is_deep = is_rim && f64::from(push.gap) < -DEEP;
    let mut is_real = met.is_none();
    if is_deep
        && let Some(less) = over_rim(ground, own, body, push, [known.near, known.parts], scratch)
        && does_as_well(&less, &ground[own], body, push, known.near, scratch)
    {
        return Weighed::Turned(less);
    }
    if is_rim
        && (is_deep || met.is_some())
        && let Some(real) = at_rim(
            ground,
            own,
            body,
            push,
            met,
            [known.near, known.parts],
            scratch,
        )
        && does_as_well(&real, &ground[own], body, push, known.near, scratch)
    {
        match (V::of(real.normal) - V::of(push.normal)).len() {
            off if off > LEAN || (is_deep && off > SAME_WAY) => return Weighed::Turned(real),
            off if off > SAME_WAY => return Weighed::Leaned(real.normal),
            _ => {}
        }
        is_real = true;
    }
    let moved = met.unwrap_or(0.0);
    let is_open = is_real || moved <= MOVED;
    if (is_real && !is_deep) || (is_open && !is_rim) {
        return Weighed::Kept;
    }
    let within = push.gap.max(0.0) + TOUCH as f32;
    let way = V::of(push.normal);
    let mut deepest = -f64::from(push.gap);
    // The least of the pushes that do for a deep one. The solver may look from farther off and not find that
    // contact, or it may go for one that goes for this. So this one is not dropped but pushes as that does.
    let mut instead: Option<(usize, Turned)> = None;
    // Its own piece too: a rim of it is an edge only to one that does not see what is beside it.
    for i in 0..ground.len() {
        for k in known.find(ground, i, body, within, scratch) {
            let other = &mut known.found[k];
            if other.gap > within {
                continue;
            }
            deepest = deepest.max(-f64::from(other.gap));
            // It holds the body only if it stands straight out of what is beside it, or nearly; and much
            // straighter than this one, so that of two one is always left.
            let slack = FLUSH.min(moved * 0.5).max(MOVED);
            let mut held = other.turned();
            if other.met.is_some() && is_open {
                // Neither is in the other's way, over a ridge: that one holds it if it is a real one.
                let push = Push {
                    normal: other.normal,
                    gap: other.gap,
                    reach: other.gaps[..other.count]
                        .iter()
                        .fold(other.gap, |a, b| a.max(*b)),
                    points: &other.places[..other.count],
                };
                let met = other.met;
                let real = *other.real.get_or_insert_with(|| {
                    if !is_surface(&ground[i]) {
                        return None;
                    }
                    at_rim(
                        ground,
                        i,
                        body,
                        &push,
                        met,
                        [known.near, known.parts],
                        scratch,
                    )
                });
                let Some(real) = real else {
                    continue;
                };
                held = real;
            } else if other.met.is_some_and(|m| m > slack) {
                continue;
            }
            let (normal, gap) = (V::of(held.normal), f64::from(held.gap()));
            // Of two real ones the greater push goes, so one is always left.
            let is_other =
                (normal - way).len() > SAME_WAY && (!is_real || gap > f64::from(push.gap) + MOVED);
            if is_other
                && clears(
                    &ground[own],
                    body,
                    push.points,
                    normal,
                    gap,
                    known.near,
                    scratch,
                )
            {
                if !is_deep {
                    return match (normal - way).len() < LEAN {
                        true => Weighed::Leaned(held.normal),
                        false => Weighed::Needless,
                    };
                }
                if instead.is_none_or(|b| b.1.gap() < held.gap()) {
                    instead = Some((i, held));
                }
            }
        }
    }
    if let Some((i, held)) = instead {
        let last = last_of(ground, i, body, held, known, scratch);
        let held = match does_as_well(&last, &ground[own], body, push, known.near, scratch) {
            true => last,
            false => held,
        };
        return match (V::of(held.normal) - way).len() < LEAN {
            true => Weighed::Leaned(held.normal),
            false => Weighed::Turned(held),
        };
    }
    if is_open {
        return Weighed::Kept;
    }
    let limit = 2.0 * deepest + TOUCH;
    if push.gap < 0.0 {
        // A corner of the body that is a little way in a wall says nothing of the floor under the rest of it.
        let mut is_free = |p: &Vec3| {
            most_moved(ground, own, &[*p], push.normal, known.near, scratch)
                .is_none_or(|m| m <= MOVED)
        };
        if push.points.iter().any(&mut is_free) {
            return Weighed::Kept;
        }
        let turned = push.points.first();
        let turned = turned.and_then(|p| {
            turn(
                ground,
                own,
                body,
                *p,
                limit,
                [known.near, known.parts],
                scratch,
            )
        });
        return match turned {
            None => Weighed::Kept,
            // It stays, with all of its points.
            Some(t) if (V::of(t.normal) - way).len() < LEAN => Weighed::Leaned(t.normal),
            Some(t) => Weighed::Turned(t),
        };
    }
    // Clear of this piece. What holds the body may be another's contact, once that is turned.
    for i in (0..ground.len()).filter(|i| *i != own) {
        for k in known.find(ground, i, body, within, scratch) {
            let other = &known.found[k];
            if other.gap < 0.0
                && other.met.is_some_and(|m| m > MOVED)
                && let Some(turned) = turn(
                    ground,
                    i,
                    body,
                    other.places[0],
                    limit,
                    [known.near, known.parts],
                    scratch,
                )
                && clears(
                    &ground[own],
                    body,
                    push.points,
                    V::of(turned.normal),
                    turned.gap().into(),
                    known.near,
                    scratch,
                )
            {
                return Weighed::Needless;
            }
        }
    }
    Weighed::Kept
}

/// What is left of `held`, a contact of the piece `own`, where it goes for another in its turn.
fn last_of(
    ground: &[Placed<'_>],
    own: usize,
    body: &Placed<'_>,
    held: Turned,
    known: &mut Known<'_>,
    scratch: &mut Scratch,
) -> Turned {
    if known.turns == 0 {
        return held;
    }
    known.turns -= 1;
    let points = held.points.map(|p| p.0);
    let points = &points[..held.count];
    let push = Push {
        normal: held.normal,
        gap: held.gap(),
        reach: held.points().last().map_or(held.gap(), |p| p.1),
        points,
    };
    let met = most_moved(ground, own, points, held.normal, known.near, scratch);
    match judge(ground, own, body, &push, met, known, scratch) {
        Weighed::Turned(t) if t.gap() > held.gap() => t,
        _ => held,
    }
}

/// Whether `turned`, in place of `push`, still clears the body of the ground it touches there.
fn does_as_well(
    turned: &Turned,
    own: &Placed<'_>,
    body: &Placed<'_>,
    push: &Push<'_>,
    near: &mut Vec<u32>,
    scratch: &mut Scratch,
) -> bool {
    let normal = V::of(turned.normal);
    clears(
        own,
        body,
        push.points,
        normal,
        turned.gap().into(),
        near,
        scratch,
    )
}

fn is_surface(ground: &Placed<'_>) -> bool {
    matches!(ground.shape, Shape::Mesh(_) | Shape::Field(_))
}

/// Finds the contacts of a piece of ground with the body, as if for the first time, and says how many.
fn touch(ground: &Placed<'_>, body: &Placed<'_>, within: f32, scratch: &mut Scratch) -> usize {
    let (shape, at) = (&ground.shape, &ground.at);
    contacts(shape, at, &body.shape, &body.at, within, &[], scratch).len()
}

/// How often [`last_of`] looks on.
const TURNS: u32 = 4;

/// A [`Memory`] at work on one body.
struct Known<'a> {
    seen: &'a mut [Seen],
    found: &'a mut Vec<Found>,
    near: &'a mut Vec<u32>,
    parts: &'a mut Vec<u32>,
    /// How many times more a contact may go for one that goes for another.
    turns: u32,
}

impl Known<'_> {
    /// Where in `found` the contacts of the piece `i` of `ground` with `body` are that are nearer than
    /// `within`. Some there may be farther.
    fn find(
        &mut self,
        ground: &[Placed<'_>],
        i: usize,
        body: &Placed<'_>,
        within: f32,
        scratch: &mut Scratch,
    ) -> std::ops::Range<usize> {
        // One of a few distances, and always the same one for a contact, so what is found does not depend
        // on which was asked for first.
        let mut reach = TOUCH as f32;
        while reach < within {
            reach *= 2.0;
        }
        let Known {
            seen, found, near, ..
        } = self;
        if seen[i].within != reach {
            let first = found.len();
            for k in 0..touch(&ground[i], body, reach, scratch) {
                let patch = scratch.composite.patch(k);
                let (places, count) = places(&patch, &ground[i]);
                let mut gaps = [0.0; 4];
                for (to, p) in gaps.iter_mut().zip(patch.points()) {
                    *to = p.point.gap;
                }
                found.push(Found {
                    gaps,
                    normal: patch.normal,
                    gap: least_gap(&patch),
                    places,
                    count,
                    met: None,
                    real: None,
                });
            }
            for one in &mut found[first..] {
                let places = &one.places[..one.count];
                one.met = most_moved(ground, i, places, one.normal, near, scratch);
                if one.met.is_some_and(|m| m > MOVED)
                    && let Some((n, m)) = upright(ground, i, places, one.normal, near, scratch)
                {
                    (one.normal, one.met) = (n, m);
                }
            }
            seen[i] = Seen {
                within: reach,
                found: [first as u32, found.len() as u32],
            };
        }
        let [first, end] = seen[i].found;
        first as usize..end as usize
    }
}

fn least_gap(patch: &Patch) -> f32 {
    let gaps = patch.points().iter().map(|p| p.point.gap);
    gaps.fold(f32::INFINITY, f32::min)
}

impl Found {
    fn turned(&self) -> Turned {
        let mut points = [(Vec3::ZERO, 0.0); 4];
        for (to, from) in points.iter_mut().zip(self.places.iter().zip(self.gaps)) {
            *to = (*from.0, from.1);
        }
        points[..self.count].sort_unstable_by(|p, q| p.1.total_cmp(&q.1));
        Turned {
            normal: self.normal,
            points,
            count: self.count,
        }
    }
}

/// Where a patch of `ground` pushes from, in the region's axes, and at how many places.
fn places(patch: &Patch, ground: &Placed<'_>) -> ([Vec3; 4], usize) {
    let mut places = [Vec3::ZERO; 4];
    for (to, p) in places.iter_mut().zip(patch.points()) {
        *to = ground.at.position + ground.at.rotation.rotate(p.point.on_a);
    }
    (places, patch.points().len())
}

/// Straight out of the flat of the piece `own` that `normal` leans least from, and what [`most_moved`] says of
/// that, if it leans less than [`LEAN`] and no other piece is in the way there.
fn upright(
    ground: &[Placed<'_>],
    own: usize,
    points: &[Vec3],
    normal: Vec3,
    near: &mut Vec<u32>,
    scratch: &mut Scratch,
) -> Option<(Vec3, Option<f64>)> {
    let (way, shape) = (V::of(normal), &ground[own].shape);
    let mut best: Option<(f64, V)> = None;
    for p in points {
        let Some(at) = frame(&ground[own], *p) else {
            continue;
        };
        shape.near(&Bounds::of([V::ZERO]).grown(TOUCH), &at, near);
        for part in near.iter().map(|i| shape.solid(*i, &at)) {
            part.each_flat(&mut |n| {
                let is_backwards = matches!(part.core, Core::Triangle([a, b, c])
                    if part.at.inv_dir(n).dot((b - a).cross(c - a)) <= 0.0);
                let off = (n - way).len();
                if !is_backwards && off < best.map_or(LEAN, |b| b.0) {
                    best = Some((off, n));
                }
            });
        }
    }
    let n = best?.1.f32();
    let met = most_moved(ground, own, points, n, near, scratch);
    met.is_none_or(|m| m <= MOVED).then_some((n, met))
}

/// The least push of `body` straight out of a face of the piece `own`, at `p` on it, that no other piece is
/// in the way of and that clears it of all of the piece there, if it is no more than `limit`.
fn turn(
    ground: &[Placed<'_>],
    own: usize,
    body: &Placed<'_>,
    p: Vec3,
    limit: f64,
    [near, parts]: [&mut Vec<u32>; 2],
    scratch: &mut Scratch,
) -> Option<Turned> {
    let shape = &ground[own].shape;
    let (at, body_at) = (frame(&ground[own], p)?, frame(body, p)?);
    shape.near(&Bounds::of([V::ZERO]).grown(TOUCH), &at, parts);
    let mut best: Option<(f64, V, Vec3)> = None;
    for part in parts.iter().map(|i| shape.solid(*i, &at)) {
        if nearest(&part, V::ZERO, TOUCH, &mut scratch.polytope).is_none() {
            continue;
        }
        part.each_flat(&mut |n| {
            // A triangle pushes only out of its front.
            let is_backwards = matches!(part.core, Core::Triangle([a, b, c])
                if part.at.inv_dir(n).dot((b - a).cross(c - a)) <= 0.0);
            let (mut gap, mut lowest) = (f64::INFINITY, V::ZERO);
            for b in (0..body.shape.parts()).map(|j| body.shape.solid(j, &body_at)) {
                let g = -push_along(&part, &b, n) - part.radius - b.radius;
                if g < gap {
                    (gap, lowest) = (g, b.support(-n) - n * b.radius);
                }
            }
            if is_backwards || -gap > limit || best.is_some_and(|b| b.0 >= gap) {
                return;
            }
            // It would push from over the place the contact was found.
            let top = n * (part.support(n).dot(n) + part.radius);
            let from = [p + top.f32()];
            if most_moved(ground, own, &from, n.f32(), near, scratch).is_none_or(|m| m <= FLUSH)
                && clears(&ground[own], body, &[p], n, gap, near, scratch)
            {
                best = Some((gap, n, p + (lowest - n * gap).f32()));
            }
        });
    }
    best.map(|(gap, n, point)| Turned {
        normal: n.f32(),
        points: [(point, gap as f32); 4],
        count: 1,
    })
}

/// The contact of a surface `own` with `body` at a rim of it that other ground meets, or `None` when what
/// it touches there is round the rim, over the other ground.
///
/// A height field takes its rim to go on level and a mesh takes its own for an edge, as neither knows what
/// lies beside it. A triangle alone has the way straight from it to the body, which is the true one if
/// nothing beside it is in the way.
fn at_rim(
    ground: &[Placed<'_>],
    own: usize,
    body: &Placed<'_>,
    push: &Push<'_>,
    met: Option<f64>,
    [near, parts]: [&mut Vec<u32>; 2],
    scratch: &mut Scratch,
) -> Option<Turned> {
    let Placed { shape, at } = &ground[own];
    let within = push.gap.max(0.0) + TOUCH as f32;
    let mut best: Option<Turned> = None;
    // The triangles it is at, or when it is at no rim those that the body is in.
    let is_away = met.is_none();
    let count = if is_away { 1 } else { push.points.len() };
    parts.clear();
    for p in &push.points[..count] {
        let (Some(frame), Some(body_at)) = (frame(&ground[own], *p), frame(body, *p)) else {
            continue;
        };
        let here = match is_away {
            true => Bounds::of(
                (0..body.shape.parts())
                    .map(|j| body.shape.solid(j, &body_at).bounds())
                    .flat_map(|b| [b.low, b.high]),
            ),
            false => Bounds::of([V::ZERO]),
        };
        shape.near(&here.grown(TOUCH), &frame, near);
        parts.extend_from_slice(near);
    }
    parts.sort_unstable();
    parts.dedup();
    for i in parts.iter() {
        let Core::Triangle(corners) = shape.solid(*i, &Frame::IDENTITY).core else {
            continue;
        };
        let [a, b, c] = corners;
        let out = at.rotation.rotate((b - a).cross(c - a).f32());
        let triangle = Placed {
            shape: Shape::Convex(Convex::Triangle(corners.map(V::f32))),
            at: *at,
        };
        // Where it is as far off as the contact it is in place of, it holds the body too, should that turn.
        for k in 0..touch(&triangle, body, within.max(push.reach), scratch) {
            let patch = scratch.composite.patch(k);
            if patch.normal.dot(out) <= 0.0
                || least_gap(&patch) > within
                || best.is_some_and(|b| b.gap() <= least_gap(&patch))
            {
                continue;
            }
            let (places, count) = places(&patch, &triangle);
            // The near ones say what it is. The far ones come along if nothing is in the way there.
            let mut each = [(Vec3::ZERO, 0.0f32); 4];
            for (to, (place, point)) in each.iter_mut().zip(places.iter().zip(patch.points())) {
                *to = (*place, point.point.gap);
            }
            each[..count].sort_unstable_by(|p, q| p.1.total_cmp(&q.1));
            let near_count = each[..count].iter().filter(|p| p.1 <= within).count();
            let places = each.map(|p| p.0);
            let points = &places[..near_count];
            let n = patch.normal;
            let is_at_rim = most_moved(ground, own, points, n, near, scratch).is_some();
            let moved = most_moved(ground, usize::MAX, points, n, near, scratch);
            if (is_away && (!is_at_rim || least_gap(&patch) <= push.gap))
                || moved.is_some_and(|m| m > MOVED)
            {
                continue;
            }
            let mut real = Turned {
                normal: n,
                points: each,
                count: near_count,
            };
            for p in &each[near_count..count] {
                let moved = most_moved(ground, usize::MAX, &[p.0], n, near, scratch);
                if moved.is_none_or(|m| m <= MOVED) {
                    real.points[real.count] = *p;
                    real.count += 1;
                }
            }
            best = Some(real);
        }
    }
    best
}

/// The least push of `body` off a rim of the surface `own` that other ground meets, some way between
/// straight out of the one and straight out of the other, if it is less than `push`.
fn over_rim(
    ground: &[Placed<'_>],
    own: usize,
    body: &Placed<'_>,
    push: &Push<'_>,
    [near, parts]: [&mut Vec<u32>; 2],
    scratch: &mut Scratch,
) -> Option<Turned> {
    let origin = *push.points.first()?;
    let (at, body_at) = (frame(&ground[own], origin)?, frame(body, origin)?);
    let solids = || (0..body.shape.parts()).map(|j| body.shape.solid(j, &body_at));
    let boxes = solids().map(|b| b.bounds());
    let whole = Bounds::of(boxes.flat_map(|b| [b.low, b.high]));
    let lowest = |n: V| {
        let each = solids().map(|b| b.support(-n) - n * b.radius);
        let least = each.min_by(|p, q| p.dot(n).total_cmp(&q.dot(n)));
        least.unwrap_or(V::ZERO)
    };
    let shape = &ground[own].shape;
    shape.near(&whole, &at, parts);
    let mut best: Option<Turned> = None;
    for i in parts.iter() {
        let Core::Triangle(corners) = shape.solid(*i, &at).core else {
            continue;
        };
        let corners = corners.map(|p| at.point(p));
        let [a, b, c] = corners;
        let Some(out) = (b - a).cross(c - a).unit() else {
            continue;
        };
        for k in 0..3 {
            let (from, to) = (corners[k], corners[(k + 1) % 3]);
            let Some(along) = (to - from).unit() else {
                continue;
            };
            // Away from the triangle, square to the edge.
            let over = along.cross(out);
            // From 0, straight out of the triangle, to 1. No sine, whose bits differ from machine to machine.
            let way = |turn: f64| {
                let n = out * (1.0 - turn) + over * turn;
                n * (1.0 / n.len())
            };
            let gap = |n: V| (lowest(n) - from).dot(n);
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..STEPS {
                let third = (high - low) / 3.0;
                if gap(way(low + third)) < gap(way(high - third)) {
                    low += third;
                } else {
                    high -= third;
                }
            }
            // What of the body is lowest there is an edge of it, or a flat, from one side of the rim to the
            // other, and it is held where that crosses the rim.
            let mut held = |turn: f64| {
                let n = way(turn);
                let side = along.cross(n);
                let ends = [turn - ASIDE, turn + ASIDE].map(|t| lowest(way(t)));
                let [p, q] = ends.map(|e| (e - from).dot(side));
                let part = if p == q {
                    0.0
                } else {
                    (p / (p - q)).clamp(0.0, 1.0)
                };
                let place = ends[0] + (ends[1] - ends[0]) * part - n * gap(n);
                let place = origin + place.f32();
                (
                    place,
                    most_moved(ground, own, &[place], n.f32(), near, scratch),
                )
            };
            let mut turn = (low + high) * 0.5;
            let mut at_most = held(turn);
            // No farther over than straight out of the ground beyond the rim.
            if at_most.1.is_some_and(|m| m > MOVED) {
                let (mut free, mut met) = (0.0, turn);
                for _ in 0..STEPS {
                    let half = (free + met) * 0.5;
                    match held(half).1.is_some_and(|m| m > MOVED) {
                        true => met = half,
                        false => free = half,
                    }
                }
                turn = free;
                at_most = held(turn);
            }
            let (n, (place, moved)) = (way(turn), at_most);
            let gap = gap(n);
            let is_less = gap > f64::from(push.gap) + TOUCH && gap < 0.0;
            if is_less
                && moved.is_some_and(|m| m <= MOVED)
                && best.is_none_or(|b| f64::from(b.gap()) > gap)
            {
                best = Some(Turned {
                    normal: n.f32(),
                    points: [(place, gap as f32); 4],
                    count: 1,
                });
            }
        }
    }
    best
}

/// The most that any piece of ground but `own` has [`moved`], or `None` when none of them meets it.
fn most_moved(
    ground: &[Placed<'_>],
    own: usize,
    points: &[Vec3],
    normal: Vec3,
    near: &mut Vec<u32>,
    scratch: &mut Scratch,
) -> Option<f64> {
    let others = ground.iter().enumerate().filter(|(i, _)| *i != own);
    others
        .filter_map(|(_, o)| moved(o, points, normal, near, scratch))
        .reduce(f64::max)
}

/// The frame of `placed`, in the region's axes about `origin`.
fn frame(placed: &Placed<'_>, origin: Vec3) -> Option<Frame> {
    Some(Frame {
        cols: Frame::rotation(placed.at.rotation)?,
        at: V::of(placed.at.position) - V::of(origin),
    })
}

/// How far the nearest place of `other` moves as each of `points`, on the ground, goes a little way out
/// along `normal`: the farthest of them, less [`FLUSH`] along `normal` itself. `None` where `other` does not
/// meet the ground, and zero where it falls away from the push or is square to it.
fn moved(
    other: &Placed<'_>,
    points: &[Vec3],
    normal: Vec3,
    near: &mut Vec<u32>,
    scratch: &mut Scratch,
) -> Option<f64> {
    let way = V::of(normal);
    let out = way * AHEAD;
    let (here, ahead) = (Bounds::of([V::ZERO]), Bounds::of([out]));
    let mut most = None;
    for p in points {
        let Some(at) = frame(other, *p) else {
            continue;
        };
        other.shape.near(&here.grown(TOUCH), &at, near);
        let Some(start) = nearest_of(other, &at, V::ZERO, TOUCH, near, scratch) else {
            continue;
        };
        let within = AHEAD + 2.0 * TOUCH;
        other.shape.near(&ahead.grown(within), &at, near);
        // Never farther than from `p`, but for rounding.
        let end = nearest_of(other, &at, out, within, near, scratch).unwrap_or(start);
        let into = (end - start).dot(way);
        let across = (end - start - way * into).len();
        let far = across.max(into - FLUSH).max(0.0);
        most = Some(most.map_or(far, |m: f64| m.max(far)));
    }
    most
}

/// The nearest place to `p` on those parts of `shape` in `near`, if it is no farther than `within`.
fn nearest_of(
    shape: &Placed<'_>,
    at: &Frame,
    p: V,
    within: f64,
    near: &[u32],
    scratch: &mut Scratch,
) -> Option<V> {
    let mut best: Option<(f64, V)> = None;
    for i in near {
        let part = shape.shape.solid(*i, at);
        if let Some(found) = nearest(&part, p, within, &mut scratch.polytope)
            && best.is_none_or(|b| found.0 < b.0)
        {
            best = Some(found);
        }
    }
    best.map(|b| b.1)
}

/// Whether pushing `body` along `normal` until it is clear by `gap` less than now also clears every part of
/// `ground` that is at `points`.
fn clears(
    ground: &Placed<'_>,
    body: &Placed<'_>,
    points: &[Vec3],
    normal: V,
    gap: f64,
    near: &mut Vec<u32>,
    scratch: &mut Scratch,
) -> bool {
    points.iter().all(|p| {
        let (Some(at), Some(body_at)) = (frame(ground, *p), frame(body, *p)) else {
            return false;
        };
        ground
            .shape
            .near(&Bounds::of([V::ZERO]).grown(TOUCH), &at, near);
        near.iter().all(|i| {
            let part = ground.shape.solid(*i, &at);
            nearest(&part, V::ZERO, TOUCH, &mut scratch.polytope).is_none()
                || (0..body.shape.parts()).all(|j| {
                    let other = body.shape.solid(j, &body_at);
                    let apart = -push_along(&part, &other, normal) - part.radius - other.radius;
                    gap <= apart + FLUSH
                })
        })
    })
}
