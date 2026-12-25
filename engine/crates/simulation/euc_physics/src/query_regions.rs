//! Scene queries across regions (PHYS-06d).
//!
//! A grid world's [`SceneQuery`] holds one part per region: the region's own query, in the
//! region's `f32` frame and with the region's own handles. Nothing is copied to build it, so a
//! region whose query did not change since the last tick costs nothing.
//!
//! A ray or sweep is clipped in `f64` against the box around each part's colliders (grown by
//! the swept shape's reach) and run in that part's frame from where it enters the box, so no
//! query converts a world position to `f32` outside a region frame. Parts are walked in
//! [`RegionId`] order, a part whose box the ray enters beyond the best hit is skipped, and a
//! hit replaces the best only when strictly nearer: the first hit wins and ties go to the lower
//! region. An overlap, closest point or triangle query runs on every part its box meets and
//! merges: overlaps and triangles in collider-handle order, the closest point by distance and
//! then body handle. Filters name engine handles; each part gets them as its region's own, and
//! every result comes back with the engine's. The character mover runs on the one part around
//! it, or near a seam on a view that merges the parts its reach touches into the frame of the
//! region it stands in.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use euc_math::{Quat, Vec3, WorldPos};
use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::parry::shape::Shape;

use crate::character::{CharacterShape, MoveResult, MoveSettings};
use crate::convert::{pose, v3};
use crate::query::{
    projectile_cell, BodyMove, BodyMoves, ColliderInfo, ColliderTriangle, OverlapHit, PointHit,
    QueryEntry, QueryFilter, QueryTree, Ray, RayHit, SceneQuery, SweepHit, SweepOptions,
};
use crate::region::{HandleMaps, RegionGrid, RegionId, RegionTable};
use crate::types::{BodyHandle, BodyKind, ColliderHandle};

/// How far each part's box is grown, in metres, so the rounding of a box converted from its
/// region's `f32` frame never clips a hit.
const PAD: f64 = 0.01;

/// One region's query in a grid world's [`SceneQuery`].
pub(crate) struct RegionPart {
    pub(crate) id: RegionId,
    pub(crate) query: Arc<SceneQuery>,
    /// The world box around everything in the part, grown by [`PAD`]; `None` when it holds
    /// nothing.
    bounds: Option<([f64; 3], [f64; 3])>,
    /// The region's live handles in the maps the query was built with.
    table: Arc<RegionTable>,
    /// The part is a view of the past, so a body may be in it under a handle it had then.
    rewound: bool,
}

impl RegionPart {
    pub(crate) fn new(id: RegionId, query: Arc<SceneQuery>, maps: &HandleMaps) -> Self {
        let bounds = query.bounds().map(|b| {
            let lo = query.world(b.mins).0;
            let hi = query.world(b.maxs).0;
            (
                [lo.x - PAD, lo.y - PAD, lo.z - PAD],
                [hi.x + PAD, hi.y + PAD, hi.z + PAD],
            )
        });
        Self {
            id,
            query,
            bounds,
            table: maps.table(id),
            rewound: false,
        }
    }

    /// The part as a view of the past.
    pub(crate) fn rewound(mut self) -> Self {
        self.rewound = true;
        self
    }

    /// Whether the part's box meets the world box `lo..hi`.
    fn meets(&self, lo: [f64; 3], hi: [f64; 3]) -> bool {
        self.bounds
            .is_some_and(|(a, b)| (0..3).all(|k| a[k] <= hi[k] && b[k] >= lo[k]))
    }

