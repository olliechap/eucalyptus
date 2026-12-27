//! PHYS-48: a capsule's core inside a static solid that stands flush with another.
//!
//! Each collider's own answer is the least push out of it alone, which at a seam may lead into its neighbour. Where it
//! does, three ways out are compared, and the shortest is taken:
//!
//! - its own push and then the least one out of what that leads into: each keeps its own answer, and the mover finds the
//!   second when it looks again. So out of a wall that a floor ends at, and then up out of the floor.
//! - the least push out of it alone that leads into nothing.
//! - the least push that clears it and all that is in the way at once. So up, where two tiles of a floor meet.
//!
//! A push leads into what begins where it ends, or what the core is in there and goes deeper into if it is pushed on, or is deeper
//! in than it was. Two that are flush may be a rounding apart, with the core in the gap. A floor under a wall is not led into: the
//! core is as deep in it after it has left the wall. One collider alone, and those that are not in each other's way,
//! keep their own answers, bit for bit.
//!
//! A mesh or a height field is left only by its front (PHYS-50). A push leads into it if on its way the core goes through
//! one of its triangles from the front, or if it is deeper behind it at the end than it was. The whole capsule's way counts here,
//! for a core that has gone through a mesh wall would not find back: such a push is taken only if there is no other. One that
//! ends in the sheet, or under a field, is as good as any, for the mover finds the way out of it when it looks again. One push
//! for both is then taken only by the front of what the core is in, where it is no longer.
//!
//! As for the parts of one compound, all is in `f64` with the capsule's centre as origin. Solids that the band does not
//! cover are left out.

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::shape::{Capsule, Shape};

use super::{
    add, cross, dot, least_push, moved, parts_of, pushed, rotate, scale, sub, travel, unit, Frame,
    Scratch, Sheet, Solid, D3, MAX_ROUNDS, SCRATCH,
};
use crate::ColliderHandle;

/// A collider, and which part of it in a static batch.
pub(crate) type Owner = Option<(ColliderHandle, u32)>;

/// How far apart two colliders may be and still be flush (metres): 500 m out a pose is rounded to 0.03 mm.
pub(crate) const FLUSH: f64 = 1e-4;

/// How much farther a push is tried, to see whether it goes on into a neighbour (metres).
const FARTHER: f64 = 1e-3;

/// What was found, kept in the band's scratch between queries.
#[derive(Default)]
pub(crate) struct Seams {
    /// The surface distance and normal out of several colliders at once, and the deepest of them.
    pub pushes: Vec<(f32, Vector, ColliderHandle)>,
    /// Those that the pushes are out of.
    pub taken: Vec<Owner>,
    /// How far the core goes by the farthest push.
    farthest: f64,
    /// What a first push leads into.
    known: Vec<usize>,
    /// The axes that are tried one after another.
    ways: Vec<D3>,
    /// The sheets that a push leads into.
    ways_into: Vec<usize>,
    behind: Vec<Behind>,
    sets: Vec<SheetSet>,
    swept: Solid,
    /// What is left by one push.
    all: Vec<usize>,
}

/// The pushes out of the static colliders that the core is in and that are in each other's way. Sheets are looked at as far
/// past the capsule as `reach` says, and without it not at all. The caller gives the lists
/// back with [`Seams::keep`], for what it does between them asks the band again.
pub(crate) fn pushes<'a>(
    at: &Pose,
    capsule: &Capsule,
    prediction: f32,
    reach: Option<f32>,
    statics: impl Iterator<Item = ((ColliderHandle, u32), &'a Pose, &'a dyn Shape)>,
) -> Seams {
    let mut scratch = SCRATCH.with(std::cell::Cell::take);
    find(at, capsule, (prediction, reach), statics, &mut scratch);
    let seams = std::mem::take(&mut scratch.seams);
    SCRATCH.with(|c| c.set(scratch));
    seams
}

impl Seams {
    /// How far past the capsule to look for sheets, for the pushes that were found.
    pub(crate) fn reach(&self) -> f32 {
        (1.1 * self.farthest as f32).clamp(0.02, BEYOND)
    }

    /// Puts the lists back in the thread's scratch, so that the next ones need no memory.
    pub(crate) fn keep(self) {
        let mut scratch = SCRATCH.with(std::cell::Cell::take);
        scratch.seams = self;
        SCRATCH.with(|c| c.set(scratch));
    }
}

/// How much deeper in something a push may leave the core before it leads into it, for rounding (metres).
const DEEPER: f64 = 1e-6;

/// How far past the capsule's box a sheet's triangles are looked at, at most (metres).
pub(crate) const BEYOND: f32 = 1.0;

/// Whether it is a mesh or a height field, which has a front and no inside.
pub(crate) fn is_sheet(shape: &dyn Shape) -> bool {
    shape.as_trimesh().is_some() || shape.as_heightfield().is_some()
}

/// A mesh or a height field: its triangles near the core, in the scratch's list.
pub(super) struct SheetSet {
    owner: Owner,
    from: usize,
    to: usize,
}

/// The solids and sheets about the core, and lists to work in. A sheet's number is after those of the solids.
struct Around<'s> {
    solids: &'s [Solid],
    sheets: &'s [Sheet],
    sets: &'s [SheetSet],
    /// The capsule's radius: how much farther than its core it goes.
    radius: f64,
    /// What a triangle sweeps through, as a solid.
    swept: &'s mut Solid,
    axes: &'s mut Vec<D3>,
    probe: &'s mut Vec<D3>,
    joined: &'s mut Vec<usize>,
    ways: &'s mut Vec<D3>,
    ways_into: &'s mut Vec<usize>,
    behind: &'s mut Vec<Behind>,
}

