//! The region grid (PHYS-06a): square regions on x–z, each with a fixed `f64` origin at its
//! centre, so a world many kilometres across keeps every local `f32` position within
//! [`WorldPos::MAX_LOCAL_RANGE`] of the origin it is measured from.
//!
//! A [`crate::PhysicsWorld`] built with [`crate::PhysicsWorldDesc::regions`] gives each region
//! its own backend pipeline, bodies, colliders and joints (module spec, "World, regions and
//! coordinates"). This file holds the grid's arithmetic and the engine-side handle slots;
//! the world keeps the regions.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_math::{DVec3, WorldPos};

use crate::types::{finite_pos, BodyHandle, ColliderHandle, PhysicsError};

/// How far past its core a region's frame still reaches: a body that leaves its region's core
/// by less than this stays in that region. Half a region plus the margin fits
/// [`WorldPos::MAX_LOCAL_RANGE`], which [`RegionGrid::new`] checks.
pub const SEAM_MARGIN_M: f64 = euc_physics_format::SEAM_MARGIN_M;

/// One region of a [`RegionGrid`]: its column on x and its row on z, counted from the grid's
/// anchor. Ordered by `x`, then `z`, which is the order regions step and merge in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct RegionId {
    pub x: i32,
    pub z: i32,
}

impl RegionId {
    /// The region of a world built without a grid, and of every body a version 1 snapshot
    /// holds.
    pub const ZERO: RegionId = RegionId { x: 0, z: 0 };
}

/// A grid of square regions on x–z. `anchor` is the corner of region `(0, 0)` with the lowest
/// x and z; `size_m` is each region's width, a whole number of metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionGrid {
    pub anchor: WorldPos,
    pub size_m: f64,
}

impl RegionGrid {
    /// The widest region: 22 cells of 128 m. The origins of two regions that meet at a corner
    /// are then 3,982 m apart, inside [`WorldPos::MAX_LOCAL_RANGE`], so what is near one
    /// region's corner can be placed in the frame of any region there, and a body can be
    /// anywhere in its region's core and margin up to 3,460 m above or below the origin.
    pub const MAX_SIZE_M: f64 = euc_physics_format::MAX_REGION_SIZE_M;

    /// Refuses a non-finite anchor, a size that is not a positive whole number of metres, and a
    /// size over [`RegionGrid::MAX_SIZE_M`].
    pub fn new(anchor: WorldPos, size_m: f64) -> Result<RegionGrid, PhysicsError> {
        finite_pos("region grid anchor", anchor)?;
        if !(size_m.is_finite() && size_m >= 1.0 && size_m.fract() == 0.0) {
            return Err(PhysicsError::InvalidDesc(format!(
                "region size {size_m} m is not a positive whole number of metres"
            )));
        }
        if size_m > Self::MAX_SIZE_M {
            return Err(PhysicsError::InvalidDesc(format!(
                "region size {size_m} m is over the most, {} m: bodies and static colliders in \
                 its corners would be out of a local frame's range",
                Self::MAX_SIZE_M
            )));
        }
        Ok(RegionGrid { anchor, size_m })
    }

    /// The lowest coordinate of column (or row) `i` on the axis whose anchor is `a`.
    fn low(&self, a: f64, i: i32) -> f64 {
        a + f64::from(i) * self.size_m
    }

    /// The column (or row) holding `p` on one axis: the floor of its offset from the anchor in
    /// regions, corrected so the answer always agrees with [`RegionGrid::bounds`] (a point on an
    /// edge belongs to the region on its +x or +z side).
    fn index(&self, a: f64, p: f64) -> i32 {
        let raw = ((p - a) / self.size_m).floor();
        let mut i = raw.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        while i > i32::MIN && p < self.low(a, i) {
            i -= 1;
        }
        while i < i32::MAX && p >= self.low(a, i + 1) {
            i += 1;
        }
        i
    }

    /// The region whose core holds `p` (its y is ignored).
    pub fn region_of(&self, p: WorldPos) -> RegionId {
        RegionId {
            x: self.index(self.anchor.0.x, p.0.x),
            z: self.index(self.anchor.0.z, p.0.z),
        }
    }