    /// Where the segment from `o` along unit `d` for `len` is inside the part's box grown by
    /// `grow`: the distances it enters and leaves at.
    fn clip(&self, o: [f64; 3], d: [f64; 3], len: f64, grow: f64) -> Option<(f64, f64)> {
        let (lo, hi) = self.bounds?;
        // Most queries start and end inside the box: nothing to cut, and no division.
        let inside = (0..3).all(|k| {
            let (a, b) = (o[k], o[k] + d[k] * len);
            a.min(b) >= lo[k] - grow && a.max(b) <= hi[k] + grow
        });
        if inside {
            return Some((0.0, len));
        }
        let (mut t0, mut t1) = (0.0f64, len);
        for k in 0..3 {
            let (lo, hi) = (lo[k] - grow, hi[k] + grow);
            if d[k] == 0.0 {
                if o[k] < lo || o[k] > hi {
                    return None;
                }
                continue;
            }
            let inv = 1.0 / d[k];
            let (a, b) = ((lo - o[k]) * inv, (hi - o[k]) * inv);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
            if t0 > t1 {
                return None;
            }
        }
        Some((t0, t1))
    }
}

/// A grid world's query: its regions' parts in [`RegionId`] order and the handle maps.
pub(crate) struct RegionParts {
    pub(crate) grid: RegionGrid,
    pub(crate) parts: Vec<RegionPart>,
    pub(crate) maps: Arc<HandleMaps>,
}

thread_local! {
    /// One part's hits before they are merged, kept so a warm query allocates nothing.
    static RAY_HITS: RefCell<Vec<RayHit>> = const { RefCell::new(Vec::new()) };
    static OVERLAPS: RefCell<Vec<OverlapHit>> = const { RefCell::new(Vec::new()) };
    static TRIANGLES: RefCell<Vec<ColliderTriangle>> = const { RefCell::new(Vec::new()) };
    /// The mover's view at a seam ([`RegionParts::with_merged`]), empty between moves.
    static SEAM: Cell<Option<SceneQuery>> = const { Cell::new(None) };
}

/// What `arc` holds, to be changed in place: something new from `fresh` if it is held elsewhere too.
fn sole<T>(arc: &mut Arc<T>, fresh: impl FnOnce() -> T) -> &mut T {
    if Arc::get_mut(arc).is_none() {
        *arc = Arc::new(fresh());
    }
    Arc::get_mut(arc).expect("nothing else holds one just made")
}

/// Runs `f` with a thread's scratch vector, taken out for the call so a query nested in `f`
/// on the same thread gets its own.
fn with_scratch<T, R>(
    key: &'static std::thread::LocalKey<RefCell<Vec<T>>>,
    f: impl FnOnce(&mut Vec<T>) -> R,
) -> R {
    let mut v = key.with(|s| std::mem::take(&mut *s.borrow_mut()));
    let out = f(&mut v);
    v.clear();
    key.with(|s| {
        let mut s = s.borrow_mut();
        if s.capacity() < v.capacity() {
            *s = v;
        }
    });
    out
}

fn arr(p: WorldPos) -> [f64; 3] {
    [p.0.x, p.0.y, p.0.z]
}

