//! The rewind buffer: poses of hit-relevant colliders for the last few ticks, and removed
//! hit-relevant cover, for lag-compensated hit checks (physics spec, "Rewind for lag
//! compensation"; PHYS-08).
//!
//! After every [`crate::PhysicsWorld::step`] the world records one slot: the pose of every
//! `hit_relevant` collider on a dynamic or kinematic body, sorted by handle. Shapes and query
//! data are kept once per collider in a side table, not per slot. A static that is removed (or
//! teleported), hit-relevant or not, is kept as removed cover with its removal tick R, the first
//! tick whose state lacks it, until R leaves the window. A static collider attached or teleported
//! inside the window is kept as a changed static with the first tick whose state has its live
//! pose, and a view before that tick leaves the live collider out (PHYS-20).
//!
//! [`RewindBuffer::view_at`] gives an owned [`RewoundView`]: the live static tree (less the
//! statics changed after the view time) plus the rewound hitboxes and the removed cover at the
//! view time, with every [`SceneQuery`] query.
//! The tree over the hitboxes belongs to the interval between two slots and holds each collider
//! at every fraction; it is built the first time a view needs that interval and shared by every
//! view in it. A view interpolates a hitbox only when a query reaches its interval bounds, once
//! (PHYS-19). Removed cover has a small tree of its own, each record with its `[since,
//! removed_at)`, so removing cover never drops the interval trees. Nothing here touches the live
//! world.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, OnceLock};

use euc_kernel::{JobSystem, TickTime};
use euc_math::{Quat, WorldPos};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy};
use rapier3d::parry::shape::SharedShape;

use crate::ball_cast::entry_box;
use crate::convert::mquat;
use crate::query_regions::{RegionPart, RegionParts};
use crate::region::{HandleMaps, RegionGrid, RegionId};
use rapier3d::parry::query::Ray as PRay;

use crate::query::{
    LeafGroups, QueryEntry, QueryFilter, QueryTree, Ray, RayHit, SceneQuery, NO_PART,
};
use crate::types::{
    BodyHandle, BodyKind, ColliderHandle, CollisionLayer, PhysicsError, PhysicsMaterialId,
};

/// What the rewind buffer holds and costs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RewindStats {
    /// Slots in the window.
    pub slots: u32,
    /// Colliders in the newest slot.
    pub colliders: u32,
    /// Removed statics kept for the window.
    pub removed_cover: u32,
    /// Statics attached or teleported inside the window, whose live pose a view before the change
    /// leaves out (PHYS-20).
    pub changed_statics: u32,
    /// Colliders, removed cover and changed statics not recorded because a slot, or the cover
    /// and changed statics together, were at `physics.rewind_max_colliders`, since the buffer was
    /// created. A dropped hitbox cannot be hit in a rewound check; a view sees a dropped changed
    /// static at its live pose.
    pub dropped: u64,
    /// Of `dropped`, the removed cover and changed statics: a dropped removed static is
    /// forgotten (favouring the shooter), a dropped changed one is seen at its live pose (which
    /// can cover falsely). The rest are hitboxes, which favour the target.
    pub dropped_statics: u64,
    /// Slot buffers, side table, removed cover and cached interval trees, by capacity.
    pub memory_bytes: usize,
}

/// One recorded collider pose: local `f32` translation and rotation and its side-table record,
/// 44 bytes.
#[derive(Clone, Copy, Debug)]
struct SlotEntry {
    collider: ColliderHandle,
    t: [f32; 3],
    q: [f32; 4],
    /// The body was teleported or restored since the previous slot: interpolating into this
    /// entry keeps the earlier pose, so no hitbox is swept between the two places.
    jump: bool,
    /// The body moved to another region after this slot's tick (PHYS-06e): the entry ends the
    /// interval before it, and the other region's slot of the same tick starts the next one.
    left: bool,
    /// The collider's side-table record: an index into `RewindBuffer::records`.
    rec: u32,
}

impl SlotEntry {
    fn pose(&self) -> Pose {
        Pose::from_parts(
            Vector::new(self.t[0], self.t[1], self.t[2]),
            Rotation::from_xyzw(self.q[0], self.q[1], self.q[2], self.q[3]),
        )
    }
}

#[derive(Default)]
struct Slot {
    tick: u64,
    /// Shared with the interval trees that read it; written only while it is the newest slot.
    entries: Arc<Vec<SlotEntry>>,
    /// The tree for the interval from this slot to the next one (or this slot alone while it is
    /// the newest).
    interval: OnceLock<Arc<Interval>>,
}

impl Slot {
    fn find(&self, collider: ColliderHandle) -> Option<&SlotEntry> {
        self.entries
            .binary_search_by_key(&collider, |e| e.collider)
            .ok()
            .map(|i| &self.entries[i])
    }
}

/// What a collider's query entry needs besides its pose.
#[derive(Clone)]
pub(crate) struct ColliderRecord {
    pub body: BodyHandle,
    pub kind: BodyKind,
    pub entity: Option<euc_ecs::Entity>,
    pub shape: SharedShape,
    pub layer: CollisionLayer,
    pub sensor: bool,
    pub user_tag: u32,
    pub material: PhysicsMaterialId,
    pub triangle_materials: Option<Arc<[PhysicsMaterialId]>>,
}

#[derive(Clone)]
struct TableEntry {
    collider: ColliderHandle,
    record: Arc<ColliderRecord>,
    /// Radius of the shape's bounding sphere about its local origin.
    radius: f32,
}

/// What changes about a side-table record as ticks pass, apart from the shared table.
#[derive(Clone, Copy)]
struct RecordAge {
    /// The newest slot that holds the collider.
    last_tick: u64,
    /// Whether the record is in use; a free one is in `RewindBuffer::free`.
    live: bool,
}

/// A static collider attached or teleported inside the window: its live pose is in the state
/// from `since` on.
#[derive(Clone, Copy, Debug)]
struct Changed {
    collider: ColliderHandle,
    body: BodyHandle,
    since: u64,
    /// Attached rather than teleported: a restore of the body's state does not undo it.
    attached: bool,
}

struct Cover {
    /// The first tick whose state has this pose: the removal tick of the collider's previous
    /// record, or the tick it was attached at inside the window, or 0. A collider's records
    /// cover disjoint ranges `[since, removed_at)`.
    since: u64,
    /// The first tick whose state lacks it.
    removed_at: u64,
    entry: Arc<QueryEntry>,
    /// The change record this pose had when it was live, which `since` came from. A restore
    /// that brings the pose back puts it back, so views before `since` still leave it out.
    from_change: Option<Changed>,
}

/// Marks a member with no continuous entry in the interval's next slot.
const NO_NEXT: u32 = u32::MAX;

/// The tree for one interval between two slots. Member `i` is the first slot's entry `i`
/// (entries are in handle order); the two slots' entries are shared, not copied, so a view
/// needs nothing else.
struct Interval {
    a: Arc<Vec<SlotEntry>>,
    b: Option<Arc<Vec<SlotEntry>>>,
    /// Per member: its entry in `b` when it is there and continuous, else [`NO_NEXT`].
    next: Vec<u32>,
    /// The side table as it was when the tree was built: member `i`'s record is
    /// `table[a[i].rec]`.
    table: Arc<Vec<TableEntry>>,
    /// One leaf per body.
    bvh: Option<Bvh>,
    groups: LeafGroups,
}

