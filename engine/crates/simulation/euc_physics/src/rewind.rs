//! The rewind buffer: poses of hit-relevant colliders for the last few ticks, and removed
//! hit-relevant cover, for lag-compensated hit checks (physics spec, "Rewind for lag
//! compensation"; PHYS-08).
//!
//! After every [`crate::PhysicsWorld::step`] the world records one slot: the pose of every
//! `hit_relevant` collider on a dynamic or kinematic body, sorted by handle. Shapes and query
//! data are kept once per collider in a side table, not per slot. A hit-relevant static that is
//! removed (or teleported) is kept as removed cover with its removal tick R, the first tick
//! whose state lacks it, until R leaves the window.
//!
//! [`RewindBuffer::view_at`] gives an owned [`RewoundView`]: the live static tree plus the
//! rewound hitboxes and the removed cover at the view time, with every [`SceneQuery`] query.
//! The tree over the hitboxes belongs to the interval between two slots and holds each collider
//! at every fraction; it is built the first time a view needs that interval and shared by every
//! view in it, so a view only interpolates poses. Nothing here touches the live world.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, OnceLock};

use euc_kernel::{JobSystem, TickTime};
use euc_math::{det, Quat, WorldPos};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy};
use rapier3d::parry::shape::SharedShape;

use crate::convert::mquat;
use crate::query::{LeafGroups, QueryEntry, QueryFilter, QueryTree, Ray, RayHit, SceneQuery};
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
    /// Removed hit-relevant statics kept for the window.
    pub removed_cover: u32,
    /// Colliders and removed cover not recorded because a slot or the cover list was at
    /// `physics.rewind_max_colliders`, since the buffer was created. A dropped hitbox cannot be
    /// hit in a rewound check.
    pub dropped: u64,
    /// Slot buffers, side table, removed cover and cached interval trees, by capacity.
    pub memory_bytes: usize,
}