fn darr(v: Vec3) -> [f64; 3] {
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

/// `o + d * t` in world space.
fn at(o: WorldPos, d: [f64; 3], t: f64) -> WorldPos {
    let mut p = o;
    p.0.x += d[0] * t;
    p.0.y += d[1] * t;
    p.0.z += d[2] * t;
    p
}

impl RegionParts {
    pub(crate) fn part(&self, id: RegionId) -> Option<&RegionPart> {
        self.parts
            .binary_search_by_key(&id, |p| p.id)
            .ok()
            .map(|i| &self.parts[i])
    }

    /// `filter` with its bodies as `part`'s own, in `named` when it names any; `None` when
    /// it can match nothing there (its `only` body is elsewhere).
    #[inline]
    fn filter_for<'a>(
        &self,
        part: &RegionPart,
        filter: &'a QueryFilter,
        named: &'a mut QueryFilter,
    ) -> Option<&'a QueryFilter> {
        if filter.only.is_none() && filter.exclude.iter().all(Option::is_none) {
            return Some(filter);
        }
        *named = self.filter_named(part, filter)?;
        Some(named)
    }

    fn filter_named(&self, part: &RegionPart, filter: &QueryFilter) -> Option<QueryFilter> {
        let mut f = *filter;
        if let Some(only) = filter.only {
            f.only = Some(self.inner_body(part, only)?);
        }
        for slot in f.exclude.iter_mut() {
            *slot = slot.and_then(|b| self.inner_body(part, b));
        }
        Some(f)
    }

    /// The part's own handle of an engine body: the live one, or in a view of the past the one
    /// the body had there then. A region records a body under one handle at a time, so of
    /// several only one is in the view.
    fn inner_body(&self, part: &RegionPart, body: BodyHandle) -> Option<BodyHandle> {
        let live = self
            .maps
            .body_route(body)
            .and_then(|(r, inner)| (r == part.id).then_some(inner));
        if !part.rewound {
            return live;
        }
        let mut former = self.maps.former_bodies(part.id, body);
        let Some(first) = former.next() else {
            return live;
        };
        let mut rest = former.chain(live).peekable();
        if rest.peek().is_none() {
            return Some(first);
        }
        std::iter::once(first)
            .chain(rest)
            .find(|b| part.query.holds_past_body(*b))
            .or(live)
    }

    /// The engine's handle of a part's body: from the part's own table, or the maps for a
    /// static batch's body and one that has since gone.
    #[inline]
    fn body(&self, part: &RegionPart, inner: BodyHandle) -> BodyHandle {
        let h = part
            .table
            .body(inner)
            .or_else(|| self.maps.body(part.id, inner));
        debug_assert!(h.is_some(), "every region body has an engine handle");
        h.unwrap_or(inner)
    }

    #[inline]
    fn collider(&self, part: &RegionPart, inner: ColliderHandle) -> ColliderHandle {
        let h = part
            .table
            .collider(inner)
            .or_else(|| self.maps.collider(part.id, inner));
        debug_assert!(h.is_some(), "every region collider has an engine handle");
        h.unwrap_or(inner)
    }

    pub(crate) fn collider_count(&self) -> usize {
        self.parts.iter().map(|p| p.query.collider_count()).sum()
    }

    pub(crate) fn body_move(&self, body: BodyHandle) -> Option<BodyMove> {
        let (id, inner) = self.maps.body_route(body)?;
        self.part(id)?.query.body_move(inner)
    }

    pub(crate) fn collider_info(&self, collider: ColliderHandle) -> Option<ColliderInfo> {
        // In a rewound view a body that has since changed region is under its old handle.
        self.maps
            .collider_route(collider)
            .into_iter()
            .chain(self.maps.collider_routes(collider))
            .find_map(|(id, inner)| {
                let part = self.part(id)?;
                let mut info = part.query.collider_info(inner)?;
                info.body = self.body(part, info.body);
                Some(info)
            })
    }

    /// A projectile batch's order key: the start's cell from the grid's anchor. Only the order
    /// a batch runs in depends on it, never a result, so it needs no region's frame.
    pub(crate) fn projectile_key(&self, from: WorldPos) -> u64 {
        projectile_cell(from.relative_to(self.grid.anchor))
    }

    pub(crate) fn raycast(&self, ray: &Ray, filter: &QueryFilter, exact: bool) -> Option<RayHit> {
        let dir = ray.dir.normalize_or_zero();
        let o = arr(ray.origin);
        let ok = o.iter().all(|c| c.is_finite())
            && ray.max_dist.is_finite()
            && ray.max_dist >= 0.0
            && dir.length() >= 0.5;
        if !ok {
            return None;
        }
        let d = darr(dir);
        // The best hit's distance beside it, so comparing copies no hit.
        let (mut best, mut nearest): (Option<RayHit>, f32) = (None, f32::INFINITY);
        for part in &self.parts {
            let Some((t0, t1)) = part.clip(o, d, f64::from(ray.max_dist), 0.0) else {
                continue;
            };
            // A tie is looked at, since the lower handle wins it.
            if f64::from(nearest) < t0 {
                continue;
            }
            let mut named = QueryFilter::default();
            let Some(f) = self.filter_for(part, filter, &mut named) else {
                continue;
            };
            let sub = Ray::new(at(ray.origin, d, t0), dir, (t1 - t0) as f32);
            if let Some(mut hit) = part.query.cast_ray(&sub, f, exact) {
                hit.distance = (t0 + f64::from(hit.distance)) as f32;
                if hit.distance <= nearest {
                    hit.collider = self.collider(part, hit.collider);
                    let is_better = |b: &RayHit| {
                        (hit.distance, hit.collider.to_bits()) < (b.distance, b.collider.to_bits())
                    };
                    if best.as_ref().is_none_or(is_better) {
                        nearest = hit.distance;
                        hit.body = self.body(part, hit.body);
                        best = Some(hit);
                    }
                }
            }
        }
        best
    }

    pub(crate) fn raycast_all(&self, ray: &Ray, filter: &QueryFilter, out: &mut Vec<RayHit>) {
        out.clear();
        let dir = ray.dir.normalize_or_zero();
        let o = arr(ray.origin);
        if !(o.iter().all(|c| c.is_finite())
            && ray.max_dist.is_finite()
            && ray.max_dist >= 0.0
            && dir.length() >= 0.5)
        {
            return;
        }
        let d = darr(dir);
        with_scratch(&RAY_HITS, |hits| {
            for part in &self.parts {
                let Some((t0, t1)) = part.clip(o, d, f64::from(ray.max_dist), 0.0) else {
                    continue;
                };
                let mut named = QueryFilter::default();
                let Some(f) = self.filter_for(part, filter, &mut named) else {
                    continue;
                };
                let sub = Ray::new(at(ray.origin, d, t0), dir, (t1 - t0) as f32);
                part.query.raycast_all(&sub, f, hits);
                out.extend(hits.iter().map(|h| RayHit {
                    distance: (t0 + f64::from(h.distance)) as f32,
                    body: self.body(part, h.body),
                    collider: self.collider(part, h.collider),
                    ..*h
                }));
            }
        });
        out.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                // As `raycast` breaks a tie, also where a handle's slot was used again.
                .then(a.collider.to_bits().cmp(&b.collider.to_bits()))
        });
    }

    /// A shape swept from `from` along `dir` for `dist`, part by part as [`Self::raycast`]
    /// walks a ray: each part's box is grown by the shape's reach around its origin.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sweep(
        &self,
        shape: &dyn Shape,
        from: WorldPos,
        rotation: Quat,
        dir: Vec3,
        dist: f32,
        filter: &QueryFilter,
        options: SweepOptions,
    ) -> Option<SweepHit> {
        let dir = dir.normalize_or_zero();
        let o = arr(from);
        if dir == Vec3::ZERO || !dist.is_finite() || dist < 0.0 || !o.iter().all(|c| c.is_finite())
        {
            return None;
        }
        let d = darr(dir);
        // Turning the shape about its origin keeps its reach from there.
        let sphere = shape.compute_local_bounding_sphere();
        let grow = f64::from(sphere.center().length() + sphere.radius() + options.skin) + 1e-3;
        // The best hit's distance beside it, so comparing copies no hit.
        let (mut best, mut nearest): (Option<SweepHit>, f32) = (None, f32::INFINITY);
        for part in &self.parts {
            if options.statics_only && part.query.statics.bounds().is_none() {
                continue;
            }
            let Some((t0, t1)) = part.clip(o, d, f64::from(dist), grow) else {
                continue;
            };
            if f64::from(nearest) <= t0 {
                continue;
            }
            let mut named = QueryFilter::default();
            let Some(f) = self.filter_for(part, filter, &mut named) else {
                continue;
            };
            let start = at(from, d, t0).relative_to(part.query.origin());
            let hit = part.query.sweep_local(
                shape,
                &pose(start, rotation),
                v3(dir),
                (t1 - t0) as f32,
                f,
                options,
            );
            if let Some(mut hit) = hit {
                hit.distance = (t0 + f64::from(hit.distance)) as f32;
                if hit.distance < nearest {
                    nearest = hit.distance;
                    hit.body = self.body(part, hit.body);
                    hit.collider = self.collider(part, hit.collider);
                    best = Some(hit);
                }
            }
        }
        best
    }

    pub(crate) fn overlap(
        &self,
        shape: &dyn Shape,
        at: WorldPos,
        rotation: Quat,
        filter: &QueryFilter,
        out: &mut Vec<OverlapHit>,
    ) {
        out.clear();
        let p = arr(at);
        if !p.iter().all(|c| c.is_finite()) {
            return;
        }
        // Turning the shape about its origin keeps its reach from there.
        let sphere = shape.compute_local_bounding_sphere();
        let reach = f64::from(sphere.center().length() + sphere.radius()) * (1.0 + 1e-6);
        let (lo, hi) = (p.map(|c| c - reach), p.map(|c| c + reach));
        with_scratch(&OVERLAPS, |hits| {
            for part in &self.parts {
                if !part.meets(lo, hi) {
                    continue;
                }
                let mut named = QueryFilter::default();
                let Some(f) = self.filter_for(part, filter, &mut named) else {
                    continue;
                };
                let p = pose(at.relative_to(part.query.origin()), rotation);
                // Most overlaps meet one part, whose hits need no copy.
                let first = out.is_empty();
                let found = if first { &mut *out } else { &mut *hits };
                part.query.overlap_local(shape, &p, f, found);
                for h in found.iter_mut() {
                    h.body = self.body(part, h.body);
                    h.collider = self.collider(part, h.collider);
                }
                if !first {
                    out.append(hits);
                }
            }
        });
        out.sort_by_key(|h| h.collider);
    }

    pub(crate) fn triangles(
        &self,
        min: WorldPos,
        max: WorldPos,
        origin: WorldPos,
        filter: &QueryFilter,
        out: &mut Vec<ColliderTriangle>,
    ) {
        out.clear();
        with_scratch(&TRIANGLES, |tris| {
            for part in &self.parts {
                if !part.meets(arr(min), arr(max)) {
                    continue;
                }
                let mut named = QueryFilter::default();
                let Some(f) = self.filter_for(part, filter, &mut named) else {
                    continue;
                };
                part.query.triangles(min, max, origin, f, tris);
                out.extend(tris.iter().map(|t| ColliderTriangle {
                    collider: self.collider(part, t.collider),
                    ..*t
                }));
            }
        });
        // Stable: a collider's triangles keep their order.
        out.sort_by_key(|t| t.collider);
    }

    pub(crate) fn closest_point(
        &self,
        at: WorldPos,
        max_dist: f32,
        filter: &QueryFilter,
    ) -> Option<PointHit> {
        let p = arr(at);
        if !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        let r = f64::from(max_dist);
        let (lo, hi) = (p.map(|c| c - r), p.map(|c| c + r));
        let mut best: Option<PointHit> = None;
        for part in &self.parts {
            if !part.meets(lo, hi) {
                continue;
            }
            let mut named = QueryFilter::default();
            let Some(f) = self.filter_for(part, filter, &mut named) else {
                continue;
            };
            if let Some(mut hit) = part.query.closest_point(at, max_dist, f) {
                hit.body = self.body(part, hit.body);
                hit.collider = self.collider(part, hit.collider);
                if best.is_none_or(|b| (hit.distance, hit.body) < (b.distance, b.body)) {
                    best = Some(hit);
                }
            }
        }
        best
    }

    /// [`crate::move_and_slide`] on a grid world: on the one part the move's reach touches, in
    /// that part's frame, or near a seam on the parts it touches merged into the frame of the
    /// region `from` is in. Handles in the result are the engine's.
    pub(crate) fn move_and_slide(
        &self,
        shape: &CharacterShape,
        from: WorldPos,
        desired: Vec3,
        settings: &MoveSettings,
        filter: &QueryFilter,
    ) -> MoveResult {
        let reach = f64::from(
            desired.length()
                + shape.height()
                + shape.radius
                + shape.skin
                + settings.step_height.max(0.0)
                + settings.snap_down.max(0.0),
        ) + 1.0;
        let p = arr(from);
        if !reach.is_finite() || !p.iter().all(|c| c.is_finite()) {
            // The mover refuses it as it is.
            let home = self.grid.origin(RegionId::ZERO);
            let q = SceneQuery::empty(home, 0, 1);
            return crate::character::move_and_slide(&q, shape, from, desired, settings, filter);
        }
        let (lo, hi) = (p.map(|c| c - reach), p.map(|c| c + reach));
        let mut touching = self.parts.iter().filter(|part| part.meets(lo, hi));
        let first = touching.next();
        let second = touching.next();
        match (first, second) {
            (Some(part), None) => {
                let f = self.filter_named(part, filter).unwrap_or_else(|| {
                    // Its `only` body is elsewhere: nothing here can match.
                    let mut none = *filter;
                    none.layers = Default::default();
                    none.only = None;
                    none.solids = false;
                    none.sensors = false;
                    none
                });
                let mut out = crate::character::move_and_slide(
                    &part.query,
                    shape,
                    from,
                    desired,
                    settings,
                    &f,
                );
                out.map_handles(|b| self.body(part, b), |c| self.collider(part, c));
                out
            }
            (None, _) => {
                let home = self.grid.origin(self.grid.region_of(from));
                let q = SceneQuery::empty(home, 0, 1);
                crate::character::move_and_slide(&q, shape, from, desired, settings, filter)
            }
            (Some(_), Some(_)) => self.with_merged(self.grid.region_of(from), lo, hi, |q| {
                crate::character::move_and_slide(q, shape, from, desired, settings, filter)
            }),
        }
    }

    /// Runs `f` on every collider of the parts that meet the world box `lo..hi`, moved into the frame of
    /// region `home` and given engine handles: a one-region query for the mover at a seam, in room each thread
    /// keeps (PHYS-52). Region origins are whole regions apart, so each part's shift is exact in `f32` at any
    /// region size a grid allows.
    fn with_merged<R>(
        &self,
        home: RegionId,
        lo: [f64; 3],
        hi: [f64; 3],
        f: impl FnOnce(&SceneQuery) -> R,
    ) -> R {
        // Taken out for the call, so a move inside `f` gets one of its own.
        let mut seam = SEAM
            .take()
            .unwrap_or_else(|| SceneQuery::empty(self.grid.origin(home), 0, 1));
        let origin = self.grid.origin(home);
        let parts = || self.parts.iter().filter(|part| part.meets(lo, hi));
        let [lo, hi] = [lo, hi].map(|[x, y, z]| WorldPos(euc_math::DVec3::new(x, y, z)));
        let gather = |k: usize, out: &mut Vec<QueryEntry>| {
            for part in parts() {
                let q = &part.query;
                let shift = v3(q.origin().relative_to(origin));
                let reach = Aabb::new(q.local(lo), q.local(hi));
                for e in q.trees()[k].by_aabb(&reach) {
                    let mut e = e.clone();
                    e.pose.translation += shift;
                    e.aabb = Aabb::new(e.aabb.mins + shift, e.aabb.maxs + shift);
                    e.body = self.body(part, e.body);
                    e.collider = self.collider(part, e.collider);
                    out.push(e);
                }
            }
        };
        let [statics, dynamics] =
            [&mut seam.statics, &mut seam.dynamics].map(|t| sole(t, QueryTree::flat));
        statics.refill(|out| gather(0, out));
        dynamics.refill(|out| gather(1, out));
        let moving = dynamics.live().filter(|e| e.kind == BodyKind::Kinematic);
        let moves = moving.filter_map(|e| Some((e.body, self.body_move(e.body)?)));
        sole(&mut seam.moves, BodyMoves::default).refill(moves);
        seam.origin = origin;
        seam.tick = self.parts.first().map_or(0, |p| p.query.tick());
        if let Some(part) = parts().next_back() {
            seam.batch_bucket = part.query.batch_bucket;
        }
        let out = f(&seam);
        // Keeps the room, not the shapes.
        for tree in [&mut seam.statics, &mut seam.dynamics] {
            sole(tree, QueryTree::flat).refill(|_| {});
        }
        SEAM.set(Some(seam));
        out
    }
}