/// A triangle that the core is behind.
struct Behind {
    of: usize,
    n: D3,
    depth: f64,
    /// Whether it pierces it, or for a height field is under it.
    is_out: bool,
}

/// How deep the core is behind a sheet that it has crossed: that pierces it, or for a height field is under it.
fn crossed(sheet: &[Sheet], seg: [D3; 2]) -> Option<f64> {
    let (mut deepest, mut is_crossed) = (0.0f64, false);
    for s in sheet {
        if let Some((depth, is_pierced)) = s.depth(seg) {
            deepest = deepest.max(depth);
            is_crossed |= is_pierced || s.under_counts;
        }
    }
    is_crossed.then_some(deepest)
}

/// How far along `n` the core has to go to be in front of all these, each a front, how deep the core is behind it and whether
/// it is out by it. Infinite if one is not left that way, and zero if there is nothing to leave.
fn farthest(n: D3, behind: impl Iterator<Item = (D3, f64, bool)>) -> f64 {
    let mut most = 0.0f64;
    for (front, depth, is_out) in behind {
        let along = dot(front, n);
        if along > 1e-6 {
            most = most.max(depth / along);
        } else if is_out {
            return f64::INFINITY;
        }
        // Else it is the far side of a closed mesh, which the core has not gone through.
    }
    most
}

/// How far along `n` the core has to go to be in front of the sheet, over all that it meets on the way. `first` is what
/// [`farthest`] says of where it is, which is not in front. Infinite if that way does not lead there within `most`.
fn out_of(sheet: &[Sheet], seg: [D3; 2], (n, first): (D3, f64), most: f64) -> f64 {
    let (mut gone, mut more) = (0.0, first);
    for _ in 1..MAX_ROUNDS {
        gone += more;
        if more <= 0.0 || gone >= most {
            break;
        }
        let here = moved(seg, n, gone);
        if crossed(sheet, here).is_none_or(|d| d < DEEPER) {
            return gone;
        }
        let behind = sheet.iter().filter_map(|s| Some((s, s.depth(here)?)));
        more = farthest(n, behind.map(|(s, d)| (s.n, d.0, d.1 || s.under_counts)));
    }
    f64::INFINITY
}

impl Sheet {
    /// Writes over `out` what the triangle goes through on its way by `along`, which is not in its plane.
    fn sweep(&self, along: D3, out: &mut Solid) {
        let lists = [&mut out.pts, &mut out.faces, &mut out.edges];
        lists.into_iter().for_each(Vec::clear);
        out.pts.extend(self.v);
        out.pts.extend(self.v.map(|v| add(v, along)));
        out.faces.push(self.n);
        for k in 0..3 {
            let edge = sub(self.v[(k + 1) % 3], self.v[k]);
            out.faces.extend(unit(cross(edge, along)));
            out.edges.push(edge);
        }
        out.edges.push(along);
    }
}