    /// The region's origin: the centre of its core on x and z, the anchor's height on y. With a
    /// whole-metre anchor and an even size it is a whole number of metres.
    pub fn origin(&self, r: RegionId) -> WorldPos {
        let half = self.size_m / 2.0;
        WorldPos(DVec3::new(
            self.low(self.anchor.0.x, r.x) + half,
            self.anchor.0.y,
            self.low(self.anchor.0.z, r.z) + half,
        ))
    }

    /// The region's core, without the margin: `min` inclusive and `max` exclusive on x and z.
    /// The core has no height limit, so y runs from minus to plus infinity.
    pub fn bounds(&self, r: RegionId) -> (WorldPos, WorldPos) {
        let (ax, az) = (self.anchor.0.x, self.anchor.0.z);
        (
            WorldPos(DVec3::new(
                self.low(ax, r.x),
                f64::NEG_INFINITY,
                self.low(az, r.z),
            )),
            WorldPos(DVec3::new(
                self.low(ax, r.x.saturating_add(1)),
                f64::INFINITY,
                self.low(az, r.z.saturating_add(1)),
            )),
        )
    }

    /// Whether `p` is inside the region's core widened by [`SEAM_MARGIN_M`] on x and z: where a
    /// body may be and stay in that region.
    pub(crate) fn within_margin(&self, r: RegionId, p: WorldPos) -> bool {
        let (min, max) = self.bounds(r);
        let m = SEAM_MARGIN_M;
        p.0.x >= min.0.x - m && p.0.x < max.0.x + m && p.0.z >= min.0.z - m && p.0.z < max.0.z + m
    }

    /// Whether these bounds reach the region's core widened by [`SEAM_MARGIN_M`] on x and z.
    pub(crate) fn margin_touches(&self, r: RegionId, min: WorldPos, max: WorldPos) -> bool {
        let (lo, hi) = self.bounds(r);
        let m = SEAM_MARGIN_M;
        max.0.x >= lo.0.x - m
            && min.0.x < hi.0.x + m
            && max.0.z >= lo.0.z - m
            && min.0.z < hi.0.z + m
    }
}

/// Engine-side handle slots: an index and a generation per entry, as the backend's arenas hand
/// out, with freed indices reused last in, first out. Bumping the generation on removal keeps a
/// stale handle from naming the next entry in its slot.
#[derive(Clone, Debug)]
pub(crate) struct Slots<T> {
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
        }
    }
}

impl<T: Copy> Slots<T> {
    /// Stores `v` and returns its index and generation.
    pub(crate) fn insert(&mut self, v: T) -> (u32, u32) {
        if let Some(i) = self.free.pop() {
            let slot = &mut self.slots[i as usize];
            slot.1 = Some(v);
            (i, slot.0)
        } else {
            let i = u32::try_from(self.slots.len()).expect("more than u32::MAX handles");
            self.slots.push((0, Some(v)));
            (i, 0)
        }
    }

    pub(crate) fn get(&self, index: u32, generation: u32) -> Option<T> {
        match self.slots.get(index as usize) {
            Some((g, Some(v))) if *g == generation => Some(*v),
            _ => None,
        }
    }

    pub(crate) fn get_mut(&mut self, index: u32, generation: u32) -> Option<&mut T> {
        match self.slots.get_mut(index as usize) {
            Some((g, Some(v))) if *g == generation => Some(v),
            _ => None,
        }
    }

    pub(crate) fn remove(&mut self, index: u32, generation: u32) -> Option<T> {
        let slot = self.slots.get_mut(index as usize)?;
        if slot.0 != generation || slot.1.is_none() {
            return None;
        }
        let v = slot.1.take();
        slot.0 = slot.0.wrapping_add(1);
        self.free.push(index);
        v
    }

    /// Live entries in index order, which is handle order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, u32, T)> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, (g, v))| v.map(|v| (i as u32, *g, v)))
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len() - self.free.len()
    }
}

/// Slots in a page of a [`ByHandle`]: 3.5 KB of routes.
const PAGE: usize = 128;

type Page<T> = [(u32, Option<T>); PAGE];