#[cfg(test)]
mod tests {
    use euc_kernel::JobSystem;
    use euc_math::DVec3;
    use rapier3d::math::Vector;
    use rapier3d::parry::query::Ray as PRay;

    use super::*;
    use crate::types::{BodyDesc, ColliderDesc, ShapeRef};
    use crate::world::{PhysicsWorld, PhysicsWorldDesc};

    /// The view at a seam gives what a tree with a hierarchy of the same entries gives, whatever move the
    /// room was used for before (PHYS-52).
    #[test]
    fn the_view_at_a_seam_is_a_tree_of_what_is_there() {
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            regions: Some(RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap()),
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let mut seed = 7u64;
        let mut rnd = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut moving = Vec::new();
        for k in 0..240 {
            let at = WorldPos(DVec3::new(9.0 * rnd(), 9.0 * rnd(), 9.0 * rnd()));
            let kind = [BodyKind::Static, BodyKind::Kinematic, BodyKind::Dynamic][k % 3];
            let body = w.create_body(&BodyDesc::new(kind, at)).unwrap();
            let shape = ShapeRef::cuboid(Vec3::new(0.3, 0.2, 0.4));
            w.attach_collider(body, &ColliderDesc::new(shape)).unwrap();
            if kind == BodyKind::Kinematic {
                w.set_kinematic_target(body, at.offset(Vec3::new(0.1, 0.0, 0.0)), Quat::IDENTITY)
                    .unwrap();
                moving.push(body);
            }
        }
        w.step(&JobSystem::new(0), 1.0 / 60.0);
        let query = w.query();
        let regions = query.regions.as_ref().unwrap();
        assert_eq!(regions.parts.len(), 4);
        let names = |found: &mut dyn Iterator<Item = &QueryEntry>| {
            let mut v: Vec<_> = found.map(|e| (e.collider, e.body)).collect();
            v.sort();
            v
        };
        let (mut most, mut moved) = (0, 0);
        for k in 0..200 {
            let (at, reach) = (
                [3.0 * rnd(), 3.0 * rnd(), 3.0 * rnd()],
                1.0 + 5.0 * rnd().abs(),
            );
            let (lo, hi) = (at.map(|c| c - reach), at.map(|c| c + reach));
            let home = regions
                .grid
                .region_of(WorldPos(DVec3::new(at[0], at[1], at[2])));
            regions.with_merged(home, lo, hi, |q| {
                for (flat, dynamic) in q.trees().into_iter().zip([false, true]) {
                    let tree = QueryTree::new(flat.live().cloned().collect());
                    assert_eq!(flat.len(), tree.len());
                    assert_eq!(flat.bounds(), tree.bounds(), "move {k}");
                    let mut v =
                        || Vector::new(5.0 * rnd() as f32, 5.0 * rnd() as f32, 5.0 * rnd() as f32);
                    for _ in 0..8 {
                        let (a, b) = (v(), v());
                        let area = Aabb::new(a.min(b), a.max(b));
                        let want = names(&mut tree.by_aabb(&area));
                        assert_eq!(names(&mut flat.by_aabb(&area)), want);
                        let mut near = Vec::new();
                        assert!(flat.collect_by_aabb(&area, &mut near));
                        assert_eq!(names(&mut near.into_iter()), want);
                        let ray = PRay::new(a, b.normalize());
                        assert_eq!(
                            names(&mut flat.by_ray(&ray, 6.0)),
                            names(&mut tree.by_ray(&ray, 6.0))
                        );
                    }
                    for e in tree.live() {
                        assert_eq!(flat.find(e.collider).unwrap().body, e.body);
                        assert_eq!(q.body_move(e.body).is_some(), moving.contains(&e.body));
                        assert_eq!(q.body_move(e.body), query.body_move(e.body));
                        assert_eq!(e.kind != BodyKind::Static, dynamic);
                        moved += usize::from(q.body_move(e.body).is_some());
                    }
                    most = most.max(tree.len());
                }
            });
        }
        assert!(most > 50 && moved > 200, "{most} {moved}");
        let kept = SEAM.take().unwrap();
        assert!(
            kept.trees().iter().all(|t| t.len() == 0),
            "it holds no shape between moves"
        );
    }
}