impl Around<'_> {
    fn count(&self) -> usize {
        self.solids.len() + self.sets.len()
    }

    /// The triangles of the sheet of this number, if it is one.
    fn sheet(&self, i: usize) -> Option<&[Sheet]> {
        let set = self.sets.get(i.checked_sub(self.solids.len())?)?;
        Some(&self.sheets[set.from..set.to])
    }

    fn owner(&self, i: usize) -> Owner {
        match i.checked_sub(self.solids.len()) {
            Some(sheet) => self.sets[sheet].owner,
            None => self.solids[i].owner,
        }
    }

    /// The border of one with round edges, and which part of its shape it is.
    fn round_and_index(&self, i: usize) -> (f64, u32) {
        self.solids.get(i).map_or((0.0, 0), |s| (s.round, s.index))
    }

    /// Whether the core is in it.
    fn is_inside(&mut self, i: usize, seg: [D3; 2]) -> bool {
        match self.sheet(i) {
            Some(sheet) => crossed(sheet, seg).is_some(),
            None => self.solids[i].separation(seg, self.probe) < FLUSH,
        }
    }

    /// Lists what the core is behind in the sheets of `from`, for [`Around::travel`].
    fn look_behind(&mut self, from: &[usize], seg: [D3; 2]) {
        let mut behind = std::mem::take(self.behind);
        behind.clear();
        for i in from {
            for s in self.sheet(*i).into_iter().flatten() {
                if let Some((depth, is_pierced)) = s.depth(seg) {
                    behind.push(Behind {
                        of: *i,
                        n: s.n,
                        depth,
                        is_out: is_pierced || s.under_counts,
                    });
                }
            }
        }
        *self.behind = behind;
    }

    /// The ways that lead out of `from`: a sheet is left only by the front of what is crossed, which is in `behind`.
    fn axes(&self, from: &[usize], seg: [D3; 2], ways: &mut Vec<D3>) {
        for i in from {
            match self.solids.get(*i) {
                Some(solid) => solid.axes(sub(seg[1], seg[0]), ways),
                None => ways.extend(self.behind.iter().filter(|b| b.of == *i).map(|b| b.n)),
            }
        }
    }

    /// How far along `n` the core has to go to clear all of `from`, and which needs the most. Not finite if it can not, or if
    /// a sheet needs `most`. [`Around::look_behind`] comes first.
    fn travel(&self, from: &[usize], seg: [D3; 2], n: D3, most: f64) -> (D3, f64, usize) {
        let (mut need, mut deepest) = (f64::NEG_INFINITY, from[0]);
        for &i in from {
            let t = match self.sheet(i) {
                Some(sheet) => {
                    let behind = || self.behind.iter().filter(|b| b.of == i);
                    let deepest = behind().map(|b| b.depth).fold(0.0, f64::max);
                    if deepest < DEEPER || !behind().any(|b| b.is_out) {
                        f64::NEG_INFINITY
                    } else {
                        let first = farthest(n, behind().map(|b| (b.n, b.depth, b.is_out)));
                        out_of(sheet, seg, (n, first), most)
                    }
                }
                None => travel(self.solids, &[i], seg, n).1,
            };
            if t > need {
                (need, deepest) = (t, i);
            }
        }
        (n, need, deepest)
    }

    /// The least push out of all of `from` at once, whatever else it leads into.
    fn least_push(&mut self, seg: [D3; 2], from: &[usize]) -> Option<(D3, f64, usize)> {
        if from.iter().all(|i| *i < self.solids.len()) {
            return least_push(self.solids, from, seg, self.axes);
        }
        let mut ways = std::mem::take(self.axes);
        ways.clear();
        self.look_behind(from, seg);
        self.axes(from, seg, &mut ways);
        let mut best: Option<(D3, f64, usize)> = None;
        for n in &ways {
            let most = best.map_or(f64::INFINITY, |b| b.1);
            let (n, t, deepest) = self.travel(from, seg, *n, most);
            if !t.is_finite() || best.is_some_and(|b| t >= b.1) {
                continue;
            }
            // Not through a sheet that it is out of, either.
            let far = self.full(t.max(0.0), deepest);
            let mut sheets = from.iter().filter(|i| **i >= self.solids.len());
            if !sheets.any(|i| self.is_led_into(*i, seg, n, far)) {
                best = Some((n, t.max(0.0), deepest));
            }
        }
        *self.axes = ways;
        best
    }

    /// Whether a push along `n` takes the core through a sheet from the front, or deeper behind it than it was. All of the
    /// capsule goes `far`, and not only its core: what the core reaches by then counts.
    fn is_led_into(&mut self, i: usize, seg: [D3; 2], n: D3, far: f64) -> bool {
        let Some(set) = i.checked_sub(self.solids.len()).map(|i| &self.sets[i]) else {
            return false;
        };
        let sheet = &self.sheets[set.from..set.to];
        let there = moved(seg, n, far);
        let deep = |seg| crossed(sheet, seg).unwrap_or(0.0);
        let end = deep(there);
        if end > DEEPER && end > deep(seg) + DEEPER {
            return true;
        }
        let back = scale(n, -far);
        let ends = [seg[0], seg[1], there[0], there[1]];
        let is_past = |v: &[D3; 3], k: usize| {
            let most = |p: &[D3]| p.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
            let least = |p: &[D3]| p.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
            most(v) < least(&ends) || least(v) > most(&ends)
        };
        sheet.iter().any(|s| {
            dot(n, s.n) < -1e-6 && !(0..3).any(|k| is_past(&s.v, k)) && {
                s.sweep(back, self.swept);
                self.swept.separation(seg, self.probe) < -DEEPER
            }
        })
    }

    /// Fills `joined` with what a push of the core out of `from` leads into. `deepest` is the one of them that it just clears.
    fn lead(&mut self, seg: [D3; 2], (n, t, deepest): (D3, f64, usize), from: &[usize]) {
        let (border, _) = self.round_and_index(deepest);
        let far = self.full(t, deepest);
        let sheets = self.solids.len()..self.count();
        let mut joined_sheets = std::mem::take(self.ways_into);
        joined_sheets.clear();
        joined_sheets
            .extend(sheets.filter(|i| !from.contains(i) && self.is_led_into(*i, seg, n, far)));
        let Around {
            solids,
            probe,
            joined,
            ..
        } = self;
        let front = dot(n, seg[0]).max(dot(n, seg[1]));
        let mut is_in_the_way = |s: &Solid| {
            // Two round ones touch with their borders.
            let t = t + border + s.round;
            let [near, far] = [t, t + FARTHER].map(|t| s.separation(moved(seg, n, t), probe));
            let begins = -s.support(scale(n, -1.0));
            let is_entered = far < near - 0.5 * FARTHER || begins > front + t - FLUSH;
            (near.max(far) < FLUSH && is_entered)
                || near < s.separation(seg, probe).min(0.0) - DEEPER
        };
        joined.clear();
        joined
            .extend((0..solids.len()).filter(|i| !from.contains(i) && is_in_the_way(&solids[*i])));
        joined.extend_from_slice(&joined_sheets);
        *self.ways_into = joined_sheets;
    }

    /// How far all of the capsule goes when its core goes `t` to clear the deepest.
    fn full(&self, t: f64, deepest: usize) -> f64 {
        t + self.round_and_index(deepest).0 + self.radius
    }

    /// The least push out of all of `from` at once that leads into nothing.
    fn least_free(&mut self, seg: [D3; 2], from: &[usize]) -> Option<(D3, f64, usize)> {
        let mut ways = std::mem::take(self.ways);
        ways.clear();
        self.look_behind(from, seg);
        self.axes(from, seg, &mut ways);
        let best = self.least_free_of(seg, from, &ways);
        *self.ways = ways;
        best
    }

    /// The least push out of all of `from` at once that leads into nothing, of these ways.
    fn least_free_of(
        &mut self,
        seg: [D3; 2],
        from: &[usize],
        ways: &[D3],
    ) -> Option<(D3, f64, usize)> {
        let mut best: Option<(D3, f64, usize)> = None;
        for n in ways {
            let most = best.map_or(f64::INFINITY, |b| b.1);
            let (_, t, deepest) = self.travel(from, seg, *n, most);
            let push = (*n, t.max(0.0), deepest);
            if push.1.is_finite() && best.is_none_or(|b| push.1 < b.1) {
                self.lead(seg, push, from);
                if self.joined.is_empty() {
                    best = Some(push);
                }
            }
        }
        best
    }

    /// The least push out of `all` at once that leads into nothing and is along a front that the core pierces, or for a
    /// field is under: here in a sheet of `inside`, and in the others where the first push ends.
    fn least_by_front(
        &mut self,
        [here, there]: [[D3; 2]; 2],
        all: &[usize],
        inside: &[usize],
    ) -> Option<(D3, f64, usize)> {
        let mut ways = std::mem::take(self.ways);
        ways.clear();
        for i in all {
            let from = if inside.contains(i) { here } else { there };
            let fronts = self.sheet(*i).into_iter().flatten();
            let is_out = |s: &&Sheet| s.depth(from).is_some_and(|d| d.1 || s.under_counts);
            ways.extend(fronts.filter(is_out).map(|s| s.n));
        }
        self.look_behind(all, here);
        let best = self.least_free_of(here, all, &ways);
        *self.ways = ways;
        best
    }

    /// The least push out of `inside` and all that it leads into, which join it.
    fn least_of_all(&mut self, seg: [D3; 2], inside: &mut Vec<usize>) -> Option<(D3, f64, usize)> {
        let mut best = None;
        for _ in 0..MAX_ROUNDS {
            let push = self.least_push(seg, inside)?;
            best = Some(push);
            self.lead(seg, push, inside);
            if self.joined.is_empty() {
                break;
            }
            inside.extend_from_slice(self.joined);
        }
        best
    }
}