impl Interval {
    fn poses(&self, i: usize) -> (&SlotEntry, Option<&SlotEntry>) {
        let a = &self.a[i];
        let b = match (self.next[i], &self.b) {
            (NO_NEXT, _) | (_, None) => None,
            (j, Some(b)) => b.get(j as usize),
        };
        (a, b)
    }

    /// Member `i` at every fraction: the box around the segment between its two centres,
    /// grown by its bounding radius.
    fn bounds(&self, i: usize) -> Aabb {
        let (a, b) = self.poses(i);
        let ca = Vector::new(a.t[0], a.t[1], a.t[2]);
        let cb = b.map_or(ca, |b| Vector::new(b.t[0], b.t[1], b.t[2]));
        let grow = Vector::splat(self.table[a.rec as usize].radius);
        Aabb::new(ca.min(cb) - grow, ca.max(cb) + grow)
    }

    fn entry(&self, i: usize, fraction: f32) -> QueryEntry {
        let (a, b) = self.poses(i);
        query_entry(
            a.collider,
            &self.table[a.rec as usize].record,
            interpolate(a, b, fraction),
        )
    }

    fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.next.capacity() * size_of::<u32>()
            + self.bvh.as_ref().map_or(0, |b| b.total_memory_size())
            + self.groups.memory_bytes()
    }
}

/// Removed cover in a tree of its own: each record with the ticks it was there.
struct CoverTree {
    entries: Vec<Arc<QueryEntry>>,
    /// `[since, removed_at)` per entry.
    ranges: Vec<(u64, u64)>,
    bvh: Option<Bvh>,
}

impl CoverTree {
    fn at(&self, i: usize, tick: u64) -> Option<&QueryEntry> {
        let (since, removed_at) = *self.ranges.get(i)?;
        (since <= tick && removed_at > tick).then(|| &*self.entries[i])
    }

    fn memory_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.entries.capacity() * size_of::<Arc<QueryEntry>>()
            + self.ranges.capacity() * size_of::<(u64, u64)>()
            + self.bvh.as_ref().map_or(0, |b| b.total_memory_size())
    }
}

/// A rewound view's colliders: the interval's hitboxes, each posed at the view's fraction the
/// first time a query reaches its interval bounds, and the cover there at the view's tick.
pub(crate) struct RewoundEntries {
    interval: Arc<Interval>,
    fraction: f32,
    cells: Box<[OnceLock<QueryEntry>]>,
    cover: Option<Arc<CoverTree>>,
    tick: u64,
    len: usize,
}

impl RewoundEntries {
    fn hit(&self, i: usize) -> &QueryEntry {
        self.cells[i].get_or_init(|| self.interval.entry(i, self.fraction))
    }

    fn members(&self, leaf: u32) -> impl Iterator<Item = usize> + '_ {
        self.interval.groups.leaf(leaf).iter().map(|i| *i as usize)
    }

    pub(crate) fn by_aabb<'a>(
        &'a self,
        aabb: &'a Aabb,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        let hits = self
            .interval
            .bvh
            .iter()
            .flat_map(move |bvh| bvh.intersect_aabb(aabb))
            .flat_map(move |leaf| self.members(leaf))
            // A body's leaf bounds all its hitboxes over the interval: test each member's own
            // interval bounds before posing it, then its posed bounds.
            .filter(move |&i| self.interval.bounds(i).intersects(aabb))
            .map(move |i| self.hit(i))
            .filter(move |e| e.aabb.intersects(aabb));
        let cover = self.cover.iter().flat_map(move |c| {
            c.bvh
                .iter()
                .flat_map(move |bvh| bvh.intersect_aabb(aabb))
                .filter_map(move |i| c.at(i as usize, self.tick))
        });
        hits.chain(cover)
    }

    pub(crate) fn by_ray<'a>(
        &'a self,
        ray: &'a PRay,
        max: f32,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        use rapier3d::parry::query::RayCast;
        let hits = self
            .interval
            .bvh
            .iter()
            .flat_map(move |bvh| bvh.leaves(move |node| node.cast_ray(ray, max) <= max))
            .flat_map(move |leaf| self.members(leaf))
            .filter(move |&i| self.interval.bounds(i).intersects_local_ray(ray, max))
            .map(move |i| self.hit(i))
            .filter(move |e| e.aabb.intersects_local_ray(ray, max));
        let cover = self.cover.iter().flat_map(move |c| {
            c.bvh
                .iter()
                .flat_map(move |bvh| bvh.leaves(move |node| node.cast_ray(ray, max) <= max))
                .filter_map(move |i| c.at(i as usize, self.tick))
        });
        hits.chain(cover)
    }

    pub(crate) fn find(&self, collider: ColliderHandle) -> Option<&QueryEntry> {
        if let Ok(i) = self
            .interval
            .a
            .binary_search_by_key(&collider, |e| e.collider)
            && !self.interval.a[i].left
        {
            return Some(self.hit(i));
        }
        let c = self.cover.as_ref()?;
        (0..c.entries.len())
            .filter(|&i| c.entries[i].collider == collider)
            .find_map(|i| c.at(i, self.tick))
    }

    /// Whether a hitbox or a cover of `body` is in the view: a walk over all of them, for the
    /// rare body with more than one handle in a region's window (PHYS-06e).
    pub(crate) fn holds_body(&self, body: BodyHandle) -> bool {
        let t = &self.interval.table;
        self.interval
            .a
            .iter()
            .any(|e| !e.left && t[e.rec as usize].record.body == body)
            || self.cover.as_ref().is_some_and(|c| {
                (0..c.entries.len())
                    .any(|i| c.entries[i].body == body && c.at(i, self.tick).is_some())
            })
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The box around every hitbox over the whole interval and every removed cover in the
    /// window; `None` when there are none.
    pub(crate) fn bounds(&self) -> Option<Aabb> {
        let a = self.interval.bvh.as_ref().map(|b| b.root_aabb());
        let b = self
            .cover
            .as_ref()
            .and_then(|c| c.bvh.as_ref())
            .map(|b| b.root_aabb());
        match (a, b) {
            (Some(a), Some(b)) => Some(a.merged(&b)),
            (a, b) => a.or(b),
        }
    }
}