/// Values by handle, in a table indexed by the handle's index: a backend's arena and [`Slots`]
/// both hand out small, dense indices, so a lookup is two reads where a map's walks a tree.
///
/// The table is in pages that a copy shares until one of the two changes it, so a change to a table that
/// the published queries hold too copies its page and not the table (PHYS-54).
#[derive(Clone, Debug)]
struct ByHandle<T>(Vec<Arc<Page<T>>>);

impl<T> Default for ByHandle<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Copy> ByHandle<T> {
    /// Stores `v`, over whatever an older generation left at the index.
    fn insert(&mut self, index: u32, generation: u32, v: T) {
        let i = index as usize;
        while self.0.len() <= i / PAGE {
            self.0.push(Arc::new([(0, None); PAGE]));
        }
        Arc::make_mut(&mut self.0[i / PAGE])[i % PAGE] = (generation, Some(v));
    }

    #[inline]
    fn get(&self, index: u32, generation: u32) -> Option<T> {
        let i = index as usize;
        match self.0.get(i / PAGE)?[i % PAGE] {
            (g, v) if g == generation => v,
            _ => None,
        }
    }

    fn remove(&mut self, index: u32, generation: u32) -> Option<T> {
        // Nothing to take is nothing to copy a page for.
        self.get(index, generation)?;
        let i = index as usize;
        Arc::make_mut(&mut self.0[i / PAGE])[i % PAGE].1.take()
    }
}

/// One region's live handles, each to the engine's. A query's part holds its region's table, so
/// translating a hit looks no region up.
#[derive(Clone, Default, Debug)]
pub(crate) struct RegionTable {
    bodies: ByHandle<BodyHandle>,
    colliders: ByHandle<ColliderHandle>,
}

impl RegionTable {
    #[inline]
    pub(crate) fn body(&self, inner: BodyHandle) -> Option<BodyHandle> {
        self.bodies.get(inner.index(), inner.generation())
    }

    #[inline]
    pub(crate) fn collider(&self, inner: ColliderHandle) -> Option<ColliderHandle> {
        self.colliders.get(inner.index(), inner.generation())
    }
}

/// Static batches' home regions by their handles' index (PHYS-06b): each batch's body
/// generation and part count. A batch's handles are its own in every region, so they pass
/// through the maps unchanged.
type BatchRegions = BTreeMap<u32, Vec<(u32, u32, RegionId)>>;

/// Each region's own body and collider handles against the engine's, both ways (PHYS-06d): what
/// a grid world's scene queries and rewound views translate filters and results with. Handles
/// removed inside the rewind window stay as `retired`, with the tick they went at, so a rewound
/// view can still name a collider that has since gone or moved to another region.
#[derive(Clone, Default, Debug)]
pub(crate) struct HandleMaps {
    tables: BTreeMap<RegionId, Arc<RegionTable>>,
    body_routes: ByHandle<(RegionId, BodyHandle)>,
    collider_routes: ByHandle<(RegionId, ColliderHandle)>,
    retired_bodies: BTreeMap<(RegionId, BodyHandle), (BodyHandle, u64)>,
    retired_colliders: BTreeMap<(RegionId, ColliderHandle), (ColliderHandle, u64)>,
    /// `retired_bodies` by the engine's handle: a body that has left a region and come back has
    /// more than one handle there in the window (PHYS-06e).
    former: BTreeSet<(BodyHandle, RegionId, BodyHandle)>,
    /// Shared, since a crossing changes none.
    batches: Arc<BatchRegions>,
}

impl HandleMaps {
    /// Region `id`'s live handles, for a query's part.
    pub(crate) fn table(&self, id: RegionId) -> Arc<RegionTable> {
        self.tables.get(&id).cloned().unwrap_or_default()
    }

    fn table_mut(&mut self, id: RegionId) -> &mut RegionTable {
        Arc::make_mut(self.tables.entry(id).or_default())
    }

    /// A static batch's handles live in `region` (PHYS-06b).
    pub(crate) fn add_batch(&mut self, region: RegionId, body: BodyHandle, parts: u32) {
        Arc::make_mut(&mut self.batches)
            .entry(body.index())
            .or_default()
            .push((body.generation(), parts, region));
    }