fn find<'a>(
    at: &Pose,
    capsule: &Capsule,
    (prediction, reach): (f32, Option<f32>),
    statics: impl Iterator<Item = ((ColliderHandle, u32), &'a Pose, &'a dyn Shape)>,
    scratch: &mut Scratch,
) {
    scratch.clear();
    scratch.seams.pushes.clear();
    scratch.seams.taken.clear();
    scratch.seams.sets.clear();
    scratch.seams.farthest = 0.0;
    for (owner, pose, shape) in statics {
        let is_sheet = is_sheet(shape);
        if is_sheet && reach.is_none() {
            continue;
        }
        #[cfg(test)]
        if is_sheet && sheet_tests::OFF.get() {
            continue;
        }
        let first = scratch.live;
        let sheet = scratch.sheets.len();
        let frame = Frame::new(at, capsule, pose);
        let reach = prediction + reach.filter(|_| is_sheet).unwrap_or(0.0);
        if parts_of(&frame, capsule, shape, reach, scratch).is_none() {
            scratch.live = first;
            scratch.sheets.truncate(sheet);
            continue;
        }
        if scratch.sheets.len() > sheet {
            for s in &mut scratch.sheets[sheet..] {
                s.n = rotate(pose.rotation, s.n, false);
                s.v = s.v.map(|v| rotate(pose.rotation, v, false));
            }
            scratch.seams.sets.push(SheetSet {
                owner: Some(owner),
                from: sheet,
                to: scratch.sheets.len(),
            });
        }
        // From the shape's axes to the world's.
        for solid in &mut scratch.solids[first..scratch.live] {
            solid.owner = Some(owner);
            let lists = [&mut solid.pts, &mut solid.faces, &mut solid.edges];
            for v in lists.into_iter().flatten() {
                *v = rotate(pose.rotation, *v, false);
            }
        }
    }
    let Scratch {
        solids,
        live,
        sheets,
        axes,
        probe,
        inside,
        joined,
        seams,
        ..
    } = scratch;
    let Seams {
        pushes,
        taken,
        farthest,
        known,
        ways,
        ways_into,
        behind,
        sets,
        swept,
        all,
    } = seams;
    let solids = &mut solids[..*live];
    // The tree gives them in an order of its own.
    solids.sort_unstable_by_key(|s| (s.owner, s.index));
    sets.sort_unstable_by_key(|s| s.owner);
    let mut around = Around {
        solids,
        sheets,
        sets,
        radius: f64::from(capsule.radius),
        swept,
        axes,
        probe,
        joined,
        ways,
        ways_into,
        behind,
    };
    let here = Pose::from_translation(at.translation);
    let world = Frame::new(at, capsule, &Pose::IDENTITY);
    let mut next = 0;
    while next < around.count() {
        let owner = around.owner(next);
        let own = next;
        while next < around.count() && around.owner(next) == owner {
            next += 1;
        }
        let own = own..next;
        if taken.contains(&owner) {
            continue;
        }
        inside.clear();
        inside.extend(own.filter(|i| around.is_inside(*i, world.seg)));
        if inside.is_empty() {
            continue;
        }
        let Some(own) = around.least_push(world.seg, inside) else {
            continue;
        };
        *farthest = farthest.max(own.1);
        around.lead(world.seg, own, inside);
        if around.joined.is_empty() {
            continue;
        }
        known.clear();
        known.extend_from_slice(around.joined);
        // One that goes through a mesh is not led back.
        let is_lost = |around: &mut Around, seg| {
            let mut sheets = known.iter().filter(|i| **i >= around.solids.len());
            sheets.any(|i| !around.is_inside(*i, seg))
        };
        let has_sheet = known.iter().any(|i| *i >= around.solids.len());
        let gone = if has_sheet {
            around.full(own.1, own.2)
        } else {
            own.1
        };
        let there = moved(world.seg, own.0, gone);
        let is_gone = is_lost(&mut around, there);
        let is_sheet = |i: &usize| *i >= around.solids.len();
        let is_found_again =
            !is_gone && (inside.iter().all(is_sheet) || known.iter().all(is_sheet));
        let best = if is_found_again {
            // The next look finds the way out of a sheet, as ever. One push is better only by a front of the sheet.
            all.clear();
            all.extend(inside.iter().chain(known.iter()));
            around.least_by_front([world.seg, there], all, inside)
        } else {
            let alone = around.least_free(world.seg, inside);
            let count = inside.len();
            let mut best = around.least_of_all(world.seg, inside);
            if alone.is_some_and(|a| best.is_none_or(|b| a.1 < b.1 - FLUSH)) {
                best = alone;
                inside.truncate(count);
            }
            all.clear();
            all.extend_from_slice(inside);
            best
        };
        let Some((n, t, deepest)) = best else {
            continue;
        };
        // Against its own push and then the next.
        let then = match is_gone {
            true => None,
            false => around.least_free(there, known),
        };
        let two = then.map_or(f64::INFINITY, |then| own.1 + then.1);
        if two <= t - FLUSH || (is_found_again && then.is_none()) {
            continue;
        }
        *farthest = farthest.max(t);
        let (round, index) = around.round_and_index(deepest);
        let r = f64::from(capsule.radius);
        let push = pushed(&here, &Pose::IDENTITY, &world, r, (n, t), round, index);
        if let (Some(push), Some((collider, _))) = (push, around.owner(deepest)) {
            pushes.push((push.dist, push.normal2, collider));
            for i in all.iter() {
                if !taken.contains(&around.owner(*i)) {
                    taken.push(around.owner(*i));
                }
            }
        }
    }
}

