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

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use euc_math::{Quat, Vec3, WorldPos};
use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::parry::shape::Shape;

use crate::character::{CharacterShape, MoveResult, MoveSettings};
use crate::convert::{pose, v3};
use crate::query::{
    projectile_cell, BodyMove, ColliderInfo, ColliderTriangle, OverlapHit, PointHit, QueryEntry,
    QueryFilter, QueryTree, Ray, RayHit, SceneQuery, SweepHit, SweepOptions,
};
use crate::region::{HandleMaps, RegionGrid, RegionId};
use crate::types::{BodyHandle, ColliderHandle};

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
}

impl RegionPart {
    pub(crate) fn new(id: RegionId, query: Arc<SceneQuery>) -> Self {
        let bounds = query.bounds().map(|b| {
            let lo = query.world(b.mins).0;
            let hi = query.world(b.maxs).0;
            (
                [lo.x - PAD, lo.y - PAD, lo.z - PAD],
                [hi.x + PAD, hi.y + PAD, hi.z + PAD],
            )
        });
        Self { id, query, bounds }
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

    /// `filter` with its bodies as region `id`'s own; `None` when it can match nothing there
    /// (its `only` body is elsewhere).
    fn filter_for(&self, id: RegionId, filter: &QueryFilter) -> Option<QueryFilter> {
        let mut f = *filter;
        if let Some(only) = filter.only {
            match self.maps.body_route(only) {
                Some((r, inner)) if r == id => f.only = Some(inner),
                _ => return None,
            }
        }
        for slot in f.exclude.iter_mut() {
            *slot = slot.and_then(|b| match self.maps.body_route(b) {
                Some((r, inner)) if r == id => Some(inner),
                _ => None,
            });
        }
        Some(f)
    }

    fn body(&self, id: RegionId, inner: BodyHandle) -> BodyHandle {
        let h = self.maps.body(id, inner);
        debug_assert!(h.is_some(), "every region body has an engine handle");
        h.unwrap_or(inner)
    }

    fn collider(&self, id: RegionId, inner: ColliderHandle) -> ColliderHandle {
        let h = self.maps.collider(id, inner);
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
        let (id, inner) = self.maps.collider_route(collider)?;
        let mut info = self.part(id)?.query.collider_info(inner)?;
        info.body = self.body(id, info.body);
        Some(info)
    }

    /// A projectile batch's order key: the start's cell in the frame of the region it is in.
    pub(crate) fn projectile_key(&self, from: WorldPos) -> u64 {
        let origin = self.grid.origin(self.grid.region_of(from));
        projectile_cell(from.relative_to(origin))
    }

    pub(crate) fn raycast(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit> {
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
        let mut best: Option<RayHit> = None;
        for part in &self.parts {
            let Some((t0, t1)) = part.clip(o, d, f64::from(ray.max_dist), 0.0) else {
                continue;
            };
            if best.is_some_and(|b| f64::from(b.distance) <= t0) {
                continue;
            }
            let Some(f) = self.filter_for(part.id, filter) else {
                continue;
            };
            let sub = Ray::new(at(ray.origin, d, t0), dir, (t1 - t0) as f32);
            if let Some(mut hit) = part.query.raycast(&sub, &f) {
                hit.distance = (t0 + f64::from(hit.distance)) as f32;
                if best.is_none_or(|b| hit.distance < b.distance) {
                    hit.body = self.body(part.id, hit.body);
                    hit.collider = self.collider(part.id, hit.collider);
                    best = Some(hit);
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
                let Some(f) = self.filter_for(part.id, filter) else {
                    continue;
                };
                let sub = Ray::new(at(ray.origin, d, t0), dir, (t1 - t0) as f32);
                part.query.raycast_all(&sub, &f, hits);
                out.extend(hits.iter().map(|h| RayHit {
                    distance: (t0 + f64::from(h.distance)) as f32,
                    body: self.body(part.id, h.body),
                    collider: self.collider(part.id, h.collider),
                    ..*h
                }));
            }
        });
        out.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.collider.cmp(&b.collider))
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
        let sphere = shape.compute_bounding_sphere(&pose(Vec3::ZERO, rotation));
        let grow = f64::from(sphere.center().length() + sphere.radius() + options.skin) + 1e-3;
        let mut best: Option<SweepHit> = None;
        for part in &self.parts {
            if options.statics_only && part.query.statics.bounds().is_none() {
                continue;
            }
            let Some((t0, t1)) = part.clip(o, d, f64::from(dist), grow) else {
                continue;
            };
            if best.is_some_and(|b| f64::from(b.distance) <= t0) {
                continue;
            }
            let Some(f) = self.filter_for(part.id, filter) else {
                continue;
            };
            let hit = part
                .query
                .sweep_shape(
                    shape,
                    at(from, d, t0),
                    rotation,
                    dir,
                    (t1 - t0) as f32,
                    &f,
                    options,
                )
                .ok()
                .flatten();
            if let Some(mut hit) = hit {
                hit.distance = (t0 + f64::from(hit.distance)) as f32;
                if best.is_none_or(|b| hit.distance < b.distance) {
                    hit.body = self.body(part.id, hit.body);
                    hit.collider = self.collider(part.id, hit.collider);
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
        if !arr(at).iter().all(|c| c.is_finite()) {
            return;
        }
        let local = shape.compute_aabb(&pose(Vec3::ZERO, rotation));
        let (lo, hi) = (arr(at.offset(m(local.mins))), arr(at.offset(m(local.maxs))));
        with_scratch(&OVERLAPS, |hits| {
            for part in &self.parts {
                if !part.meets(lo, hi) {
                    continue;
                }
                let Some(f) = self.filter_for(part.id, filter) else {
                    continue;
                };
                let p = pose(at.relative_to(part.query.origin()), rotation);
                part.query.overlap_local(shape, &p, &f, hits);
                out.extend(hits.iter().map(|h| OverlapHit {
                    body: self.body(part.id, h.body),
                    collider: self.collider(part.id, h.collider),
                    ..*h
                }));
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
                let Some(f) = self.filter_for(part.id, filter) else {
                    continue;
                };
                part.query.triangles(min, max, origin, &f, tris);
                out.extend(tris.iter().map(|t| ColliderTriangle {
                    collider: self.collider(part.id, t.collider),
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
            let Some(f) = self.filter_for(part.id, filter) else {
                continue;
            };
            if let Some(mut hit) = part.query.closest_point(at, max_dist, &f) {
                hit.body = self.body(part.id, hit.body);
                hit.collider = self.collider(part.id, hit.collider);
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
                let f = self.filter_for(part.id, filter).unwrap_or_else(|| {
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
                out.map_handles(|b| self.body(part.id, b), |c| self.collider(part.id, c));
                out
            }
            (None, _) => {
                let home = self.grid.origin(self.grid.region_of(from));
                let q = SceneQuery::empty(home, 0, 1);
                crate::character::move_and_slide(&q, shape, from, desired, settings, filter)
            }
            (Some(_), Some(_)) => {
                let q = self.merged(self.grid.region_of(from), lo, hi);
                crate::character::move_and_slide(&q, shape, from, desired, settings, filter)
            }
        }
    }

    /// Every collider of the parts that meet the world box `lo..hi`, moved into the frame of
    /// region `home` and given engine handles: a one-region query for the mover at a seam.
    /// Region origins are whole regions apart, so each part's shift is exact in `f32` at any
    /// region size a grid allows.
    fn merged(&self, home: RegionId, lo: [f64; 3], hi: [f64; 3]) -> SceneQuery {
        let origin = self.grid.origin(home);
        let mut statics = Vec::new();
        let mut dynamics = Vec::new();
        let mut moves = BTreeMap::new();
        let mut bucket = 1;
        for part in self.parts.iter().filter(|part| part.meets(lo, hi)) {
            let q = &part.query;
            bucket = q.batch_bucket;
            let shift = v3(q.origin().relative_to(origin));
            let lo = WorldPos(euc_math::DVec3::new(lo[0], lo[1], lo[2]));
            let hi = WorldPos(euc_math::DVec3::new(hi[0], hi[1], hi[2]));
            let reach = Aabb::new(q.local(lo), q.local(hi));
            for (k, tree) in q.trees().into_iter().enumerate() {
                for e in tree.by_aabb(&reach) {
                    let mut e: QueryEntry = e.clone();
                    let inner = e.body;
                    e.pose.translation += shift;
                    e.aabb = Aabb::new(e.aabb.mins + shift, e.aabb.maxs + shift);
                    e.body = self.body(part.id, inner);
                    e.collider = self.collider(part.id, e.collider);
                    if let Some(mv) = q.body_move(inner) {
                        moves.insert(e.body, mv);
                    }
                    if k == 0 {
                        statics.push(e);
                    } else {
                        dynamics.push(e);
                    }
                }
            }
        }
        let mut q = SceneQuery::empty(origin, 0, bucket);
        q.statics = Arc::new(QueryTree::new(statics));
        q.dynamics = Arc::new(QueryTree::new(dynamics));
        q.moves = Arc::new(moves);
        q.tick = self.parts.first().map_or(0, |p| p.query.tick());
        q
    }
}

fn m(v: rapier3d::math::Vector) -> Vec3 {
    crate::convert::m3(v)
}