    pub(crate) fn remove_batch(&mut self, body: BodyHandle) {
        let batches = Arc::make_mut(&mut self.batches);
        if let Some(v) = batches.get_mut(&body.index()) {
            v.retain(|(g, _, _)| *g != body.generation());
            if v.is_empty() {
                batches.remove(&body.index());
            }
        }
    }

    /// The home region of the batch a body or part handle names: the body has the batch's
    /// generation, part `i` the generation after it plus `i`.
    fn batch_region(&self, index: u32, generation: u32, part: bool) -> Option<RegionId> {
        self.batches.get(&index)?.iter().find_map(|(g, parts, r)| {
            let ok = if part {
                generation.wrapping_sub(g.wrapping_add(1)) < *parts
            } else {
                generation == *g
            };
            ok.then_some(*r)
        })
    }

    pub(crate) fn add_body(&mut self, region: RegionId, inner: BodyHandle, body: BodyHandle) {
        self.table_mut(region)
            .bodies
            .insert(inner.index(), inner.generation(), body);
        self.body_routes
            .insert(body.index(), body.generation(), (region, inner));
    }

    pub(crate) fn add_collider(
        &mut self,
        region: RegionId,
        inner: ColliderHandle,
        collider: ColliderHandle,
    ) {
        self.table_mut(region)
            .colliders
            .insert(inner.index(), inner.generation(), collider);
        self.collider_routes
            .insert(collider.index(), collider.generation(), (region, inner));
    }

    /// Takes `body` out of the live maps; it stays retired from `tick`.
    pub(crate) fn retire_body(&mut self, body: BodyHandle, tick: u64) {
        if let Some(key) = self.body_routes.remove(body.index(), body.generation()) {
            let (region, inner) = key;
            self.table_mut(region)
                .bodies
                .remove(inner.index(), inner.generation());
            self.retired_bodies.insert(key, (body, tick));
            self.former.insert((body, region, inner));
        }
    }

    pub(crate) fn retire_collider(&mut self, collider: ColliderHandle, tick: u64) {
        let route = self
            .collider_routes
            .remove(collider.index(), collider.generation());
        if let Some(key) = route {
            let (region, inner) = key;
            self.table_mut(region)
                .colliders
                .remove(inner.index(), inner.generation());
            self.retired_colliders.insert(key, (collider, tick));
        }
    }

    /// Whether [`Self::prune`] at `oldest` would forget anything. The maps are shared with the
    /// published queries, so a step that has nothing to forget must not take a copy of them.
    pub(crate) fn has_retired_before(&self, oldest: u64) -> bool {
        self.retired_bodies.values().any(|(_, t)| *t < oldest)
            || self.retired_colliders.values().any(|(_, t)| *t < oldest)
    }

    /// Forgets retired handles that went before `oldest`.
    pub(crate) fn prune(&mut self, oldest: u64) {
        let former = &mut self.former;
        self.retired_bodies.retain(|(r, inner), (h, t)| {
            let keep = *t >= oldest;
            if !keep {
                former.remove(&(*h, *r, *inner));
            }
            keep
        });
        self.retired_colliders.retain(|_, (_, t)| *t >= oldest);
    }

    /// Forgets every handle of a region that is made again: its new world hands out the same
    /// handles from the start.
    pub(crate) fn forget_region(&mut self, region: RegionId) {
        self.tables.remove(&region);
        self.retired_bodies.retain(|(r, _), _| *r != region);
        self.former.retain(|(_, r, _)| *r != region);
        self.retired_colliders.retain(|(r, _), _| *r != region);
    }

    /// The engine's handle of a region's body, live or retired.
    pub(crate) fn body(&self, region: RegionId, inner: BodyHandle) -> Option<BodyHandle> {
        if crate::static_batch::is_batch_index(inner.index()) {
            return Some(inner);
        }
        let key = (region, inner);
        self.tables
            .get(&region)
            .and_then(|t| t.body(inner))
            .or_else(|| self.retired_bodies.get(&key).map(|(h, _)| *h))
    }