#[cfg(test)]
mod sheet_tests;

#[cfg(test)]
mod tests {
    use euc_kernel::JobSystem;
    use euc_math::{DVec3, Quat, Vec3, WorldPos};

    use rapier3d::parry::shape::SharedShape;

    use super::*;
    use crate::query::PushSource;
    use crate::{
        move_and_slide, BodyDesc, CharacterShape, ColliderDesc, MoveSettings, PhysicsWorld,
        PhysicsWorldDesc, PreparedStaticBatch, QueryFilter, ShapeRef,
    };

    const SHAPE: CharacterShape = CharacterShape {
        radius: 0.35,
        half_height: 0.55,
        skin: 0.02,
    };
    /// How deep the core is, in metres.
    const SUNK: [f32; 5] = [1e-5, 1e-3, 0.01, 0.05, 0.165];
    /// How far from the seam it stands.
    const ASIDE: [f32; 7] = [-0.02, -1e-3, -1e-5, 0.0, 1e-5, 1e-3, 0.02];

    type Found = Vec<(f32, Vector, ColliderHandle, PushSource)>;

    /// Boxes about a place `far` out, turned about it by `yaw`: where each is from there, half its size, and whether it is kinematic.
    struct Yard {
        world: PhysicsWorld,
        far: f64,
        turn: Quat,
        boxes: Vec<ColliderHandle>,
    }

    impl Yard {
        fn new(far: f64, yaw: f32, boxes: &[([f32; 3], [f32; 3], bool)]) -> Yard {
            Yard::of(far, yaw, boxes, false)
        }

        /// Every other one is a hull of its corners if `has_hulls`.
        fn of(far: f64, yaw: f32, boxes: &[([f32; 3], [f32; 3], bool)], has_hulls: bool) -> Yard {
            let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
            let turn = Quat::from_axis_angle(Vec3::Y, yaw);
            let mut yard = Yard {
                far,
                turn,
                boxes: Vec::new(),
                world: PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap(),
            };
            for (place, half, is_kinematic) in boxes {
                let at = yard.at(*place);
                let desc = match is_kinematic {
                    true => BodyDesc::kinematic(at),
                    false => BodyDesc::fixed(at),
                };
                let body = BodyDesc {
                    rotation: turn,
                    ..desc
                };
                let b = world.create_body(&body).unwrap();
                let [x, y, z] = *half;
                let shape = if yard.boxes.len() % 2 == 1 && has_hulls {
                    let side = |i: u32, h: f32| if i == 0 { -h } else { h };
                    let corner = |i: u32| Vec3::new(side(i & 1, x), side(i & 2, y), side(i & 4, z));
                    ShapeRef::ConvexHull {
                        points: (0..8).map(corner).collect(),
                    }
                } else {
                    ShapeRef::cuboid(Vec3::new(x, y, z))
                };
                yard.boxes
                    .push(world.attach_collider(b, &ColliderDesc::new(shape)).unwrap());
            }
            world.step(&JobSystem::new(0), 1.0 / 60.0);
            yard.world = world;
            yard
        }

        fn at(&self, place: [f32; 3]) -> WorldPos {
            let out = WorldPos(DVec3::new(self.far, 0.0, self.far));
            out.offset(self.turn.rotate(Vec3::new(place[0], place[1], place[2])))
        }