/// Recorded poses of hit-relevant colliders for the last `physics.rewind_ticks` ticks, and the
/// removed hit-relevant cover of the same window. Read it through
/// [`crate::PhysicsWorld::rewind`].
pub struct RewindBuffer {
    capacity: usize,
    max_colliders: usize,
    origin: WorldPos,
    slots: VecDeque<Slot>,
    /// Emptied slots, kept for their buffers.
    spare: Vec<Slot>,
    /// The tick the window would start at while it is empty.
    empty_at: u64,
    /// The side table: one record per collider in the window, by index (`SlotEntry::rec`).
    /// Shared with the interval trees, so building one copies nothing per member; written only
    /// when a collider joins the window.
    records: Arc<Vec<TableEntry>>,
    /// Beside each record: when it was last recorded, and whether it is in use.
    ages: Vec<RecordAge>,
    /// Free record indices.
    free: Vec<u32>,
    /// The record of each collider in the window, for a collider new to a slot.
    index: BTreeMap<ColliderHandle, u32>,
    /// Where `push` is in the previous slot's entries: a collider already there takes its
    /// record from it, with no lookup.
    cursor: usize,
    cover: Vec<Cover>,
    /// The tree over `cover`, built when a view first needs it.
    cover_tree: OnceLock<Arc<CoverTree>>,
    /// Statics attached or teleported inside the window, one per collider.
    changed: Vec<Changed>,
    dropped: u64,
    dropped_statics: u64,
    /// The latest tick a dropped static's removal or change took effect, since the buffer was
    /// created (NETC-52).
    last_static_drop: Option<u64>,
    /// A grid world's buffer (PHYS-06d): it records no colliders of its own, only the window's
    /// ticks, and holds each region's buffer between operations.
    regions: Option<Box<RegionBuffers>>,
}

/// Each region's own buffer, in its region's frame and with its region's handles, and the maps
/// a view translates handles with.
struct RegionBuffers {
    grid: RegionGrid,
    subs: BTreeMap<RegionId, SubBuffer>,
    handles: Arc<HandleMaps>,
}

struct SubBuffer {
    /// `None` while lent to its region's world.
    buf: Option<RewindBuffer>,
    /// The region was dropped: the buffer is kept for its window, and a world made again in
    /// that region starts a buffer of its own.
    dropped: bool,
}

impl RewindBuffer {
    pub(crate) fn new(rewind_ticks: u16, max_colliders: u32, origin: WorldPos, tick: u64) -> Self {
        Self {
            capacity: usize::from(rewind_ticks) + 1,
            max_colliders: max_colliders as usize,
            origin,
            slots: VecDeque::new(),
            spare: Vec::new(),
            empty_at: tick + 1,
            records: Arc::new(Vec::new()),
            ages: Vec::new(),
            free: Vec::new(),
            index: BTreeMap::new(),
            cursor: 0,
            cover: Vec::new(),
            cover_tree: OnceLock::new(),
            changed: Vec::new(),
            dropped: 0,
            dropped_statics: 0,
            last_static_drop: None,
            regions: None,
        }
    }

    // ------------------------------------------------------------ regions (PHYS-06d)

    /// Makes this the buffer of a grid world.
    pub(crate) fn hold_regions(&mut self, grid: RegionGrid) {
        self.regions = Some(Box::new(RegionBuffers {
            grid,
            subs: BTreeMap::new(),
            handles: Arc::new(HandleMaps::default()),
        }));
    }

    /// Takes region `id`'s buffer to lend it to the region's world. A dropped region's buffer
    /// is not lent: the world there now is a new one, with a buffer of its own.
    pub(crate) fn lend_region(&mut self, id: RegionId) -> Option<RewindBuffer> {
        let subs = &mut self.regions.as_mut()?.subs;
        let sub = subs.get_mut(&id)?;
        if sub.dropped {
            subs.remove(&id);
            return None;
        }
        sub.buf.take()
    }

    /// Takes back region `id`'s buffer from its live world.
    pub(crate) fn keep_region(&mut self, id: RegionId, buf: RewindBuffer) {
        if let Some(r) = self.regions.as_mut() {
            match r.subs.get_mut(&id) {
                Some(sub) => {
                    sub.buf = Some(buf);
                    sub.dropped = false;
                }
                None => {
                    r.subs.insert(
                        id,
                        SubBuffer {
                            buf: Some(buf),
                            dropped: false,
                        },
                    );
                }
            }
        }
    }

    /// Keeps the buffer of a region whose world was dropped, for its window.
    pub(crate) fn keep_dropped_region(&mut self, id: RegionId, buf: RewindBuffer) {
        if let Some(r) = self.regions.as_mut() {
            r.subs.insert(
                id,
                SubBuffer {
                    buf: Some(buf),
                    dropped: true,
                },
            );
        }
    }

    /// Forgets dropped regions' buffers whose newest slot left the window, and every buffer
    /// of a region `live` no longer has.
    pub(crate) fn forget_regions_before(&mut self, oldest: u64, live: impl Fn(RegionId) -> bool) {
        if let Some(r) = self.regions.as_mut() {
            r.subs.retain(|id, sub| match &sub.buf {
                Some(b) if sub.dropped => b.newest_tick() >= oldest,
                Some(_) => live(*id),
                None => false,
            });
        }
    }

    pub(crate) fn set_region_handles(&mut self, handles: Arc<HandleMaps>) {
        if let Some(r) = self.regions.as_mut() {
            r.handles = handles;
        }
    }