    pub(crate) fn collider(
        &self,
        region: RegionId,
        inner: ColliderHandle,
    ) -> Option<ColliderHandle> {
        if crate::static_batch::is_batch_index(inner.index()) {
            return Some(inner);
        }
        let key = (region, inner);
        self.tables
            .get(&region)
            .and_then(|t| t.collider(inner))
            .or_else(|| self.retired_colliders.get(&key).map(|(h, _)| *h))
    }

    /// Where a live engine body is: its region and the region's handle.
    pub(crate) fn body_route(&self, body: BodyHandle) -> Option<(RegionId, BodyHandle)> {
        if crate::static_batch::is_batch_index(body.index()) {
            return self
                .batch_region(body.index(), body.generation(), false)
                .map(|r| (r, body));
        }
        self.body_routes.get(body.index(), body.generation())
    }

    /// The handles `body` had in `region` before it left or was destroyed, while the window
    /// still holds them.
    pub(crate) fn former_bodies(
        &self,
        region: RegionId,
        body: BodyHandle,
    ) -> impl Iterator<Item = BodyHandle> + '_ {
        let (lo, hi) = (BodyHandle::new(0, 0), BodyHandle::new(u32::MAX, u32::MAX));
        self.former
            .range((body, region, lo)..=(body, region, hi))
            .map(|(_, _, inner)| *inner)
    }

    /// Where an engine collider is: live first, then retired (a rewound view's collider).
    pub(crate) fn collider_route(
        &self,
        collider: ColliderHandle,
    ) -> Option<(RegionId, ColliderHandle)> {
        if crate::static_batch::is_batch_index(collider.index()) {
            return self
                .batch_region(collider.index(), collider.generation(), true)
                .map(|r| (r, collider));
        }
        self.collider_routes(collider).next()
    }

    /// Every region that has had the collider, with its handle there: the live one first, then
    /// the retired ones still in the window. Static batches are not in it.
    pub(crate) fn collider_routes(
        &self,
        collider: ColliderHandle,
    ) -> impl Iterator<Item = (RegionId, ColliderHandle)> + '_ {
        self.collider_routes
            .get(collider.index(), collider.generation())
            .into_iter()
            .chain(
                self.retired_colliders
                    .iter()
                    .filter(move |(_, (h, _))| *h == collider)
                    .map(|(k, _)| *k),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A paged table against a map, over inserts, removals and handles used again; and what a shared copy of
    /// it holds and costs (PHYS-54).
    #[test]
    fn a_change_to_a_shared_table_copies_one_page() {
        let mut table = ByHandle::<u32>::default();
        let mut want = BTreeMap::new();
        let mut seed = 5u64;
        for k in 0..20_000 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let (index, generation) = ((seed >> 40) as u32 % 1000, (seed >> 60) as u32 % 3);
            if seed >> 63 == 0 {
                table.insert(index, generation, k);
                want.insert(index, (generation, k));
            } else {
                let gone = want.get(&index).filter(|w| w.0 == generation).map(|w| w.1);
                assert_eq!(table.remove(index, generation), gone);
                if gone.is_some() {
                    want.remove(&index);
                }
            }
        }
        let all = |t: &ByHandle<u32>| -> Vec<_> {
            let slots = (0..1100).flat_map(|i| (0..3).map(move |g| (i, g)));
            slots.map(|(i, g)| t.get(i, g)).collect()
        };
        let before = all(&table);
        let slots = (0..1100).flat_map(|i| (0..3).map(move |g| (i, g)));
        for ((i, g), got) in slots.zip(&before) {
            assert_eq!(*got, want.get(&i).filter(|w| w.0 == g).map(|w| w.1));
        }

        let published = table.clone();
        let shared = |t: &ByHandle<u32>| {
            let same =
                t.0.iter()
                    .zip(&published.0)
                    .filter(|(a, b)| Arc::ptr_eq(a, b));
            same.count()
        };
        assert_eq!(shared(&table), 8);
        assert_eq!(table.remove(1050, 0), None);
        assert_eq!(shared(&table), 8, "nothing was there");
        table.insert(300, 7, 1);
        table.insert(301, 7, 2);
        assert_eq!(table.remove(300, 7), Some(1));
        assert_eq!(shared(&table), 7);
        assert_eq!(all(&published), before, "a published copy stays as it was");
    }
}