        /// What depenetration finds with the foot of the core at `foot`, normals as the boxes have them.
        fn contacts(&self, foot: [f32; 3]) -> Found {
            let [x, y, z] = foot;
            let query = self.world.query();
            let at = Pose::from_translation(query.local(self.at([x, y + SHAPE.half_height, z])));
            let mut out = Vec::new();
            let inner = Capsule::new_y(SHAPE.half_height, SHAPE.radius - SHAPE.skin);
            query.contacts_local(&inner, &at, 0.04, &QueryFilter::default(), &mut out);
            for c in &mut out {
                c.1 = crate::convert::v3(self.turn.inverse().rotate(crate::convert::m3(c.1)));
            }
            out
        }

        /// How far one with the foot of its core there goes, as the boxes have it, in a few ticks in which it stands still.
        fn leaves(&self, foot: [f32; 3]) -> Vec3 {
            let start = self.at([foot[0], foot[1] - SHAPE.radius, foot[2]]);
            let mut at = start;
            for _ in 0..4 {
                let query = self.world.query();
                let filter = QueryFilter::default();
                let settings = MoveSettings::default();
                at = move_and_slide(&query, &SHAPE, at, Vec3::ZERO, &settings, &filter).position;
            }
            self.turn.inverse().rotate(at.relative_to(start))
        }
    }

    /// Two slabs beside each other along x, and the same along z.
    fn slabs(is_along_z: bool, is_kinematic: bool) -> [([f32; 3], [f32; 3], bool); 2] {
        [-2.0, 2.0].map(|x| {
            let place = if is_along_z {
                [0.0, -0.5, x]
            } else {
                [x, -0.5, 0.0]
            };
            (place, [2.0, 0.5, 2.0], is_kinematic && x > 0.0)
        })
    }

    /// D31: a core that has sunk in where two boxes meet leaves by their tops, never into the one beside.
    #[test]
    fn two_flush_boxes_are_left_by_their_top() {
        for (far, yaw) in [(0.0, 0.0), (500.0, 0.0), (0.0, 0.3), (500.0, 0.3)] {
            for is_along_z in [false, true] {
                let yard = Yard::new(far, yaw, &slabs(is_along_z, false));
                for (sunk, aside) in SUNK.iter().flat_map(|s| ASIDE.map(|a| (*s, a))) {
                    let foot = match is_along_z {
                        true => [0.3, -sunk, aside],
                        false => [aside, -sunk, 0.3],
                    };
                    let what = format!("{far} {yaw} {is_along_z} {sunk} {aside}");
                    let found = yard.contacts(foot);
                    assert!(found[0].1.y > 0.9999, "{what}: {found:?}");
                    let off = found[0].0 + sunk + 0.33;
                    assert!(off.abs() < 1e-5 + far as f32 * 1e-7, "{what}: {off}");
                    let went = yard.leaves(foot);
                    let is_up = (went.y - sunk - 0.35).abs() < 0.03 && went.x.hypot(went.z) < 1e-3;
                    assert!(is_up, "{what}: {went:?}");
                }
            }
        }
    }

    /// Only one of the two has the core in it, and its own push goes into the other.
    #[test]
    fn a_push_into_the_next_box_takes_both() {
        for far in [0.0, 500.0] {
            for is_along_z in [false, true] {
                let yard = Yard::new(far, 0.0, &slabs(is_along_z, false));
                let foot = match is_along_z {
                    true => [0.3, -0.1, -0.01],
                    false => [-0.01, -0.1, 0.3],
                };
                let found = yard.contacts(foot);
                assert_eq!(found.len(), 1, "{far}: {found:?}");
                assert!(found[0].1.y > 0.9999 && (found[0].0 + 0.43).abs() < 1e-4);
            }
        }
    }

    /// One slab, and two that share its end and each other's side: all three meet in the core.
    #[test]
    fn where_three_boxes_meet_the_top_is_left_too() {
        for far in [0.0, 500.0] {
            let yard = Yard::new(
                far,
                0.0,
                &[
                    ([-2.0, -0.5, 0.0], [2.0, 0.5, 4.0], false),
                    ([2.0, -0.5, 2.0], [2.0, 0.5, 2.0], false),
                    ([2.0, -0.5, -2.0], [2.0, 0.5, 2.0], false),
                ],
            );
            for (x, z) in ASIDE.iter().flat_map(|x| ASIDE.map(|z| (*x, z))) {
                for sunk in SUNK {
                    let went = yard.leaves([x, -sunk, z]);
                    let is_up = (went.y - sunk - 0.35).abs() < 0.03 && went.x.hypot(went.z) < 1e-3;
                    assert!(is_up, "{far} {sunk} {x} {z}: {went:?}");
                }
            }
        }
    }

    /// Two lengths of one wall, 3 m high, whose ends meet: the core leaves by the side that it is nearer to.
    #[test]
    fn a_wall_of_two_is_left_by_its_side() {
        let half = [2.0, 1.5, 0.2];
        for far in [0.0, 500.0] {
            let yard = Yard::new(
                far,
                0.4,
                &[
                    ([-2.0, 1.5, 0.0], half, false),
                    ([2.0, 1.5, 0.0], half, false),
                ],
            );
            for (x, z) in ASIDE
                .iter()
                .flat_map(|x| [-0.19, -0.05, 0.05, 0.19].map(|z| (*x, z)))
            {
                let went = yard.leaves([x, 0.8, z]);
                let is_out = (z + went.z) * z.signum() > 0.54;
                assert!(is_out && went.x.abs() < 1e-3, "{far} {x} {z}: {went:?}");
            }
        }
    }