    /// The region buffers that hold slots, in region order.
    fn region_buffers(&self) -> impl Iterator<Item = (RegionId, &RewindBuffer)> + '_ {
        self.regions
            .iter()
            .flat_map(|r| r.subs.iter())
            .filter_map(|(id, s)| s.buf.as_ref().map(|b| (*id, b)))
    }

    /// [`Self::view_at`] on a grid world: one rewound part per region that has a live query
    /// part or a buffer, each the region's own view in its frame.
    fn regions_view_at(
        &self,
        regions: &RegionBuffers,
        live: &RegionParts,
        statics: &SceneQuery,
        view_time: TickTime,
    ) -> Result<RewoundView, PhysicsError> {
        self.index_of(view_time)?;
        let mut ids: Vec<RegionId> = live
            .parts
            .iter()
            .map(|p| p.id)
            .chain(regions.subs.keys().copied())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut parts = Vec::with_capacity(ids.len());
        for id in ids {
            // The region's live statics alone: a view holds no live dynamic collider.
            let mut base = SceneQuery::empty(
                regions.grid.origin(id),
                view_time.tick,
                statics.batch_bucket,
            );
            if let Some(p) = live.part(id) {
                base.statics = Arc::clone(&p.query.statics);
            }
            let sub = regions
                .subs
                .get(&id)
                .and_then(|s| s.buf.as_ref())
                .filter(|b| b.index_of(view_time).is_ok());
            let q = match sub {
                Some(b) => b.view_at(&base, view_time)?.query,
                None => base,
            };
            parts.push(RegionPart::new(id, Arc::new(q), &live.maps).rewound());
        }
        let mut query = SceneQuery::empty(statics.origin, view_time.tick, statics.batch_bucket);
        query.regions = Some(Arc::new(RegionParts {
            grid: regions.grid,
            parts,
            maps: Arc::clone(&live.maps),
        }));
        Ok(RewoundView { query, view_time })
    }

    /// Whether a view at `at` may be wrong because of a static not recorded: a removed or
    /// changed static was dropped (see [`RewindStats::dropped_statics`]) whose removal or
    /// change took effect after `at`, so the view misses the removed one or sees the changed
    /// one at its live pose (NETC-52). Never true while no static has been dropped. A restore
    /// that undoes the drop keeps it counted, which errs toward a degraded view.
    pub fn misses_dropped_static(&self, at: TickTime) -> bool {
        self.last_static_drop
            .is_some_and(|tick| at.as_ticks_f64() < tick as f64)
            || self
                .region_buffers()
                .any(|(_, b)| b.misses_dropped_static(at))
    }

    /// The oldest tick in the window. While the buffer is empty this is `newest_tick() + 1`.
    pub fn oldest_tick(&self) -> u64 {
        self.slots.front().map_or(self.empty_at, |s| s.tick)
    }

    /// The newest tick in the window: the state the live query published after that step.
    pub fn newest_tick(&self) -> u64 {
        self.slots
            .back()
            .map_or(self.empty_at.wrapping_sub(1), |s| s.tick)
    }

    pub fn stats(&self) -> RewindStats {
        use std::mem::size_of;
        // An `Arc`'s allocation adds two reference counts to what it holds.
        const ARC: usize = 16;
        let slots: usize = self
            .slots
            .iter()
            .chain(&self.spare)
            .map(|s| {
                let tree = s.interval.get().map_or(0, |i| i.memory_bytes() + ARC);
                s.entries.capacity() * size_of::<SlotEntry>() + ARC + tree
            })
            .sum::<usize>()
            + (self.slots.capacity() + self.spare.capacity()) * size_of::<Slot>();
        // B-tree nodes fill about half when handles arrive in order: two entry slots each.
        let table = ARC
            + self.records.capacity()
                * (size_of::<TableEntry>() + size_of::<ColliderRecord>() + ARC)
            + self.ages.capacity() * size_of::<RecordAge>()
            + self.free.capacity() * size_of::<u32>()
            + self.index.len() * size_of::<(ColliderHandle, u32)>() * 2;
        // Each removed cover keeps its query entry behind an `Arc`.
        let cover = self.cover.capacity() * size_of::<Cover>()
            + self.cover.len() * (size_of::<QueryEntry>() + ARC)
            + self.cover_tree.get().map_or(0, |t| t.memory_bytes() + ARC)
            + self.changed.capacity() * size_of::<Changed>();
        let mut stats = RewindStats {
            slots: self.slots.len() as u32,
            colliders: self
                .slots
                .back()
                .map_or(0, |s| s.entries.iter().filter(|e| !e.left).count() as u32),
            removed_cover: self.cover.len() as u32,
            changed_statics: self.changed.len() as u32,
            dropped: self.dropped,
            dropped_statics: self.dropped_statics,
            memory_bytes: slots + table + cover,
        };
        // A grid world's buffer counts its regions' (PHYS-06d); its own slots hold nothing.
        for (_, b) in self.region_buffers() {
            let r = b.stats();
            stats.colliders += r.colliders;
            stats.removed_cover += r.removed_cover;
            stats.changed_statics += r.changed_statics;
            stats.dropped += r.dropped;
            stats.dropped_statics += r.dropped_statics;
            stats.memory_bytes += r.memory_bytes;
        }
        stats
    }

    // ------------------------------------------------------------- recording

    /// Starts the slot for `tick`, the world's tick after a step. The window stays contiguous:
    /// a tick that does not follow the newest slot clears it first.
    pub(crate) fn begin(&mut self, tick: u64) {
        if self.slots.back().is_some_and(|s| s.tick + 1 != tick) {
            self.clear(tick);
        }
        let expected = self.slots.back().map_or(0, |s| s.entries.len());
        let mut slot = if self.slots.len() >= self.capacity {
            self.slots.pop_front().unwrap_or_default()
        } else {
            self.spare.pop().unwrap_or_default()
        };
        slot.tick = tick;
        // Its old interval tree shares its entries; drop it before writing them.
        slot.interval = OnceLock::new();
        let entries = Arc::make_mut(&mut slot.entries);
        entries.clear();
        entries.reserve_exact(expected.min(self.max_colliders));
        self.cursor = 0;
        // The previous newest slot's interval now has a next slot.
        if let Some(prev) = self.slots.back_mut() {
            prev.interval = OnceLock::new();
        }
        self.slots.push_back(slot);
        self.evict();
    }

    /// Adds a collider's pose to the slot [`RewindBuffer::begin`] started. Colliders must come
    /// in handle order; past the budget they are dropped and counted. `record` is called only
    /// for a collider new to the window; a collider it gives no record for is not recorded.
    pub(crate) fn push(
        &mut self,
        collider: ColliderHandle,
        pose: &Pose,
        jump: bool,
        record: impl FnOnce() -> Option<ColliderRecord>,
    ) {
        let n = self.slots.len();
        let Some(slot) = self.slots.back() else {
            return;
        };
        if slot.entries.len() >= self.max_colliders {
            self.dropped += 1;
            return;
        }
        let tick = slot.tick;
        // A collider in the previous slot takes its record from there: both are in handle
        // order, so the cursor only moves forward.
        let mut rec = None;
        if n >= 2 {
            let prev = &self.slots[n - 2].entries;
            while prev.get(self.cursor).is_some_and(|e| e.collider < collider) {
                self.cursor += 1;
            }
            rec = prev
                .get(self.cursor)
                .filter(|e| e.collider == collider)
                .map(|e| e.rec);
        }
        let rec = match rec.or_else(|| self.index.get(&collider).copied()) {
            Some(rec) => rec,
            None => match record() {
                Some(record) => self.insert_record(collider, record),
                None => return,
            },
        };
        if let Some(e) = self.ages.get_mut(rec as usize) {
            e.last_tick = tick;
        }
        let r = pose.rotation;
        if let Some(slot) = self.slots.back_mut() {
            Arc::make_mut(&mut slot.entries).push(SlotEntry {
                collider,
                t: [pose.translation.x, pose.translation.y, pose.translation.z],
                q: [r.x, r.y, r.z, r.w],
                jump,
                left: false,
                rec,
            });
        }
    }

    /// The collider's body moves to another region before the next step (PHYS-06e): its entry in
    /// the slot for `tick`, the newest, no longer starts an interval here. Gives the recorded
    /// pose and what [`Self::arrive`] needs; `None` when that slot does not hold it.
    pub(crate) fn leave(
        &mut self,
        collider: ColliderHandle,
        tick: u64,
    ) -> Option<(Pose, ColliderRecord)> {
        let slot = self.slots.back_mut().filter(|s| s.tick == tick)?;
        let i = slot
            .entries
            .binary_search_by_key(&collider, |e| e.collider)
            .ok()?;
        slot.interval = OnceLock::new();
        let e = &mut Arc::make_mut(&mut slot.entries)[i];
        e.left = true;
        Some((e.pose(), (*self.records[e.rec as usize].record).clone()))
    }

    /// The other half of [`Self::leave`]: the collider under its new handle joins this region's
    /// slot for `tick` at the pose the old one recorded, in this region's frame, so a view
    /// between `tick` and the next slot interpolates as if the body had always been here.
    pub(crate) fn arrive(
        &mut self,
        collider: ColliderHandle,
        tick: u64,
        pose: &Pose,
        record: ColliderRecord,
    ) {
        if self.slots.back().is_none_or(|s| s.tick != tick) {
            self.begin(tick);
        }
        let Some(slot) = self.slots.back() else {
            return;
        };
        let Err(at) = slot.entries.binary_search_by_key(&collider, |e| e.collider) else {
            return;
        };
        if slot.entries.len() >= self.max_colliders {
            self.dropped += 1;
            return;
        }
        let rec = self.insert_record(collider, record);
        self.ages[rec as usize].last_tick = tick;
        let r = pose.rotation;
        if let Some(slot) = self.slots.back_mut() {
            slot.interval = OnceLock::new();
            Arc::make_mut(&mut slot.entries).insert(
                at,
                SlotEntry {
                    collider,
                    t: [pose.translation.x, pose.translation.y, pose.translation.z],
                    q: [r.x, r.y, r.z, r.w],
                    jump: false,
                    left: false,
                    rec,
                },
            );
        }
    }

    /// The records of `body`'s colliders name `to` where they named `from`
    /// ([`crate::PhysicsWorld::rebind_entity`]), in every slot of the window: a slot holds
    /// poses and reads the entity from this table.
    pub(crate) fn rebind(&mut self, body: BodyHandle, from: euc_ecs::Entity, to: euc_ecs::Entity) {
        if !self
            .records
            .iter()
            .any(|e| e.record.body == body && e.record.entity == Some(from))
        {
            return;
        }
        for e in Arc::make_mut(&mut self.records) {
            if e.record.body == body && e.record.entity == Some(from) {
                Arc::make_mut(&mut e.record).entity = Some(to);
            }
        }
        // A tree built before shares the old table.
        self.drop_trees();
    }

    fn insert_record(&mut self, collider: ColliderHandle, record: ColliderRecord) -> u32 {
        let local = record.shape.compute_local_aabb();
        let radius = local.mins.abs().max(local.maxs.abs()).length();
        let entry = TableEntry {
            collider,
            record: Arc::new(record),
            radius,
        };
        let age = RecordAge {
            last_tick: 0,
            live: true,
        };
        // Copies the table only while an interval tree still shares it.
        let records = Arc::make_mut(&mut self.records);
        let rec = match self.free.pop() {
            Some(rec) => {
                records[rec as usize] = entry;
                self.ages[rec as usize] = age;
                rec
            }
            None => {
                records.push(entry);
                self.ages.push(age);
                (records.len() - 1) as u32
            }
        };
        self.index.insert(collider, rec);
        rec
    }

    /// Keeps a removed static, at its last pose, until `removed_at` leaves the window. A static
    /// changed inside the window is cover only from its change on, and is no longer changed.
    pub(crate) fn remove_cover(&mut self, entry: QueryEntry, removed_at: u64) {
        let changed = self
            .changed
            .iter()
            .position(|c| c.collider == entry.collider);
        let since = self
            .cover
            .iter()
            .filter(|c| c.entry.collider == entry.collider)
            .map(|c| c.removed_at)
            .chain(changed.map(|i| self.changed[i].since))
            .max()
            .unwrap_or(0);
        let from_change = changed.map(|i| self.changed.swap_remove(i));
        // Removed twice in one tick, or in the tick it came: the state never held this pose.
        if since >= removed_at {
            return;
        }
        if self.cover.len() + self.changed.len() >= self.max_colliders {
            self.dropped += 1;
            self.dropped_statics += 1;
            self.note_static_drop(removed_at);
            return;
        }
        self.cover.push(Cover {
            since,
            removed_at,
            entry: Arc::new(entry),
            from_change,
        });
        self.cover_tree = OnceLock::new();
    }

    /// [`Self::remove_cover`] for many colliders at once, each at most once in `entries`: one
    /// pass over the kept records instead of one for each collider (PHYS-13a).
    pub(crate) fn remove_covers(&mut self, entries: Vec<QueryEntry>, removed_at: u64) {
        if entries.len() < 4 {
            for e in entries {
                self.remove_cover(e, removed_at);
            }
            return;
        }
        let mut known: BTreeMap<ColliderHandle, (u64, Option<Changed>)> =
            entries.iter().map(|e| (e.collider, (0, None))).collect();
        for c in &self.cover {
            if let Some(k) = known.get_mut(&c.entry.collider) {
                k.0 = k.0.max(c.removed_at);
            }
        }
        self.changed.retain(|c| match known.get_mut(&c.collider) {
            Some(k) => {
                *k = (k.0.max(c.since), Some(*c));
                false
            }
            None => true,
        });
        for entry in entries {
            let (since, from_change) = known[&entry.collider];
            if since >= removed_at {
                continue;
            }
            if self.cover.len() + self.changed.len() >= self.max_colliders {
                self.dropped += 1;
                self.dropped_statics += 1;
                self.note_static_drop(removed_at);
                continue;
            }
            self.cover.push(Cover {
                since,
                removed_at,
                entry: Arc::new(entry),
                from_change,
            });
        }
        self.cover_tree = OnceLock::new();
    }

    /// [`Self::change_static`] for colliders `body` gets now, whose handles no record can hold
    /// yet, without looking for one (PHYS-13a).
    pub(crate) fn new_statics(
        &mut self,
        body: BodyHandle,
        colliders: &[ColliderHandle],
        since: u64,
    ) {
        if since <= self.oldest_tick() {
            return;
        }
        for c in colliders {
            if self.cover.len() + self.changed.len() >= self.max_colliders {
                self.dropped += 1;
                self.dropped_statics += 1;
                self.note_static_drop(since);
                continue;
            }
            self.changed.push(Changed {
                collider: *c,
                body,
                since,
                attached: true,
            });
        }
    }

    fn note_static_drop(&mut self, tick: u64) {
        self.last_static_drop = Some(self.last_static_drop.map_or(tick, |t| t.max(tick)));
    }

    /// Records a static collider attached (`attached`) or teleported whose live pose is in the
    /// state from `since` on, so a view before `since` leaves it out. A change no view can come
    /// before (at or before the oldest tick) is not kept.
    pub(crate) fn change_static(
        &mut self,
        collider: ColliderHandle,
        body: BodyHandle,
        since: u64,
        attached: bool,
    ) {
        if since <= self.oldest_tick() {
            return;
        }
        if let Some(c) = self.changed.iter_mut().find(|c| c.collider == collider) {
            c.since = since;
            c.attached &= attached;
            return;
        }
        if self.cover.len() + self.changed.len() >= self.max_colliders {
            self.dropped += 1;
            self.dropped_statics += 1;
            self.note_static_drop(since);
            return;
        }
        self.changed.push(Changed {
            collider,
            body,
            since,
            attached,
        });
    }

    /// After a restore to `tick`: drops newer slots, clears the window unless it holds `tick - 1`
    /// or `tick`, drops the slot at `tick` (the caller records it again from the restored
    /// world), and drops cover whose removal the restore undid: a removal after `tick` whose
    /// collider the restore brought back (`undone`), and changed statics whose change after
    /// `tick` the restore undid (`undone_change`: body, collider, attached). Cover whose removal
    /// is undone and whose pose came from a change after the oldest tick puts that change back,
    /// so a static built inside the window, then moved or removed, and restored to between the
    /// two is still left out of views before it was built. Side-table records of colliders that are
    /// not in the newest remaining slot and were seen at or after `tick` are forgotten, so a
    /// handle reused after the restore gets its own record.
    pub(crate) fn restore(
        &mut self,
        tick: u64,
        undone: impl Fn(&QueryEntry) -> bool,
        undone_change: impl Fn(BodyHandle, ColliderHandle, bool) -> bool,
    ) {
        while self.slots.back().is_some_and(|s| s.tick >= tick) {
            if let Some(slot) = self.slots.pop_back() {
                self.spare.push(slot);
            }
        }
        if self.slots.back().is_some_and(|s| s.tick + 1 != tick) {
            self.clear(tick);
        }
        if self.slots.is_empty() {
            self.empty_at = tick;
        }
        let oldest = self.oldest_tick();
        let mut back = Vec::new();
        self.cover.retain(|c| {
            let keep = c.removed_at <= tick || !undone(&c.entry);
            if !keep
                && let Some(change) = c.from_change
                && c.since <= tick
                && c.since > oldest
            {
                back.push(Changed {
                    since: c.since,
                    ..change
                });
            }
            keep
        });
        self.cover_tree = OnceLock::new();
        self.changed
            .retain(|c| c.since <= tick || !undone_change(c.body, c.collider, c.attached));
        // After the undone changes are gone: a pose brought back is its collider's record.
        for change in back {
            self.changed.retain(|c| c.collider != change.collider);
            self.changed.push(change);
        }
        // A forgotten record leaves the index, so a reused handle gets a record of its own, but
        // stays in the table until older slots that hold it leave the window.
        let newest = self.slots.back();
        for (rec, (e, age)) in self.records.iter().zip(&mut self.ages).enumerate() {
            if !age.live || age.last_tick < tick {
                continue;
            }
            let kept = newest.is_some_and(|s| s.find(e.collider).is_some());
            age.last_tick = tick.saturating_sub(1);
            if !kept && self.index.get(&e.collider) == Some(&(rec as u32)) {
                self.index.remove(&e.collider);
            }
        }
        self.drop_trees();
    }

    fn clear(&mut self, tick: u64) {
        while let Some(slot) = self.slots.pop_back() {
            self.spare.push(slot);
        }
        self.empty_at = tick;
        self.evict();
    }

    fn drop_trees(&mut self) {
        for slot in &mut self.slots {
            slot.interval = OnceLock::new();
        }
    }

    /// Forgets side-table records and cover that left the window.
    fn evict(&mut self) {
        let oldest = self.oldest_tick();
        for (rec, (e, age)) in self.records.iter().zip(&mut self.ages).enumerate() {
            if age.live && age.last_tick < oldest {
                age.live = false;
                self.free.push(rec as u32);
                if self.index.get(&e.collider) == Some(&(rec as u32)) {
                    self.index.remove(&e.collider);
                }
            }
        }
        let before = self.cover.len();
        self.cover.retain(|c| c.removed_at > oldest);
        if self.cover.len() != before {
            self.cover_tree = OnceLock::new();
        }
        self.changed.retain(|c| c.since > oldest);
    }

    // -------------------------------------------------------------- querying

    /// The slot index of a valid view time, or `RewindOutOfRange`.
    fn index_of(&self, view_time: TickTime) -> Result<usize, PhysicsError> {
        let (oldest, newest) = (self.oldest_tick(), self.newest_tick());
        let out = || PhysicsError::RewindOutOfRange {
            requested: view_time,
            oldest,
            newest,
        };
        let f = view_time.fraction;
        if self.slots.is_empty() || !f.is_finite() || !(0.0..1.0).contains(&f) {
            return Err(out());
        }
        let t = view_time.tick;
        let inside = oldest <= t && (t < newest || (t == newest && f == 0.0));
        if !inside {
            return Err(out());
        }
        Ok((t - oldest) as usize)
    }

    /// Where a recorded collider was at `view_time`, in world space. `None` for a collider not
    /// recorded then, or a time outside the window.
    pub fn pose_at(
        &self,
        collider: ColliderHandle,
        view_time: TickTime,
    ) -> Option<(WorldPos, Quat)> {
        if let Some(r) = &self.regions {
            // A body that changed region (PHYS-06e) was recorded under another handle there.
            return r
                .handles
                .collider_routes(collider)
                .find_map(|(id, inner)| r.subs.get(&id)?.buf.as_ref()?.pose_at(inner, view_time));
        }
        let i = self.index_of(view_time).ok()?;
        let a = self.slots[i].find(collider).filter(|e| !e.left)?;
        let b = self.slots.get(i + 1).and_then(|s| s.find(collider));
        let pose = interpolate(a, b, view_time.fraction);
        Some((
            self.origin.offset(crate::convert::m3(pose.translation)),
            mquat(pose.rotation),
        ))
    }

    /// Whether a recorded collider was put where it was at `tick`, by a teleport or a restore, and
    /// did not get there from where it was a tick before. `None` for one not recorded then.
    pub fn put_at(&self, collider: ColliderHandle, tick: u64) -> Option<bool> {
        if let Some(r) = &self.regions {
            return r
                .handles
                .collider_routes(collider)
                .find_map(|(id, inner)| r.subs.get(&id)?.buf.as_ref()?.put_at(inner, tick));
        }
        let i = self.index_of(TickTime::new(tick, 0.0)).ok()?;
        let entry = self.slots[i].find(collider).filter(|e| !e.left)?;
        Some(entry.jump)
    }

    /// [`crate::PhysicsWorld::carry_recorded`] in the newest slot.
    /// `collider` is a handle of region `id`'s world in a grid.
    pub(crate) fn carry(
        &mut self,
        id: Option<RegionId>,
        collider: ColliderHandle,
        from: (WorldPos, Quat),
        to: (WorldPos, Quat),
    ) -> bool {
        if let (Some(r), Some(id)) = (&mut self.regions, id) {
            let tick = self.slots.back().map(|s| s.tick);
            let buf = r.subs.get_mut(&id).and_then(|sub| sub.buf.as_mut());
            return buf.is_some_and(|buf| {
                buf.slots.back().map(|s| s.tick) == tick && buf.carry(None, collider, from, to)
            });
        }
        let n = self.slots.len();
        let Some(newest) = self.slots.back_mut() else {
            return false;
        };
        let Ok(i) = newest
            .entries
            .binary_search_by_key(&collider, |e| e.collider)
        else {
            return false;
        };
        if newest.entries[i].left {
            return false;
        }
        // The trees that read the entries go first, so nothing is copied.
        newest.interval = OnceLock::new();
        if n > 1 {
            self.slots[n - 2].interval = OnceLock::new();
        }
        let Some(newest) = self.slots.back_mut() else {
            return false;
        };
        let e = &mut Arc::make_mut(&mut newest.entries)[i];
        // About where the carrier was, so that nothing is lost far from the origin.
        let turn = to.1 * from.1.inverse();
        let was = e.pose();
        let from = from.0.relative_to(self.origin);
        let arm = turn.rotate(crate::convert::m3(was.translation) - from);
        let t = to.0.relative_to(self.origin) + arm;
        let q = (turn * mquat(was.rotation)).normalize_or_identity();
        (e.t, e.q) = ([t.x, t.y, t.z], [q.x, q.y, q.z, q.w]);
        true
    }

    /// A read-only view at `view_time`: the hit-relevant colliders where they were, the removed
    /// cover that was still there, and the current static world from `statics` (normally
    /// [`crate::PhysicsWorld::query`]). Every [`SceneQuery`] query works on it. A time outside
    /// `[oldest_tick(), newest_tick()]` (with fraction 0 at the newest tick), or a fraction
    /// that is not finite and in `[0, 1)`, is `RewindOutOfRange`.
    ///
    /// Live dynamic colliders that are not hit-relevant (props) are not in a view: use the live
    /// query for them. A static attached or teleported after `view_time` inside the window is
    /// left out at its live pose (and a teleported one is in it at its old pose, as cover); past
    /// `physics.rewind_max_colliders` such changes are dropped and the view sees the live pose.
    pub fn view_at(
        &self,
        statics: &SceneQuery,
        view_time: TickTime,
    ) -> Result<RewoundView, PhysicsError> {
        if let (Some(regions), Some(live)) = (&self.regions, &statics.regions) {
            return self.regions_view_at(regions, live, statics, view_time);
        }
        debug_assert_eq!(
            statics.origin(),
            self.origin,
            "rewind views use the world origin"
        );
        let i = self.index_of(view_time)?;
        let interval = Arc::clone(
            self.slots[i]
                .interval
                .get_or_init(|| Arc::new(self.build_interval(i))),
        );
        let tick = view_time.tick;
        let cover = (!self.cover.is_empty())
            .then(|| Arc::clone(self.cover_tree.get_or_init(|| Arc::new(self.build_cover()))));
        let n = interval.a.len();
        let len = interval.groups.items.len()
            + self
                .cover
                .iter()
                .filter(|c| c.since <= tick && c.removed_at > tick)
                .count();
        let entries = RewoundEntries {
            cells: (0..n).map(|_| OnceLock::new()).collect(),
            interval,
            fraction: view_time.fraction,
            cover,
            tick,
            len,
        };
        // Statics whose live pose came after the view: none, unless a static changed in the
        // window, so the live tree is shared as it is.
        let mut hidden: Vec<ColliderHandle> = self
            .changed
            .iter()
            .filter(|c| c.since > tick)
            .map(|c| c.collider)
            .collect();
        let live = if hidden.is_empty() {
            Arc::clone(&statics.statics)
        } else {
            hidden.sort_unstable();
            Arc::new(QueryTree::masked(Arc::clone(&statics.statics), hidden))
        };
        Ok(RewoundView {
            query: SceneQuery {
                origin: statics.origin,
                tick,
                statics: live,
                dynamics: Arc::new(QueryTree::rewound(entries)),
                moves: crate::query::no_moves(),
                batch_bucket: statics.batch_bucket,
                regions: None,
            },
            view_time,
        })
    }

    /// [`RewindBuffer::view_at`] followed by [`SceneQuery::batch_raycast`].
    pub fn rewound_batch_raycast(
        &self,
        jobs: &JobSystem,
        statics: &SceneQuery,
        view_time: TickTime,
        rays: &[Ray],
        filter: &QueryFilter,
        out: &mut [Option<RayHit>],
    ) -> Result<(), PhysicsError> {
        let view = self.view_at(statics, view_time)?;
        view.batch_raycast(jobs, rays, filter, out);
        Ok(())
    }

    /// The tree for the interval from slot `i` to slot `i + 1`: every collider in slot `i`,
    /// bounded by the box around the segment between its two centres grown by its bounding
    /// radius, one leaf per body.
    fn build_interval(&self, i: usize) -> Interval {
        let a = Arc::clone(&self.slots[i].entries);
        let b = self.slots.get(i + 1).map(|s| Arc::clone(&s.entries));
        let n = a.len();
        let mut next = Vec::with_capacity(n);
        let mut keys: Vec<(u64, u32)> = Vec::with_capacity(n);
        let mut j = 0usize;
        for (ai, ea) in a.iter().enumerate() {
            let mut k = NO_NEXT;
            if let Some(b) = &b {
                while b.get(j).is_some_and(|e| e.collider < ea.collider) {
                    j += 1;
                }
                if b.get(j)
                    .is_some_and(|e| e.collider == ea.collider && !e.jump)
                {
                    k = j as u32;
                }
            }
            next.push(k);
            // It moved to another region, whose tree has it for this interval.
            if ea.left {
                continue;
            }
            // Every recorded collider has a live record while it is in the window.
            let e = &self.records[ea.rec as usize];
            keys.push((e.record.body.to_bits(), ai as u32));
        }
        let mut interval = Interval {
            a,
            b,
            next,
            table: Arc::clone(&self.records),
            bvh: None,
            groups: LeafGroups::default(),
        };
        // Leaves: one per body, in body order, holding member indices in handle order. A body's
        // colliders usually have consecutive handles, so the keys are often in order already.
        if !keys.is_sorted() {
            keys.sort_unstable();
        }
        let mut groups = LeafGroups {
            starts: Vec::new(),
            items: Vec::with_capacity(n),
        };
        let mut boxes: Vec<Aabb> = Vec::new();
        let mut body = None;
        for (key, m) in keys {
            let bounds = interval.bounds(m as usize);
            if body == Some(key) {
                if let Some(last) = boxes.last_mut() {
                    *last = last.merged(&bounds);
                }
            } else {
                body = Some(key);
                groups.starts.push(groups.items.len() as u32);
                boxes.push(bounds);
            }
            groups.items.push(m);
        }
        groups.starts.push(groups.items.len() as u32);
        interval.bvh = (!boxes.is_empty())
            .then(|| Bvh::from_iter(BvhBuildStrategy::Binned, boxes.into_iter().enumerate()));
        interval.groups = groups;
        interval
    }

    /// The tree over every removed cover in the window, one leaf each.
    fn build_cover(&self) -> CoverTree {
        let entries: Vec<Arc<QueryEntry>> =
            self.cover.iter().map(|c| Arc::clone(&c.entry)).collect();
        let ranges = self.cover.iter().map(|c| (c.since, c.removed_at)).collect();
        let bvh = (!entries.is_empty()).then(|| {
            Bvh::from_iter(
                BvhBuildStrategy::Binned,
                entries.iter().enumerate().map(|(i, e)| (i, e.aabb)),
            )
        });
        CoverTree {
            entries,
            ranges,
            bvh,
        }
    }
}