/// One recorded collider pose: local `f32` translation and rotation, 28 bytes.
#[derive(Clone, Copy, Debug)]
struct SlotEntry {
    collider: ColliderHandle,
    t: [f32; 3],
    q: [f32; 4],
    /// The body was teleported or restored since the previous slot: interpolating into this
    /// entry keeps the earlier pose, so no hitbox is swept between the two places.
    jump: bool,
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
    entries: Vec<SlotEntry>,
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

struct TableEntry {
    record: Arc<ColliderRecord>,
    /// Radius of the shape's bounding sphere about its local origin.
    radius: f32,
    /// The newest slot that holds the collider.
    last_tick: u64,
}

struct Cover {
    /// The first tick whose state has this pose: the removal tick of the collider's previous
    /// record, or 0. A collider's records cover disjoint ranges `[since, removed_at)`.
    since: u64,
    /// The first tick whose state lacks it.
    removed_at: u64,
    entry: Arc<QueryEntry>,
}

enum Member {
    /// A recorded collider: its entry in the interval's first slot, and in the next slot when
    /// it is there and continuous.
    Hit {
        a: u32,
        b: Option<u32>,
        record: Arc<ColliderRecord>,
    },
    Cover(Arc<QueryEntry>),
}

struct Interval {
    /// Sorted by collider handle; a view's entries are in the same order, one per member.
    members: Vec<Member>,
    /// One leaf per body (its recorded colliders) and one per removed cover.
    bvh: Option<Arc<Bvh>>,
    groups: Arc<LeafGroups>,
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
    table: BTreeMap<ColliderHandle, TableEntry>,
    cover: Vec<Cover>,
    dropped: u64,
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
            table: BTreeMap::new(),
            cover: Vec::new(),
            dropped: 0,
        }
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
                let tree = s.interval.get().map_or(0, |i| {
                    size_of::<Interval>()
                        + size_of::<LeafGroups>()
                        + 3 * ARC
                        + i.members.capacity() * size_of::<Member>()
                        + i.bvh.as_ref().map_or(0, |b| b.total_memory_size())
                        + i.groups.memory_bytes()
                });
                s.entries.capacity() * size_of::<SlotEntry>() + tree
            })
            .sum::<usize>()
            + (self.slots.capacity() + self.spare.capacity()) * size_of::<Slot>();
        // B-tree nodes fill about half when handles arrive in order: two entry slots each,
        // plus the shared record.
        let table = self.table.len()
            * (size_of::<(ColliderHandle, TableEntry)>() * 2 + size_of::<ColliderRecord>() + ARC);
        // Each removed cover keeps its query entry behind an `Arc`.
        let cover = self.cover.capacity() * size_of::<Cover>()
            + self.cover.len() * (size_of::<QueryEntry>() + ARC);
        RewindStats {
            slots: self.slots.len() as u32,
            colliders: self.slots.back().map_or(0, |s| s.entries.len() as u32),
            removed_cover: self.cover.len() as u32,
            dropped: self.dropped,
            memory_bytes: slots + table + cover,
        }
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
        slot.entries.clear();
        slot.entries.reserve_exact(expected.min(self.max_colliders));
        slot.interval = OnceLock::new();
        // The previous newest slot's interval now has a next slot.
        if let Some(prev) = self.slots.back_mut() {
            prev.interval = OnceLock::new();
        }
        self.slots.push_back(slot);
        self.evict();
    }

    /// Adds a collider's pose to the slot [`RewindBuffer::begin`] started. Colliders must come
    /// in handle order; past the budget they are dropped and counted.
    pub(crate) fn push(
        &mut self,
        collider: ColliderHandle,
        pose: &Pose,
        jump: bool,
        record: impl FnOnce() -> ColliderRecord,
    ) {
        let Some(slot) = self.slots.back_mut() else {
            return;
        };
        if slot.entries.len() >= self.max_colliders {
            self.dropped += 1;
            return;
        }
        let r = pose.rotation;
        slot.entries.push(SlotEntry {
            collider,
            t: [pose.translation.x, pose.translation.y, pose.translation.z],
            q: [r.x, r.y, r.z, r.w],
            jump,
        });
        let tick = slot.tick;
        self.table
            .entry(collider)
            .and_modify(|e| e.last_tick = tick)
            .or_insert_with(|| {
                let record = record();
                let local = record.shape.compute_local_aabb();
                let radius = local.mins.abs().max(local.maxs.abs()).length();
                TableEntry {
                    record: Arc::new(record),
                    radius,
                    last_tick: tick,
                }
            });
    }

    /// Keeps a removed hit-relevant static, at its last pose, until `removed_at` leaves the
    /// window.
    pub(crate) fn remove_cover(&mut self, entry: QueryEntry, removed_at: u64) {
        let since = self
            .cover
            .iter()
            .filter(|c| c.entry.collider == entry.collider)
            .map(|c| c.removed_at)
            .max()
            .unwrap_or(0);
        // Removed twice in one tick: the first record already holds the pose before it.
        if since >= removed_at {
            return;
        }
        if self.cover.len() >= self.max_colliders {
            self.dropped += 1;
            return;
        }
        self.cover.push(Cover {
            since,
            removed_at,
            entry: Arc::new(entry),
        });
        // Every interval before `removed_at` now holds it.
        self.drop_trees();
    }

    /// After a restore to `tick`: drops newer slots, clears the window unless it holds `tick - 1`
    /// or `tick`, drops the slot at `tick` (the caller records it again from the restored
    /// world), and drops cover whose removal the restore undid: a removal after `tick` whose
    /// collider the restore brought back (`undone`). Side-table records of colliders that are
    /// not in the newest remaining slot and were seen at or after `tick` are forgotten, so a
    /// handle reused after the restore gets its own record.
    pub(crate) fn restore(&mut self, tick: u64, undone: impl Fn(&QueryEntry) -> bool) {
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
        self.cover
            .retain(|c| c.removed_at <= tick || !undone(&c.entry));
        let newest = self.slots.back();
        self.table.retain(|handle, e| {
            if e.last_tick < tick {
                return true;
            }
            let kept = newest.is_some_and(|s| {
                s.entries
                    .binary_search_by(|x| x.collider.cmp(handle))
                    .is_ok()
            });
            e.last_tick = tick.saturating_sub(1);
            kept
        });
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

    /// Forgets table entries and cover that left the window.
    fn evict(&mut self) {
        let oldest = self.oldest_tick();
        self.table.retain(|_, e| e.last_tick >= oldest);
        self.cover.retain(|c| c.removed_at > oldest);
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
        let i = self.index_of(view_time).ok()?;
        let a = self.slots[i].find(collider)?;
        let b = self.slots.get(i + 1).and_then(|s| s.find(collider));
        let pose = interpolate(a, b, view_time.fraction);
        Some((
            self.origin.offset(crate::convert::m3(pose.translation)),
            mquat(pose.rotation),
        ))
    }

    /// A read-only view at `view_time`: the hit-relevant colliders where they were, the removed
    /// cover that was still there, and the current static world from `statics` (normally
    /// [`crate::PhysicsWorld::query`]). Every [`SceneQuery`] query works on it. A time outside
    /// `[oldest_tick(), newest_tick()]` (with fraction 0 at the newest tick), or a fraction
    /// that is not finite and in `[0, 1)`, is `RewindOutOfRange`.
    ///
    /// Live dynamic colliders that are not hit-relevant (props) are not in a view: use the live
    /// query for them. Statics added after `view_time` are in it, since it uses the current
    /// static world.
    pub fn view_at(
        &self,
        statics: &SceneQuery,
        view_time: TickTime,
    ) -> Result<RewoundView, PhysicsError> {
        debug_assert_eq!(
            statics.origin(),
            self.origin,
            "rewind views use the world origin"
        );
        let i = self.index_of(view_time)?;
        let interval = self.slots[i]
            .interval
            .get_or_init(|| Arc::new(self.build_interval(i)));
        let (a, b) = (&self.slots[i], self.slots.get(i + 1));
        let entries: Vec<QueryEntry> = interval
            .members
            .iter()
            .map(|member| match member {
                Member::Hit {
                    a: ai,
                    b: bi,
                    record,
                } => {
                    let ea = &a.entries[*ai as usize];
                    let eb = bi.and_then(|j| b.map(|s| &s.entries[j as usize]));
                    let pose = interpolate(ea, eb, view_time.fraction);
                    query_entry(ea.collider, record, pose)
                }
                Member::Cover(entry) => QueryEntry::clone(entry),
            })
            .collect();
        Ok(RewoundView {
            query: SceneQuery {
                origin: statics.origin,
                tick: view_time.tick,
                statics: Arc::clone(&statics.statics),
                dynamics: Arc::new(QueryTree::with_bvh(
                    entries,
                    interval.bvh.clone(),
                    Arc::clone(&interval.groups),
                )),
                moves: Arc::new(BTreeMap::new()),
                batch_bucket: statics.batch_bucket,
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
    /// radius, one leaf per body; and one leaf per cover still there at slot `i`'s tick.
    fn build_interval(&self, i: usize) -> Interval {
        let a = &self.slots[i];
        let b = self.slots.get(i + 1);
        let mut members: Vec<(ColliderHandle, Member)> = Vec::with_capacity(a.entries.len());
        // Per member: its group key (a body, or a cover's own collider) and bounds.
        let mut keyed: Vec<((u64, bool), Aabb)> = Vec::with_capacity(a.entries.len());
        let mut j = 0usize;
        for (ai, ea) in a.entries.iter().enumerate() {
            let mut bi = None;
            if let Some(b) = b {
                while j < b.entries.len() && b.entries[j].collider < ea.collider {
                    j += 1;
                }
                if j < b.entries.len() && b.entries[j].collider == ea.collider && !b.entries[j].jump
                {
                    bi = Some(j as u32);
                }
            }
            // Every recorded collider has a table entry.
            let Some(e) = self.table.get(&ea.collider) else {
                continue;
            };
            let (radius, body) = (e.radius, e.record.body.to_bits());
            let ca = Vector::new(ea.t[0], ea.t[1], ea.t[2]);
            let cb = bi
                .and_then(|k| b.map(|s| &s.entries[k as usize]))
                .map_or(ca, |eb| Vector::new(eb.t[0], eb.t[1], eb.t[2]));
            let grow = Vector::splat(radius);
            keyed.push((
                (body, false),
                Aabb::new(ca.min(cb) - grow, ca.max(cb) + grow),
            ));
            members.push((
                ea.collider,
                Member::Hit {
                    a: ai as u32,
                    b: bi,
                    record: Arc::clone(&e.record),
                },
            ));
        }
        for c in self
            .cover
            .iter()
            .filter(|c| c.since <= a.tick && c.removed_at > a.tick)
        {
            keyed.push(((c.entry.collider.to_bits(), true), c.entry.aabb));
            members.push((c.entry.collider, Member::Cover(Arc::clone(&c.entry))));
        }
        // Members in handle order: the order of a view's entries.
        let mut order: Vec<usize> = (0..members.len()).collect();
        order.sort_by_key(|&k| members[k].0);
        let mut taken: Vec<Option<(ColliderHandle, Member)>> =
            members.into_iter().map(Some).collect();
        let members: Vec<Member> = order
            .iter()
            .filter_map(|&k| taken[k].take().map(|(_, m)| m))
            .collect();
        // Leaves: one per group key, in key order, holding entry indices in handle order.
        let mut leaves: BTreeMap<(u64, bool), (Aabb, Vec<u32>)> = BTreeMap::new();
        for (entry, &k) in order.iter().enumerate() {
            let (key, bounds) = keyed[k];
            leaves
                .entry(key)
                .and_modify(|(b, items)| {
                    *b = b.merged(&bounds);
                    items.push(entry as u32);
                })
                .or_insert_with(|| (bounds, vec![entry as u32]));
        }
        let mut groups = LeafGroups {
            starts: Vec::with_capacity(leaves.len() + 1),
            items: Vec::with_capacity(members.len()),
        };
        let mut boxes = Vec::with_capacity(leaves.len());
        for (bounds, items) in leaves.into_values() {
            groups.starts.push(groups.items.len() as u32);
            groups.items.extend(items);
            boxes.push(bounds);
        }
        groups.starts.push(groups.items.len() as u32);
        let bvh = (!boxes.is_empty()).then(|| {
            Arc::new(Bvh::from_iter(
                BvhBuildStrategy::Binned,
                boxes.into_iter().enumerate(),
            ))
        });
        Interval {
            members,
            bvh,
            groups: Arc::new(groups),
        }
    }
}

fn query_entry(collider: ColliderHandle, r: &ColliderRecord, pose: Pose) -> QueryEntry {
    QueryEntry {
        collider,
        body: r.body,
        kind: r.kind,
        entity: r.entity,
        aabb: r.shape.compute_aabb(&pose),
        shape: r.shape.clone(),
        pose,
        layer: r.layer,
        sensor: r.sensor,
        user_tag: r.user_tag,
        material: r.material,
        triangle_materials: r.triangle_materials.clone(),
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
    let q = slerp(a.q, b.q, f);
    Pose::from_parts(
        Vector::new(t[0], t[1], t[2]),
        Rotation::from_xyzw(q[0], q[1], q[2], q[3]),
    )
}

/// Shortest-arc slerp from `euc_math`'s deterministic functions, falling back to a normalised
/// lerp below a small angle.
fn slerp(a: [f32; 4], b: [f32; 4], f: f32) -> [f32; 4] {
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let mut b = b;
    if dot < 0.0 {
        b = [-b[0], -b[1], -b[2], -b[3]];
        dot = -dot;
    }
    let (wa, wb) = if dot > 0.9995 {
        (1.0 - f, f)
    } else {
        let sin = (1.0 - dot * dot).max(0.0).sqrt();
        let theta = det::atan2(sin, dot);
        (det::sin((1.0 - f) * theta) / sin, det::sin(f * theta) / sin)
    };
    let q = [
        a[0] * wa + b[0] * wb,
        a[1] * wa + b[1] * wb,
        a[2] * wa + b[2] * wb,
        a[3] * wa + b[3] * wb,
    ];
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 0.0 {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    } else {
        a
    }
}

/// A read-only world at a past view time: the live static tree, shared by `Arc`, and the
/// rewound hit-relevant colliders and removed cover. Owned, so it can go to a job or be kept
/// past the tick (keep it briefly: it holds the static tree alive). It derefs to [`SceneQuery`],
/// so every query works on it; its `tick()` is the view time's tick and its `body_move()` is
/// always `None`. A static teleported after the view time is in it twice under one handle: its
/// live pose in the static tree and its old pose as cover. `collider_info` gives the static one.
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