    /// What is not in the way of another's push keeps the answer that it gives alone, bit for bit: one box, a wall on a floor,
    /// and a kinematic box beside a static one.
    #[test]
    fn what_is_not_in_the_way_keeps_its_answer() {
        let slab = ([0.0, -0.5, 0.0], [2.0, 0.5, 2.0], false);
        let wall = ([1.0, 1.0, 0.0], [0.5, 1.5, 2.0], false);
        let [here, moving] = slabs(false, true);
        for (boxes, foot) in [
            (vec![slab], [0.1, -0.1, 0.1]),
            (vec![slab, wall], [0.51, -0.01, 0.1]),
            (vec![slab, wall], [0.6, -0.15, 0.1]),
            (vec![here, moving], [-0.01, -0.1, 0.3]),
            (vec![here, moving], [0.01, -0.1, 0.3]),
        ] {
            for far in [0.0, 500.0] {
                let both = Yard::new(far, 0.0, &boxes);
                let mut each: Vec<_> = boxes
                    .iter()
                    .flat_map(|b| Yard::new(far, 0.0, &[*b]).contacts(foot))
                    .map(|c| (c.0, c.1))
                    .collect();
                each.sort_by(|a, b| a.0.total_cmp(&b.0));
                let found: Vec<_> = both.contacts(foot).iter().map(|c| (c.0, c.1)).collect();
                assert_eq!(found, each, "{far} {foot:?}");
            }
        }
        // The wall and the floor are both left, by a push each.
        let went = Yard::new(0.0, 0.0, &[slab, wall]).leaves([0.51, -0.01, 0.1]);
        assert!(
            (went.x + 0.36).abs() < 0.03 && (went.y - 0.36).abs() < 0.03,
            "{went:?}"
        );
    }

    /// Floors of 9 boxes and hulls of boxes, of random sizes and turned at random, each beside the next: a core that is
    /// nearer to the top than to the outer edge leaves by the top.
    #[test]
    fn floors_of_random_tiles_are_left_by_their_top() {
        let mut state = 1;
        let mut dice = |lo, hi| dice(&mut state, lo, hi);
        let count = if cfg!(debug_assertions) { 20 } else { 400 };
        for floor in 0..count {
            let far = [0.0, 500.0][floor % 2];
            let lines = [0, 1].map(|_| {
                let mut at = -dice(1.0, 2.0);
                [0; 4].map(|_| {
                    let line = at;
                    at += dice(0.3, 1.5);
                    line
                })
            });
            let boxes: Vec<_> = (0..9)
                .map(|i| {
                    let [x, z] =
                        [(0, i / 3), (1, i % 3)].map(|(k, i)| [lines[k][i], lines[k][i + 1]]);
                    let middle = |a: [f32; 2]| (a[0] + a[1]) * 0.5;
                    let half = |a: [f32; 2]| (a[1] - a[0]) * 0.5;
                    ([middle(x), -0.5, middle(z)], [half(x), 0.5, half(z)], false)
                })
                .collect();
            let yard = Yard::of(far, dice(0.0, 6.0), &boxes, true);
            for _ in 0..50 {
                let [x, z] = [0, 1].map(|k| {
                    let at =
                        lines[k][1 + dice(0.0, 2.0) as usize] + dice(-0.02, 0.02) * dice(0.0, 1.0);
                    at.clamp(lines[k][0] + 0.2, lines[k][3] - 0.2)
                });
                let sunk = 0.165 * dice(0.0, 1.0).powi(3);
                let went = yard.leaves([x, -sunk, z]);
                let is_up = (went.y - sunk - 0.35).abs() < 0.03 && went.x.hypot(went.z) < 1e-3;
                assert!(is_up, "{floor} {x} {z} {sunk}: {went:?}");
            }
        }
    }

    /// Boxes with round edges touch with their borders, and the core is between what they are round about.
    #[test]
    fn round_boxes_that_touch_are_left_by_their_top() {
        let shape = SharedShape::round_cuboid(1.9, 0.4, 1.9, 0.1);
        let capsule = Capsule::new_y(0.55, 0.33);
        for (x, sunk) in [-0.13, -0.101, 0.101, 0.13]
            .iter()
            .flat_map(|x| [0.1, 0.16].map(|s| (*x, s)))
        {
            let at = Pose::from_translation(Vector::new(x, 0.45 - sunk, 0.3));
            let poses = [-2.0, 2.0].map(|x| Pose::from_translation(Vector::new(x, -0.5, 0.0)));
            let owner = |i: usize| (ColliderHandle::from_bits(i as u64), 0);
            let statics = [0, 1].map(|i| (owner(i), &poses[i], &*shape));
            let found = pushes(&at, &capsule, 0.04, None, statics.into_iter());
            assert_eq!(found.taken.len(), 2);
            let found = found.pushes;
            assert!(
                matches!(found[..], [(_, n, _)] if n.y > 0.9999),
                "{x} {sunk}: {found:?}"
            );
        }
    }