fn query_entry(collider: ColliderHandle, r: &ColliderRecord, pose: Pose) -> QueryEntry {
    QueryEntry {
        collider,
        body: r.body,
        kind: r.kind,
        entity: r.entity,
        aabb: entry_box(&*r.shape, &pose),
        shape: r.shape.clone(),
        pose,
        layer: r.layer,
        sensor: r.sensor,
        user_tag: r.user_tag,
        material: r.material,
        triangle_materials: r.triangle_materials.clone(),
        hit_relevant: true,
        // Rewound entries answer hit checks only; no character moves against them.
        character: false,
        contacts: crate::CharacterContacts::default(),
        part: NO_PART,
    }
}

/// The pose between `a` (at fraction 0) and `b` (at fraction 1). With no continuous `b` the
/// pose stays at `a`.
fn interpolate(a: &SlotEntry, b: Option<&SlotEntry>, f: f32) -> Pose {
    let Some(b) = b.filter(|b| !b.jump && f != 0.0) else {
        return a.pose();
    };
    let t = [
        a.t[0] + (b.t[0] - a.t[0]) * f,
        a.t[1] + (b.t[1] - a.t[1]) * f,
        a.t[2] + (b.t[2] - a.t[2]) * f,
    ];
    let quat = |q: [f32; 4]| Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    };
    let q = quat(a.q).slerp(quat(b.q), f);
    Pose::from_parts(
        Vector::new(t[0], t[1], t[2]),
        Rotation::from_xyzw(q.x, q.y, q.z, q.w),
    )
}