    /// The parts of a static batch are colliders apart, though they have one handle.
    #[test]
    fn parts_of_a_batch_are_left_together() {
        let part = |x: f32| crate::StaticBatchPart {
            shape: crate::PartShape::Cuboid([2.0, 0.5, 2.0]),
            translation: [x, -0.5, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: 0,
            layer: 0,
            user_tag: 0,
        };
        let data = crate::StaticBatchData {
            origin: [0.0; 3],
            shapes: Vec::new(),
            parts: vec![part(-2.0), part(2.0)],
        };
        let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
        let mut yard = Yard::new(0.0, 0.0, &[]);
        yard.world.insert_static_batch(&batch).unwrap();
        for x in ASIDE {
            let went = yard.leaves([x, -0.1, 0.3]);
            assert!(went.y > 0.44 && went.x.abs() < 1e-3, "{x}: {went:?}");
        }
    }

    /// Not farther in than its skin in anything about it.
    fn is_out(yard: &Yard, foot: [f32; 3], went: Vec3) -> bool {
        let there = [foot[0] + went.x, foot[1] + went.y, foot[2] + went.z];
        yard.contacts(there).iter().all(|c| c.0 > -1e-3)
    }

    /// A floor that ends at the face of a wall: its own push takes the core out of the wall and into the floor, and both at once are
    /// cleared by the least on the wall's far side.
    #[test]
    fn a_wall_beside_a_floor_is_not_gone_through() {
        for (far, thick) in [0.0, 500.0]
            .iter()
            .flat_map(|f| [0.3, 0.5, 1.0].map(|t| (*f, t)))
        {
            let floor = ([-2.0, -0.5, 0.0], [2.0, 0.5, 2.0], false);
            let wall = ([thick * 0.5, 1.0, 0.0], [thick * 0.5, 2.0, 2.0], false);
            let yard = Yard::new(far, 0.0, &[floor, wall]);
            for x in [0.01, 0.05] {
                let went = yard.leaves([x, -0.1, 0.1]);
                let is_in_the_room = x + went.x < -0.34 && went.y > 0.44;
                assert!(is_in_the_room, "{far} {thick} {x}: {went:?}");
            }
        }
    }

    fn dice(state: &mut u64, lo: f32, hi: f32) -> f32 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        lo + (hi - lo) * ((*state >> 40) as f32 / (1u64 << 24) as f32)
    }

    /// A floor and a ramp whose top edges meet, and a core sunk in on either side of them.
    #[test]
    fn the_foot_of_a_ramp_is_left_upwards() {
        let mut state = 99;
        let count = if cfg!(debug_assertions) { 10 } else { 200 };
        for i in 0..count {
            let far = [0.0, 500.0][i % 2];
            let slope = dice(&mut state, 0.1, 0.8);
            let mut yard = Yard::new(far, 0.0, &[([-2.0, -0.5, 0.0], [2.0, 0.5, 2.0], false)]);
            let (sin, cos) = slope.sin_cos();
            let ramp = BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::Z, slope),
                ..BodyDesc::fixed(yard.at([2.0 * cos + 0.5 * sin, 2.0 * sin - 0.5 * cos, 0.0]))
            };
            let ramp = yard.world.create_body(&ramp).unwrap();
            let slab = ColliderDesc::new(ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0)));
            yard.world.attach_collider(ramp, &slab).unwrap();
            for _ in 0..50 {
                let foot = [(-0.35, 0.35), (-0.17, 0.0), (-0.5, 0.5)]
                    .map(|(lo, hi)| dice(&mut state, lo, hi));
                let went = yard.leaves(foot);
                let is_up = went.y > 0.0 && is_out(&yard, foot, went);
                assert!(is_up, "{far} {slope} {foot:?}: {went:?}");
            }
        }
    }

    #[test]
    fn stairs_are_left() {
        let mut state = 5;
        for far in [0.0, 500.0] {
            let steps = [0.0, 1.0, 2.0, 3.0].map(|i| {
                let high = 1.0 + 0.075 * i;
                ([i * 0.3 - 0.45, high - 2.0, 0.0], [0.15, high, 1.5], false)
            });
            let yard = Yard::new(far, 0.0, &steps);
            for _ in 0..if cfg!(debug_assertions) { 100 } else { 5_000 } {
                let foot = [(-0.35, 0.35), (-0.17, 0.0), (-0.5, 0.5)]
                    .map(|(lo, hi)| dice(&mut state, lo, hi));
                let went = yard.leaves(foot);
                assert!(is_out(&yard, foot, went), "{far} {foot:?}: {went:?}");
            }
        }
    }

    /// A character that does not move is not a wall, though its body is fixed.
    #[test]
    fn a_character_is_not_taken_with_a_wall() {
        let [here, there] = slabs(false, false);
        for x in [-0.01, 0.01] {
            let foot = [x, -0.1, 0.3];
            let mut both = Yard::new(0.0, 0.0, &[here]);
            let mut each = both.contacts(foot);
            let mut alone = Yard::new(0.0, 0.0, &[]);
            for yard in [&mut both, &mut alone] {
                let body = BodyDesc::fixed(yard.at(there.0));
                let body = yard.world.create_body(&body).unwrap();
                let shape = ShapeRef::cuboid(Vec3::new(2.0, 0.5, 2.0));
                let desc = ColliderDesc {
                    character: true,
                    ..ColliderDesc::new(shape)
                };
                yard.world.attach_collider(body, &desc).unwrap();
            }
            each.extend(alone.contacts(foot));
            each.sort_by(|a, b| a.0.total_cmp(&b.0));
            let of = |found: Found| -> Vec<_> { found.iter().map(|c| (c.0, c.1, c.3)).collect() };
            assert_eq!(of(both.contacts(foot)), of(each), "{x}");
        }
    }
}