/// A read-only world at a past view time: the live static tree, shared by `Arc`, and the
/// rewound hit-relevant colliders and removed cover. Owned, so it can go to a job or be kept
/// past the tick (keep it briefly: it holds the static tree alive). It derefs to [`SceneQuery`],
/// so every query works on it; its `tick()` is the view time's tick and its `body_move()` is
/// always `None`. A static teleported after the view time is in it at its old pose, as cover,
/// and its live pose is left out.
#[derive(Clone)]
pub struct RewoundView {
    query: SceneQuery,
    view_time: TickTime,
}

impl RewoundView {
    pub fn view_time(&self) -> TickTime {
        self.view_time
    }
}

impl std::ops::Deref for RewoundView {
    type Target = SceneQuery;

    fn deref(&self) -> &SceneQuery {
        &self.query
    }
}

impl std::fmt::Debug for RewindBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RewindBuffer")
            .field("oldest_tick", &self.oldest_tick())
            .field("newest_tick", &self.newest_tick())
            .field("stats", &self.stats())
            .finish()
    }
}

impl std::fmt::Debug for RewoundView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RewoundView")
            .field("view_time", &self.view_time)
            .field("colliders", &self.query.collider_count())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use euc_kernel::{JobSystem, TickTime};
    use euc_math::{DVec3, Quat, Vec3, WorldPos};

    use super::*;
    use crate::{BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, ShapeRef};

    fn wp(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    /// The same view with every entry posed up front and a tree over each entry: what views
    /// were before PHYS-19.
    fn eager(buf: &RewindBuffer, statics: &SceneQuery, t: TickTime) -> SceneQuery {
        let i = buf.index_of(t).unwrap();
        let interval = buf.build_interval(i);
        let mut entries: Vec<QueryEntry> = (0..interval.a.len())
            .map(|m| interval.entry(m, t.fraction))
            .collect();
        entries.extend(
            buf.cover
                .iter()
                .filter(|c| c.since <= t.tick && c.removed_at > t.tick)
                .map(|c| QueryEntry::clone(&c.entry)),
        );
        SceneQuery {
            origin: statics.origin,
            tick: t.tick,
            statics: Arc::clone(&statics.statics),
            dynamics: Arc::new(QueryTree::new(entries)),
            moves: crate::query::no_moves(),
            batch_bucket: statics.batch_bucket,
            regions: None,
        }
    }

    #[test]
    fn a_lazy_view_hits_what_an_eager_one_does() {
        let jobs = JobSystem::new(0);
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            rewind_ticks: 32,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        // Turning players of cuboid hitboxes, so rotation shows in every hit.
        let mut bodies = Vec::new();
        for p in 0..8 {
            let body = w
                .create_body(&BodyDesc::kinematic(wp(f64::from(p) * 3.0, 0.0, 0.0)))
                .unwrap();
            for b in 0..6 {
                w.attach_collider(
                    body,
                    &ColliderDesc {
                        hit_relevant: true,
                        local: euc_math::Transform {
                            translation: Vec3::new(0.4, 0.3 * b as f32, 0.0),
                            ..euc_math::Transform::IDENTITY
                        },
                        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.3, 0.1, 0.05)))
                    },
                )
                .unwrap();
            }
            bodies.push(body);
        }
        // Hit-relevant walls, half of them removed mid-window: removed cover.
        let walls: Vec<_> = (0..6)
            .map(|k| {
                let body = w
                    .create_body(&BodyDesc::new(
                        crate::BodyKind::Static,
                        wp(f64::from(k) * 4.0, 0.5, 4.0),
                    ))
                    .unwrap();
                w.attach_collider(
                    body,
                    &ColliderDesc {
                        hit_relevant: true,
                        ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 1.0, 0.2)))
                    },
                )
                .unwrap();
                body
            })
            .collect();
        for t in 1..=40u64 {
            for (p, body) in bodies.iter().enumerate() {
                let x = p as f64 * 3.0 + 0.05 * t as f64;
                let turn = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.2 * t as f32);
                w.set_kinematic_target(*body, wp(x, 0.0, 0.0), turn)
                    .unwrap();
            }
            if t == 25 {
                for wall in walls.iter().step_by(2) {
                    w.destroy_body(*wall).unwrap();
                }
            }
            w.step(&jobs, 1.0 / 60.0);
        }
        let live = w.query();
        let buf = w.rewind().unwrap();
        let (oldest, newest) = (buf.oldest_tick(), buf.newest_tick());
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let filter = QueryFilter::default();
        let mut hits = 0;
        for v in 0..20u64 {
            let tick = oldest + v * (newest - oldest) / 20;
            let t = TickTime::new(tick, next() * 0.999);
            let view = buf.view_at(&live, t).unwrap();
            let reference = eager(buf, &live, t);
            assert_eq!(view.collider_count(), reference.collider_count());
            for _ in 0..1000 {
                let from = wp(
                    f64::from(next() * 30.0 - 3.0),
                    f64::from(next() * 2.0 - 0.5),
                    -5.0,
                );
                let dir = Vec3::new(next() - 0.5, next() * 0.4 - 0.2, 1.0).normalize_or_zero();
                let ray = Ray::new(from, dir, 20.0);
                let (a, b) = (
                    view.raycast(&ray, &filter),
                    reference.raycast(&ray, &filter),
                );
                assert_eq!(a, b, "view {t:?}, ray {ray:?}");
                hits += usize::from(a.is_some());
            }
        }
        assert!(hits > 2000, "{hits} hits");
    }

    /// Recording one slot at 16 clients of 20 hitboxes, with no step around it (PHYS-19).
    #[test]
    #[ignore = "a benchmark"]
    fn bench_rewind_record_320() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        let jobs = JobSystem::new(0);
        let mut w = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            gravity: Vec3::ZERO,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        for p in 0..16 {
            let body = w
                .create_body(&BodyDesc::kinematic(wp(f64::from(p), 0.0, 0.0)))
                .unwrap();
            for b in 0..20 {
                w.attach_collider(
                    body,
                    &ColliderDesc {
                        hit_relevant: true,
                        local: euc_math::Transform {
                            translation: Vec3::new(0.0, 0.1 * b as f32, 0.0),
                            ..euc_math::Transform::IDENTITY
                        },
                        ..ColliderDesc::new(ShapeRef::sphere(0.12))
                    },
                )
                .unwrap();
            }
        }
        w.step(&jobs, 1.0 / 60.0);
        for _ in 0..40 {
            w.record_rewind_next();
        }
        euc_verify_harness::bench::measure("euc_physics::bench_rewind_record_320", || {
            w.record_rewind_next();
        });
        assert_eq!(w.rewind().unwrap().stats().colliders, 320);
    }
}
