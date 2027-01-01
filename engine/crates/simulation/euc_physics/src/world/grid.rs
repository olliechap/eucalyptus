//! A world with a region grid (PHYS-06a): one backend world per region.
//!
//! The outer [`PhysicsWorld`] keeps the engine's handles, the ECS links, the tick and the merged
//! events; each region is a [`PhysicsWorld`] without a grid whose origin is the region's centre,
//! so everything inside a region is today's single-region code, measured in that region's
//! `f32` frame. Engine handles come from one world-wide allocator per kind ([`Slots`]) and map
//! to a region and the region's own handle.
//!
//! Regions are made when a body first lands in them and dropped at the end of the step that
//! finds them empty. Each region with an awake dynamic body or a kinematic body steps as one job
//! on the caller's pool, and the results merge in [`RegionId`] order, then in the order the
//! world already sorts events in, so nothing depends on the worker count or on job timing.
//!
//! Scene queries and rewind (PHYS-06d): [`PhysicsWorld::query`] holds each region's own query
//! as a part, in the region's frame and with the region's handles, and every query runs on the
//! parts and translates handles at its edges (`query_regions.rs`). Each region records its own
//! rewind buffer in its own frame; between operations the buffers live in the world's
//! [`RewindBuffer`], which answers for all of them, and each operation that may record lends
//! every region its buffer and takes it back after ([`PhysicsWorld::lent`]).
//!
//! Bodies cross region edges, touch across them and are joined across them in `seams.rs`
//! (PHYS-06e).

use super::seams::kept::keep_regions;
use super::seams::{Far, RawEvents, SeamScratch, SeamState};
use super::*;
use crate::query_regions::{RegionPart, RegionParts};
use crate::region::{HandleMaps, Slots};
use crate::static_batch::PreparedStaticBatch;

#[derive(Clone, Copy, Debug)]
pub(super) struct BodyRoute {
    pub(super) region: RegionId,
    pub(super) inner: BodyHandle,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ColliderRoute {
    pub(super) region: RegionId,
    pub(super) inner: ColliderHandle,
    pub(super) body: BodyHandle,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct JointRoute {
    pub(super) region: RegionId,
    pub(super) inner: JointHandle,
    pub(super) a: BodyHandle,
    pub(super) b: Option<BodyHandle>,
    /// Where one without a second body is held.
    pub(super) anchor: WorldPos,
}

/// The joints' slots, found by either body too.
#[derive(Clone, Default)]
pub(super) struct Joints {
    slots: Slots<JointRoute>,
    /// Each joint's slot under each body it holds.
    by_body: BTreeSet<(BodyHandle, u32, u32)>,
}

impl Joints {
    fn insert(&mut self, j: JointRoute) -> (u32, u32) {
        let (i, g) = self.slots.insert(j);
        for b in [Some(j.a), j.b].into_iter().flatten() {
            self.by_body.insert((b, i, g));
        }
        (i, g)
    }

    pub(super) fn remove(&mut self, index: u32, generation: u32) {
        if let Some(j) = self.slots.remove(index, generation) {
            for b in [Some(j.a), j.b].into_iter().flatten() {
                self.by_body.remove(&(b, index, generation));
            }
        }
    }

    pub(super) fn get(&self, index: u32, generation: u32) -> Option<JointRoute> {
        self.slots.get(index, generation)
    }

    /// Notes that a joint is in `region` now, as `inner`. Its bodies never change.
    pub(super) fn set_place(&mut self, slot: (u32, u32), region: RegionId, inner: JointHandle) {
        if let Some(j) = self.slots.get_mut(slot.0, slot.1) {
            (j.region, j.inner) = (region, inner);
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, u32, JointRoute)> + '_ {
        self.slots.iter()
    }

    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }

    /// The slots of the joints that hold `body`, in slot order.
    pub(super) fn of_body(&self, body: BodyHandle) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.by_body
            .range((body, 0, 0)..=(body, u32::MAX, u32::MAX))
            .map(|(_, i, g)| (*i, *g))
    }
}

/// The engine-side maps: what a snapshot of a grid world copies beside its regions.
#[derive(Clone, Default)]
pub(super) struct GridMaps {
    pub(super) bodies: Slots<BodyRoute>,
    pub(super) colliders: Slots<ColliderRoute>,
    pub(super) joints: Joints,
    /// Each region's own handles against the engine's, shared with the queries built from them.
    pub(super) handles: Arc<HandleMaps>,
    pub(super) entity_bodies: BTreeMap<u64, BodyHandle>,
    /// What each body and collider was made from, so a teleport can move it to another region.
    pub(super) body_descs: BTreeMap<BodyHandle, BodyDesc>,
    pub(super) collider_descs: BTreeMap<ColliderHandle, ColliderDesc>,
    /// Each static batch's ids in the regions that hold it: its home region first, then the
    /// neighbours it is a ghost in (PHYS-06b).
    pub(super) batches: BTreeMap<StaticBatchId, Vec<(RegionId, StaticBatchId)>>,
    batch_slots: Slots<()>,
}

impl GridMaps {
    /// Forgets the handles retired before `oldest`, copying the shared maps only when there are
    /// some.
    fn prune_handles(&mut self, oldest: u64) {
        if self.handles.has_retired_before(oldest) {
            Arc::make_mut(&mut self.handles).prune(oldest);
        }
    }
}

pub(super) struct Grid {
    pub(super) grid: RegionGrid,
    /// The kernel's forms of every region's shapes, with in-house detection on (PHYS-09c).
    shapes: Option<Arc<Shapes>>,
    pub(super) maps: GridMaps,
    pub(super) regions: BTreeMap<RegionId, PhysicsWorld>,
    /// Regions the last step stepped.
    pub(super) active: u32,
    pub(super) seams: SeamState,
    pub(super) scratch: SeamScratch,
}

/// A full snapshot of a grid world: the outer state, the maps and a full snapshot per region.
#[derive(Clone)]
pub(super) struct GridSnapshot {
    state: State,
    maps: GridMaps,
    regions: Vec<(RegionId, PhysicsSnapshot)>,
    active: u32,
    seams: SeamState,
}

impl GridSnapshot {
    /// Every body's state in engine handle order, and the joints between two of them.
    pub(super) fn body_states(&self) -> BodyStates {
        let mut out = BodyStates {
            regioned: true,
            ..BodyStates::default()
        };
        let mut states = BodyStates::default();
        for (id, snap) in &self.regions {
            let Content::Full(state) = &snap.content else {
                continue;
            };
            fill_body_states(state, &BodySelection::All, &mut states)
                .expect("selecting every body cannot name an unknown one");
            for s in &states.bodies {
                if let Some(h) = self.maps.handles.body(*id, s.handle) {
                    out.bodies.push(BodyState {
                        handle: h,
                        region: *id,
                        ..*s
                    });
                }
            }
        }
        out.bodies.sort_by_key(|b| b.handle);
        push_joints(&self.maps, &mut out);
        let regions = self.regions.iter().filter_map(|(id, snap)| {
            let Content::Full(state) = &snap.content else {
                return None;
            };
            Some((*id, &**state))
        });
        if self
            .regions
            .iter()
            .any(|(_, snap)| matches!(&snap.content, Content::Full(s) if s.own.is_some()))
        {
            keep_regions(&self.maps, regions, &mut out);
        }
        out
    }
}

/// The joints whose two bodies `out` keeps (a joint to the world is never kept, as without a
/// grid), in handle order.
fn push_joints(maps: &GridMaps, out: &mut BodyStates) {
    for (i, g, j) in maps.joints.iter() {
        out.push_joint(JointHandle::new(i, g), [Some(j.a), j.b]);
    }
}

pub(super) fn route_of(maps: &GridMaps, body: BodyHandle) -> Result<BodyRoute, PhysicsError> {
    maps.bodies
        .get(body.index(), body.generation())
        .ok_or(PhysicsError::StaleHandle(body.to_bits()))
}

/// A new region's world: the outer description with the region's origin, no grid and its own
/// rewind buffer, at the outer world's tick. The region's retired handles from an earlier world
/// in the same place are forgotten, since the new world hands out the same handles again.
fn region_world(
    desc: &PhysicsWorldDesc,
    grid: &RegionGrid,
    handles: &mut Arc<HandleMaps>,
    id: RegionId,
    tick: u64,
    shapes: &Option<Arc<Shapes>>,
) -> PhysicsWorld {
    let mut d = desc.clone();
    d.regions = None;
    d.origin = grid.origin(id);
    let mut world = PhysicsWorld::with_shapes(d, shapes.clone())
        .expect("a region's description is the world's, which was valid");
    world.state.tick = tick;
    world.region_events = Some(Box::<RawEvents>::default());
    if let Some(buf) = world.rewind.as_mut() {
        *buf = RewindBuffer::new(
            desc.rewind_ticks,
            desc.rewind_max_colliders,
            grid.origin(id),
            tick,
        );
    }
    Arc::make_mut(handles).forget_region(id);
    world
}

impl Grid {
    /// The neighbours of a batch's home region that always have a copy of it.
    fn margins_on(
        &self,
        home: RegionId,
        min: WorldPos,
        max: WorldPos,
    ) -> impl Iterator<Item = RegionId> {
        let grid = self.grid;
        (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)))
            .map(move |(dx, dz)| RegionId {
                x: home.x.saturating_add(dx),
                z: home.z.saturating_add(dz),
            })
            .filter(move |id| *id != home && grid.margin_touches(*id, min, max))
    }

    /// Copies the static batches under `region`'s far bodies into it, as they are now in their
    /// home regions, and drops the copies of those that no longer are.
    pub(super) fn sync_far_batches(&mut self, region: RegionId) {
        let far = self.seams.far.get(&region);
        let mut change: Vec<(StaticBatchId, Option<PreparedStaticBatch>)> = Vec::new();
        for (id, placed) in self.maps.batches.iter() {
            let home = placed[0];
            if home.0 == region {
                continue;
            }
            let Some(rec) = self.region(home.0).state.batches.get(&home.1) else {
                continue;
            };
            let (min, max) = rec.batch.bounds();
            let has = placed.iter().any(|(r, _)| *r == region);
            let wanted = far.is_some_and(|f| f.touches(min, max));
            if wanted && !has {
                change.push((*id, Some(rec.batch.clone())));
            } else if has && !wanted && !self.margins_on(home.0, min, max).any(|r| r == region) {
                change.push((*id, None));
            }
        }
        for (id, batch) in change {
            let mut placed = self.maps.batches.get(&id).cloned().unwrap_or_default();
            match batch {
                Some(batch) => {
                    let gone = self.region(placed[0].0).batch_parts_gone(placed[0].1);
                    let w = self.region_mut(region);
                    match w.insert_batch_here(&batch, true) {
                        Ok(inner) => {
                            w.take_batch_parts(inner, &gone);
                            placed.push((region, inner));
                        }
                        Err(e) => {
                            tracing::warn!("no static batch under bodies past the margin: {e}");
                            continue;
                        }
                    }
                }
                None => {
                    let at = placed.iter().position(|(r, _)| *r == region);
                    let (_, inner) = placed.remove(at.expect("placed there"));
                    let _ = self.region_mut(region).remove_batch_here(inner, false);
                }
            }
            self.region_mut(region).state.seam.unsettled = true;
            self.maps.batches.insert(id, placed);
        }
    }

    pub(super) fn new(grid: RegionGrid, shapes: Option<Arc<Shapes>>) -> Self {
        Self {
            grid,
            shapes,
            maps: GridMaps::default(),
            regions: BTreeMap::new(),
            active: 0,
            seams: SeamState::default(),
            scratch: SeamScratch::default(),
        }
    }

    /// The world of region `id`, made now if it is not in use.
    pub(super) fn ensure_region(
        &mut self,
        desc: &PhysicsWorldDesc,
        id: RegionId,
        tick: u64,
    ) -> &mut PhysicsWorld {
        let (grid, handles, made) = (&self.grid, &mut self.maps.handles, &mut self.seams.made);
        let shapes = &self.shapes;
        self.regions.entry(id).or_insert_with(|| {
            made.insert(id);
            region_world(desc, grid, handles, id, tick, shapes)
        })
    }

    pub(super) fn grid(&self) -> &RegionGrid {
        &self.grid
    }

    /// The region `body` is in, and its handle there.
    pub(super) fn route(&self, body: BodyHandle) -> Option<(RegionId, BodyHandle)> {
        let route = route_of(&self.maps, body).ok()?;
        Some((route.region, route.inner))
    }

    pub(super) fn region(&self, id: RegionId) -> &PhysicsWorld {
        self.regions
            .get(&id)
            .expect("a routed handle's region exists")
    }

    pub(super) fn static_batches(&self) -> usize {
        self.maps.batches.len()
    }

    pub(super) fn region_mut(&mut self, id: RegionId) -> &mut PhysicsWorld {
        self.regions
            .get_mut(&id)
            .expect("a routed handle's region exists")
    }

    /// The region world and its own handle for an engine body.
    pub(super) fn body(&self, body: BodyHandle) -> Option<(&PhysicsWorld, BodyHandle)> {
        let r = self.maps.bodies.get(body.index(), body.generation())?;
        Some((self.region(r.region), r.inner))
    }

    pub(super) fn body_mut(
        &mut self,
        body: BodyHandle,
    ) -> Result<(&mut PhysicsWorld, BodyHandle), PhysicsError> {
        let r = route_of(&self.maps, body)?;
        Ok((self.region_mut(r.region), r.inner))
    }

    pub(super) fn body_region(&self, body: BodyHandle) -> Option<RegionId> {
        self.maps
            .bodies
            .get(body.index(), body.generation())
            .map(|r| r.region)
    }

    pub(super) fn region_ids(&self) -> impl Iterator<Item = RegionId> + '_ {
        self.regions.keys().copied()
    }

    pub(super) fn bodies(&self) -> Vec<BodyHandle> {
        self.maps
            .bodies
            .iter()
            .map(|(i, g, _)| BodyHandle::new(i, g))
            .collect()
    }

    pub(super) fn body_of(&self, entity: Entity) -> Option<BodyHandle> {
        self.maps.entity_bodies.get(&entity.to_bits()).copied()
    }

    pub(super) fn active_bodies(&self) -> usize {
        self.regions.values().map(PhysicsWorld::active_bodies).sum()
    }

    pub(super) fn collider_body(&self, collider: ColliderHandle) -> Option<BodyHandle> {
        self.maps
            .colliders
            .get(collider.index(), collider.generation())
            .map(|c| c.body)
    }

    /// The colliders of `body`, in no order.
    pub(super) fn colliders_of(&self, body: BodyHandle) -> Vec<ColliderHandle> {
        let route = route_of(&self.maps, body);
        route.map_or_else(|_| Vec::new(), |route| self.colliders_on(route))
    }

    pub(super) fn is_hit_relevant(&self, collider: ColliderHandle) -> bool {
        self.maps
            .colliders
            .get(collider.index(), collider.generation())
            .is_some_and(|c| self.region(c.region).is_hit_relevant(c.inner))
    }

    pub(super) fn contains_joint(&self, joint: JointHandle) -> bool {
        self.maps
            .joints
            .get(joint.index(), joint.generation())
            .is_some()
    }

    pub(super) fn beyond_world_extent(&self) -> usize {
        self.regions
            .values()
            .map(PhysicsWorld::beyond_world_extent)
            .sum()
    }

    pub(super) fn cooked_shape_count(&self) -> usize {
        self.regions
            .values()
            .map(PhysicsWorld::cooked_shape_count)
            .sum()
    }

    pub(super) fn is_held(&self, body: BodyHandle) -> bool {
        self.body(body).is_some_and(|(w, b)| w.is_held(b))
    }

    pub(super) fn is_held_from_next_step(&self, body: BodyHandle) -> bool {
        self.body(body)
            .is_some_and(|(w, b)| w.is_held_from_next_step(b))
    }

    pub(super) fn hold_body(&mut self, body: BodyHandle) {
        if let Ok((w, b)) = self.body_mut(body) {
            w.hold_body(b);
        }
    }

    pub(super) fn stats(&self, tick: u64) -> PhysicsStats {
        let mut s = PhysicsStats {
            tick,
            regions: self.regions.len() as u32,
            regions_active: self.active,
            transfers: self.seams.transfers,
            seam_groups: self.seams.groups,
            split_groups: self.seams.splits,
            far_squares: self.seams.far.values().map(Far::len).sum(),
            ghosts: self.seams.ghosts,
            ..PhysicsStats::default()
        };
        for w in self.regions.values() {
            let r = w.stats();
            s.unproven_pushes += r.unproven_pushes;
            s.dynamic += r.dynamic;
            s.kinematic += r.kinematic;
            s.statics += r.statics;
            s.sleeping += r.sleeping;
            s.colliders += r.colliders;
            s.joints += r.joints;
        }
        for (_, _, route) in self.maps.bodies.iter() {
            let pose = self.region(route.region).body_pose(route.inner);
            if pose.is_some_and(|(p, _)| !self.grid.within_margin(route.region, p)) {
                s.beyond_margin += 1;
            }
        }
        s
    }

    /// The bits of every body's pose, velocity and sleep state, with its handle and region, in
    /// engine handle order: independent of which job stepped which region.
    pub(super) fn state_hash(&self, tick: u64) -> u64 {
        let mut h = Fnv::new();
        h.u64(tick);
        for (i, g, route) in self.maps.bodies.iter() {
            h.u64(BodyHandle::new(i, g).to_bits());
            h.u64(u64::from(route.region.x as u32));
            h.u64(u64::from(route.region.z as u32));
            self.region(route.region).hash_body(route.inner, &mut h);
        }
        h.u64(self.maps.joints.len() as u64);
        h.finish()
    }

    /// Notes that `body`'s copies in other regions may be out of date, if it is static.
    fn touch_static(&mut self, body: BodyHandle) {
        if self
            .maps
            .body_descs
            .get(&body)
            .is_some_and(|d| d.kind == BodyKind::Static)
        {
            self.seams.statics.insert(body);
        }
    }

    /// Drains every region's static geometry changes into `out`, in region order.
    fn drain_geometry(&mut self, out: &mut Vec<GeometryChanged>) {
        for w in self.regions.values_mut() {
            out.append(&mut w.geometry_changes);
        }
    }
}

impl PhysicsWorld {
    fn g(&self) -> &Grid {
        self.grid.as_deref().expect("only called on a grid world")
    }

    /// A grid world: no backend state of its own, one region world per region in use. Its
    /// rewind buffer, when rewind is on, records no colliders of its own: it keeps the window's
    /// ticks and the regions' buffers between operations.
    pub(super) fn with_grid(mut self, grid: RegionGrid) -> Self {
        if let Some(buf) = self.rewind.as_mut() {
            buf.hold_regions(grid);
        }
        self.grid = Some(Box::new(Grid::new(grid, self.state.shapes.clone())));
        self
    }

    /// Runs `f` with each region's rewind buffer lent to its region's world, so the region's
    /// own recording (steps, removed cover, changed statics, jumps, restores) runs as it does
    /// without a grid, and takes them back after. A region made during `f` brings a buffer of
    /// its own; one dropped during `f` leaves its buffer behind ([`Self::grid_step`]).
    pub(super) fn lent<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        if let (Some(buf), Some(g)) = (self.rewind.as_mut(), self.grid.as_deref_mut()) {
            for (id, w) in g.regions.iter_mut() {
                if let Some(sub) = buf.lend_region(*id) {
                    w.rewind = Some(sub);
                }
            }
        }
        let out = f(self);
        let tick = self.state.tick;
        if let (Some(buf), Some(g)) = (self.rewind.as_mut(), self.grid.as_deref_mut()) {
            for (id, w) in g.regions.iter_mut() {
                if let Some(sub) = w.rewind.take() {
                    buf.keep_region(*id, sub);
                }
            }
            // Retired handles and the buffers of dropped regions last as long as the window.
            let oldest = buf.oldest_tick();
            buf.forget_regions_before(oldest, |id| g.regions.contains_key(&id));
            g.maps.prune_handles(oldest);
            buf.set_region_handles(Arc::clone(&g.maps.handles));
        } else if let Some(g) = self.grid.as_deref_mut() {
            g.maps.prune_handles(tick + 1);
        }
        out
    }

    /// The grid world's query: each region's own query as a part. Kept while every region's
    /// query and the handle maps are the ones it was built from.
    pub(super) fn grid_query(&self) -> Arc<SceneQuery> {
        let g = self.g();
        let mut published = lock(&self.published);
        if let Some(q) = &published.query
            && let Some(parts) = &q.regions
            && q.tick == self.state.tick
            && Arc::ptr_eq(&parts.maps, &g.maps.handles)
            && parts.parts.len() == g.regions.len()
            && parts
                .parts
                .iter()
                .zip(&g.regions)
                .all(|(p, (id, w))| p.id == *id && w.query_is(&p.query))
        {
            return Arc::clone(q);
        }
        let q = self.query_of_regions(|w| w.query());
        published.query = Some(Arc::clone(&q));
        q
    }

    /// The grid world's [`PhysicsWorld::query_statics`]: each region's own as a part.
    pub(super) fn grid_query_statics(&self) -> Arc<SceneQuery> {
        self.query_of_regions(|w| w.query_statics())
    }

    fn query_of_regions(&self, of: impl Fn(&PhysicsWorld) -> Arc<SceneQuery>) -> Arc<SceneQuery> {
        let g = self.g();
        let parts = g
            .regions
            .iter()
            .map(|(id, w)| RegionPart::new(*id, of(w), &g.maps.handles))
            .collect();
        let mut q = SceneQuery::empty(
            self.desc.origin,
            self.state.tick,
            self.desc.batch_ray_bucket as usize,
        );
        q.regions = Some(Arc::new(RegionParts {
            grid: g.grid,
            parts,
            maps: Arc::clone(&g.maps.handles),
        }));
        Arc::new(q)
    }

    /// Whether `q` is this world's current query.
    fn query_is(&self, q: &Arc<SceneQuery>) -> bool {
        lock(&self.published)
            .query
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, q))
    }

    pub(super) fn grid_create_body(&mut self, desc: &BodyDesc) -> Result<BodyHandle, PhysicsError> {
        finite_pos("position", desc.position)?;
        if desc.kind == BodyKind::Dynamic {
            let limit = self.desc.max_active_bodies;
            if self.g().active_bodies() >= limit as usize {
                return Err(PhysicsError::TooManyBodies { limit });
            }
        }
        let tick = self.state.tick;
        let desc_world = &self.desc;
        let g = self.grid.as_deref_mut().expect("grid world");
        let id = g.grid.region_of(desc.position);
        let inner = g.ensure_region(desc_world, id, tick).create_body(desc)?;
        let (i, gn) = g.maps.bodies.insert(BodyRoute { region: id, inner });
        let handle = BodyHandle::new(i, gn);
        g.region_mut(id).rank_body(inner, handle);
        Arc::make_mut(&mut g.maps.handles).add_body(id, inner, handle);
        if let Some(e) = desc.entity {
            g.maps.entity_bodies.insert(e.to_bits(), handle);
        }
        g.maps.body_descs.insert(handle, desc.clone());
        Ok(handle)
    }

    pub(super) fn grid_destroy_body(&mut self, body: BodyHandle) -> Result<(), PhysicsError> {
        let tick = self.state.tick;
        self.forget_bulk(body);
        let g = self.grid.as_deref_mut().expect("grid world");
        let route = route_of(&g.maps, body)?;
        g.check_pairs_of(&g.colliders_of(body));
        g.seams.statics.insert(body);
        // Joints on a static's copy in another region.
        let away: Vec<JointRoute> = g
            .maps
            .joints
            .of_body(body)
            .filter_map(|(i, gn)| g.maps.joints.get(i, gn))
            .filter(|j| j.region != route.region)
            .collect();
        for j in away {
            let w = g.region_mut(j.region);
            w.destroy_joint(j.inner)?;
            w.state.seam.unsettled = true;
        }
        let w = g.region_mut(route.region);
        w.destroy_body(route.inner)?;
        w.state.seam.unsettled = true;
        g.maps.bodies.remove(body.index(), body.generation());
        Arc::make_mut(&mut g.maps.handles).retire_body(body, tick);
        g.maps.body_descs.remove(&body);
        g.maps.entity_bodies.retain(|_, h| *h != body);
        let colliders: Vec<(u32, u32)> = g
            .maps
            .colliders
            .iter()
            .filter(|(_, _, c)| c.body == body)
            .map(|(i, gn, _)| (i, gn))
            .collect();
        for (i, gn) in colliders {
            g.maps.colliders.remove(i, gn);
            g.maps.collider_descs.remove(&ColliderHandle::new(i, gn));
            Arc::make_mut(&mut g.maps.handles).retire_collider(ColliderHandle::new(i, gn), tick);
        }
        let joints: Vec<(u32, u32)> = g.maps.joints.of_body(body).collect();
        for (i, gn) in joints {
            g.maps.joints.remove(i, gn);
        }
        Ok(())
    }

    /// A batch goes into its home region, and as a ghost (backend colliders, no query leaf)
    /// into each neighbour whose core plus margin its bounds reach, and each region with bodies
    /// near it past that, so contacts on either side
    /// of a seam see it. Queries see it through the home region, whose query bounds hold it.
    pub(super) fn grid_insert_static_batch(
        &mut self,
        batch: &PreparedStaticBatch,
    ) -> Result<StaticBatchId, PhysicsError> {
        let tick = self.state.tick;
        let desc_world = &self.desc;
        let g = self.grid.as_deref_mut().expect("grid world");
        if batch.0.grid != Some(g.grid) {
            return Err(PhysicsError::InvalidDesc(
                "the static batch was prepared for another region grid, or for none".into(),
            ));
        }
        let home = batch.0.home;
        let (min, max) = batch.bounds();
        let mut targets = vec![home];
        targets.extend(g.margins_on(home, min, max));
        // And under bodies that are past their region's margin.
        for (id, far) in &g.seams.far {
            if !targets.contains(id) && far.touches(min, max) {
                targets.push(*id);
            }
        }
        let mut made: Vec<(RegionId, StaticBatchId)> = Vec::with_capacity(targets.len());
        for (n, id) in targets.into_iter().enumerate() {
            let world = g.ensure_region(desc_world, id, tick);
            world.state.seam.unsettled = true;
            match world.insert_batch_here(batch, n > 0) {
                Ok(inner) => made.push((id, inner)),
                Err(e) => {
                    for (r, inner) in made {
                        let _ = g.region_mut(r).remove_batch_here(inner, false);
                    }
                    return Err(e);
                }
            }
        }
        let (i, gn) = g.maps.batch_slots.insert(());
        let id = StaticBatchId::new(i, gn);
        g.maps.batches.insert(id, made);
        Arc::make_mut(&mut g.maps.handles).add_batch(home, batch.body(), batch.parts());
        Ok(id)
    }

    pub(super) fn grid_remove_static_batch(
        &mut self,
        id: StaticBatchId,
    ) -> Result<(), PhysicsError> {
        let g = self.grid.as_deref_mut().expect("grid world");
        let Some(placed) = g.maps.batches.remove(&id) else {
            return Err(PhysicsError::StaleHandle(id.to_bits()));
        };
        g.maps.batch_slots.remove(id.index(), id.generation());
        let mut body = None;
        for (n, (r, inner)) in placed.into_iter().enumerate() {
            let w = g.region_mut(r);
            if n == 0 {
                body = w.state.batches.get(&inner).map(|b| b.batch.body());
            }
            w.state.seam.unsettled = true;
            w.remove_batch_here(inner, n == 0)?;
        }
        if let Some(b) = body {
            Arc::make_mut(&mut g.maps.handles).remove_batch(b);
        }
        Ok(())
    }

    pub(super) fn grid_attach_collider(
        &mut self,
        body: BodyHandle,
        desc: &ColliderDesc,
    ) -> Result<ColliderHandle, PhysicsError> {
        let g = self.grid.as_deref_mut().expect("grid world");
        let route = route_of(&g.maps, body)?;
        let inner = g
            .region_mut(route.region)
            .attach_collider(route.inner, desc)?;
        let (i, gn) = g.maps.colliders.insert(ColliderRoute {
            region: route.region,
            inner,
            body,
        });
        let handle = ColliderHandle::new(i, gn);
        g.region_mut(route.region).rank_collider(inner, handle);
        g.maps.collider_descs.insert(handle, desc.clone());
        Arc::make_mut(&mut g.maps.handles).add_collider(route.region, inner, handle);
        g.touch_static(body);
        Ok(handle)
    }

    pub(super) fn grid_detach_collider(
        &mut self,
        collider: ColliderHandle,
    ) -> Result<(), PhysicsError> {
        let tick = self.state.tick;
        let g = self.grid.as_deref_mut().expect("grid world");
        let route = g
            .maps
            .colliders
            .get(collider.index(), collider.generation())
            .ok_or(PhysicsError::StaleHandle(collider.to_bits()))?;
        g.check_pairs_of(&[collider]);
        let w = g.region_mut(route.region);
        w.detach_collider(route.inner)?;
        w.state.seam.unsettled = true;
        g.touch_static(route.body);
        g.maps
            .colliders
            .remove(collider.index(), collider.generation());
        g.maps.collider_descs.remove(&collider);
        Arc::make_mut(&mut g.maps.handles).retire_collider(collider, tick);
        Ok(())
    }

    /// Joins two bodies, moving the second into the first's region, with everything joined to
    /// it, when it is in another (PHYS-06e). A static body stays where it is: the joint goes to
    /// the other body's region and holds on to the static's copy there.
    pub(super) fn grid_create_joint(
        &mut self,
        desc: &JointDesc,
    ) -> Result<JointHandle, PhysicsError> {
        let origin = self.desc.origin;
        let g = self.grid.as_deref_mut().expect("grid world");
        let limit = f64::from(WorldPos::MAX_LOCAL_RANGE);
        let a = route_of(&g.maps, desc.body_a)?;
        if let Some(b) = desc.body_b {
            route_of(&g.maps, b)?;
        }
        Self::joint_of(desc)?;
        let region = g.joint_region(desc.body_a, desc.body_b).unwrap_or(a.region);
        for h in [Some(desc.body_a), desc.body_b].into_iter().flatten() {
            // A static of another region is measured from the joint's region by its copy.
            let (w, b) = g.body(h).ok_or(PhysicsError::StaleHandle(h.to_bits()))?;
            let at = w.body_pose(b).map(|(p, _)| p);
            let distance = at.map_or(0.0, |p| p.distance(g.grid.origin(region)));
            if g.is_static(h) && g.body_region(h) != Some(region) && distance > limit {
                return Err(PhysicsError::OutOfRegion { distance, limit });
            }
        }
        if let Some(other) = desc.body_b
            && !g.is_static(other)
            && g.body_region(other) != Some(region)
        {
            let moves: Vec<(BodyHandle, RegionId)> = g
                .joined_to(other)
                .into_iter()
                .map(|h| (h, region))
                .collect();
            for (h, _) in &moves {
                let at = g.body(*h).and_then(|(w, b)| w.body_pose(b));
                let distance = at.map_or(0.0, |(p, _)| p.distance(g.grid.origin(region)));
                if distance > limit {
                    return Err(PhysicsError::OutOfRegion { distance, limit });
                }
            }
            self.transfer(&moves);
        }
        let g = self.grid.as_deref_mut().expect("grid world");
        let mut inner = desc.clone();
        let mut anchor = origin;
        let mut held = |h: BodyHandle| {
            g.inner_for_joint(h, region)
                .ok_or(PhysicsError::StaleHandle(h.to_bits()))
        };
        inner.body_a = held(desc.body_a)?;
        inner.body_b = desc.body_b.map(&mut held).transpose()?;
        if desc.body_b.is_none() {
            // A joint to the world gives its world frame from the world's origin; the region's
            // anchor sits at the region's origin.
            finite_vec("frame_b", desc.frame_b.translation)?;
            anchor = origin.offset(desc.frame_b.translation);
            inner.frame_b.translation = anchor.relative_to(g.grid.origin(region));
        }
        let joint = g.region_mut(region).create_joint(&inner)?;
        let (i, gn) = g.maps.joints.insert(JointRoute {
            region,
            inner: joint,
            a: desc.body_a,
            b: desc.body_b,
            anchor,
        });
        let handle = JointHandle::new(i, gn);
        g.region_mut(region).rank_joint(joint, handle);
        Ok(handle)
    }

    pub(super) fn grid_destroy_joint(&mut self, joint: JointHandle) -> Result<(), PhysicsError> {
        let g = self.grid.as_deref_mut().expect("grid world");
        let route = g
            .maps
            .joints
            .get(joint.index(), joint.generation())
            .ok_or(PhysicsError::StaleHandle(joint.to_bits()))?;
        g.region_mut(route.region).destroy_joint(route.inner)?;
        g.maps.joints.remove(joint.index(), joint.generation());
        Ok(())
    }

    /// Teleports within the body's region while the target is inside its core and margin;
    /// otherwise moves the body, with its colliders, velocity and handles, to the region that
    /// holds the target. A jointed body stays in its region, whose `f32` frame must reach the
    /// target; the next step moves it on with what it is joined to (PHYS-06e). A jointed static
    /// moves as any static does, and its joints hold on to it where it is now.
    pub(super) fn grid_teleport_body(
        &mut self,
        body: BodyHandle,
        position: WorldPos,
        rotation: Quat,
    ) -> Result<(), PhysicsError> {
        finite_pos("position", position)?;
        self.not_frozen(body)?;
        let rotation = unit_quat("rotation", rotation)?;
        let tick = self.state.tick;
        let desc_world = &self.desc;
        let g = self.grid.as_deref_mut().expect("grid world");
        let route = route_of(&g.maps, body)?;
        g.touch_static(body);
        let fixed = g.is_static(body);
        let jointed = !fixed && g.maps.joints.of_body(body).next().is_some();
        if jointed || g.grid.within_margin(route.region, position) {
            let w = g.region_mut(route.region);
            w.teleport_body(route.inner, position, rotation)?;
            w.state.seam.unsettled = true;
            return Ok(());
        }
        g.check_pairs_of(&g.colliders_of(body));
        let to = g.grid.region_of(position);
        let old = g.region(route.region);
        let (linvel, angvel) = old.body_velocity(route.inner).unwrap_or_default();
        let mut desc = g
            .maps
            .body_descs
            .get(&body)
            .cloned()
            .ok_or(PhysicsError::StaleHandle(body.to_bits()))?;
        desc.position = position;
        desc.rotation = rotation;
        desc.linear_velocity = linvel;
        desc.angular_velocity = angvel;
        let colliders: Vec<(ColliderHandle, ColliderDesc)> = g
            .maps
            .colliders
            .iter()
            .filter(|(_, _, c)| c.body == body)
            .map(|(i, gn, _)| {
                let h = ColliderHandle::new(i, gn);
                (h, g.maps.collider_descs[&h].clone())
            })
            .collect();
        let world = g.ensure_region(desc_world, to, tick);
        let inner = world.create_body(&desc)?;
        let mut made = Vec::with_capacity(colliders.len());
        for (h, cdesc) in &colliders {
            match world.attach_collider(inner, cdesc) {
                Ok(c) => made.push((*h, c)),
                Err(e) => {
                    let _ = world.destroy_body(inner);
                    return Err(e);
                }
            }
        }
        let joints = if fixed {
            g.take_joints(std::iter::once(body), |_| true)
        } else {
            Vec::new()
        };
        let w = g.region_mut(route.region);
        w.destroy_body(route.inner)?;
        w.state.seam.unsettled = true;
        let w = g.region_mut(to);
        w.rank_body(inner, body);
        made.iter().for_each(|(h, c)| w.rank_collider(*c, *h));
        // The old region's handles stay retired for the rewind window: its buffer still holds
        // the body's past poses there.
        let handles = Arc::make_mut(&mut g.maps.handles);
        handles.retire_body(body, tick);
        handles.add_body(to, inner, body);
        if let Some(r) = g.maps.bodies.get_mut(body.index(), body.generation()) {
            *r = BodyRoute { region: to, inner };
        }
        for (h, c) in made {
            handles.retire_collider(h, tick);
            handles.add_collider(to, c, h);
            if let Some(r) = g.maps.colliders.get_mut(h.index(), h.generation()) {
                r.region = to;
                r.inner = c;
            }
        }
        g.put_joints(joints);
        Ok(())
    }

    pub(super) fn grid_rebind_body(&mut self, body: BodyHandle, from: Entity, to: Entity) {
        let g = self.grid.as_deref_mut().expect("grid world");
        if let Ok((w, inner)) = g.body_mut(body) {
            w.rebind_body(inner, from, to);
        }
        g.rebind_pairs(body, from, to);
        if g.maps.entity_bodies.get(&from.to_bits()) == Some(&body) {
            g.maps.entity_bodies.remove(&from.to_bits());
        }
        g.maps.entity_bodies.insert(to.to_bits(), body);
        if let Some(d) = g.maps.body_descs.get_mut(&body) {
            d.entity = Some(to);
        }
        if self.hold_requests.remove(&from.to_bits()) {
            self.hold_requests.insert(to.to_bits());
        }
    }

    /// Decides every body's region ([`Self::settle_seams`]), then steps every region with an
    /// awake dynamic body or a kinematic body as one job and skips the rest (their tick still
    /// advances), and merges what they report ([`Self::finish_grid_step`]).
    pub(super) fn grid_step(&mut self, jobs: &JobSystem, dt: f64) {
        self.settle_seams(self.tick_dt(dt), None);
        let g = self.grid.as_deref_mut().expect("grid world");
        let mut stepping: Vec<&mut PhysicsWorld> = Vec::with_capacity(g.regions.len());
        for w in g.regions.values_mut() {
            if w.stepping {
                stepping.push(w);
            } else {
                w.skip_step(true);
            }
        }
        // One job per region; each region's step reads only its own world.
        jobs.parallel_chunks_mut(&mut stepping, 1, |_, part| {
            for w in part.iter_mut() {
                w.step(jobs, dt);
            }
        });
        drop(stepping);
        self.finish_grid_step(None);
        // The world's own slot: no colliders, the window's tick.
        self.record_rewind();
    }

    pub(super) fn grid_take_geometry_changes(&mut self) -> Vec<GeometryChanged> {
        let g = self.grid.as_deref_mut().expect("grid world");
        g.drain_geometry(&mut self.geometry_changes);
        std::mem::take(&mut self.geometry_changes)
    }

    pub(super) fn grid_snapshot(&self) -> PhysicsSnapshot {
        let g = self.g();
        PhysicsSnapshot {
            tick: self.state.tick,
            layout: self.layout(),
            content: Content::Grid(Box::new(GridSnapshot {
                state: self.state.clone(),
                maps: g.maps.clone(),
                regions: g
                    .regions
                    .iter()
                    .map(|(id, w)| (*id, w.snapshot()))
                    .collect(),
                active: g.active,
                seams: g.seams.clone(),
            })),
        }
    }

    /// The selected bodies' states in engine handle order, each in its region's frame.
    pub(super) fn grid_fill(
        &self,
        selection: &BodySelection,
        out: &mut BodyStates,
    ) -> Result<(), PhysicsError> {
        let g = self.g();
        out.bodies.clear();
        out.joints.clear();
        out.hung.clear();
        out.regioned = true;
        let push = |h: BodyHandle, route: BodyRoute, out: &mut BodyStates| {
            if let Some(s) = g.region(route.region).one_body_state(route.inner) {
                out.bodies.push(BodyState {
                    handle: h,
                    region: route.region,
                    ..s
                });
            }
        };
        match selection {
            BodySelection::All | BodySelection::Moving => {
                let moving = matches!(selection, BodySelection::Moving);
                for (i, gn, route) in g.maps.bodies.iter() {
                    if moving
                        && g.region(route.region).kind_here(route.inner) == Some(BodyKind::Static)
                    {
                        continue;
                    }
                    push(BodyHandle::new(i, gn), route, out);
                }
            }
            BodySelection::Only(list) => {
                let mut list = list.clone();
                list.sort();
                list.dedup();
                let routes = list
                    .iter()
                    .map(|h| route_of(&g.maps, *h).map(|r| (*h, r)))
                    .collect::<Result<Vec<_>, _>>()?;
                for (h, route) in routes {
                    push(h, route, out);
                }
            }
        }
        push_joints(&g.maps, out);
        if self.desc.steps_in_house() {
            let regions = g.regions.iter().map(|(id, w)| (*id, &w.state));
            keep_regions(&g.maps, regions, out);
        } else {
            out.kept = None;
        }
        Ok(())
    }

    /// Checks every body and joint first (each must exist with the same kind, a static body in
    /// the same region, and in range of its region's origin), so a refused snapshot changes
    /// nothing. Then a body that has changed region since goes back to the snapshot's, with what
    /// it is joined to, and each region's bodies are restored through the region's own restore.
    pub(super) fn grid_restore_bodies(
        &mut self,
        states: &BodyStates,
        tick: u64,
    ) -> Result<(), PhysicsError> {
        let g = self.grid.as_deref_mut().expect("grid world");
        let limit = f64::from(WorldPos::MAX_LOCAL_RANGE);
        let mut away: BTreeMap<BodyHandle, RegionId> = BTreeMap::new();
        let mut statics = Vec::new();
        for s in &states.bodies {
            let route = g
                .maps
                .bodies
                .get(s.handle.index(), s.handle.generation())
                .ok_or(PhysicsError::SnapshotMismatch)?;
            let elsewhere = route.region != s.region;
            if g.region(route.region).kind_here(route.inner) != Some(s.kind)
                || (elsewhere && s.kind == BodyKind::Static)
            {
                return Err(PhysicsError::SnapshotMismatch);
            }
            let target = (s.kind == BodyKind::Kinematic).then_some(s.next_translation);
            for t in std::iter::once(s.translation).chain(target) {
                let distance = f64::from(t.length());
                if distance > limit {
                    return Err(PhysicsError::OutOfRegion { distance, limit });
                }
            }
            if elsewhere {
                away.insert(s.handle, s.region);
            }
            // A static that is where the snapshot has it keeps its copies: a new one would wake
            // what rests on it.
            if s.kind == BodyKind::Static {
                let now = g
                    .region(route.region)
                    .state
                    .bodies
                    .get(raw_body(route.inner));
                if now.is_none_or(|rb| *rb.position() != pose(s.translation, s.rotation)) {
                    statics.push(s.handle);
                }
            }
        }
        if states
            .joints
            .iter()
            .any(|j| g.maps.joints.get(j.index(), j.generation()).is_none())
        {
            return Err(PhysicsError::SnapshotMismatch);
        }
        // Bodies joined together go together, to the lowest handle's region.
        let mut moves: BTreeMap<BodyHandle, RegionId> = BTreeMap::new();
        for (h, to) in &away {
            if !moves.contains_key(h) {
                moves.extend(g.joined_to(*h).into_iter().map(|b| (b, *to)));
            }
        }
        let moves: Vec<(BodyHandle, RegionId)> = moves.into_iter().collect();
        let gone = moves.iter().map(|m| m.1);
        let gone: BTreeSet<RegionId> = gone.filter(|r| !g.regions.contains_key(r)).collect();
        self.transfer(&moves);
        let g = self.grid.as_deref_mut().expect("grid world");
        let mut per_region: BTreeMap<RegionId, BodyStates> = BTreeMap::new();
        let moving: Vec<BodyHandle> = states
            .bodies
            .iter()
            .filter(|s| s.kind != BodyKind::Static)
            .map(|s| s.handle)
            .collect();
        let mut parts = BTreeMap::new();
        if let Some(kept) = &states.kept {
            // The copies that contacts are with, before the statics that move here are to be copied again.
            g.sync_statics();
            parts = g.split_kept(kept);
            g.forget_copies(&moving);
        }
        g.seams.statics.extend(statics);
        for s in &states.bodies {
            let route = route_of(&g.maps, s.handle)?;
            let mut s = *s;
            if route.region != s.region {
                // Joined since the snapshot to a body that was in another region then.
                let (from, to) = (g.grid.origin(s.region), g.grid.origin(route.region));
                s.translation = from.offset(s.translation).relative_to(to);
                s.next_translation = from.offset(s.next_translation).relative_to(to);
            }
            per_region
                .entry(route.region)
                .or_default()
                .bodies
                .push(BodyState {
                    handle: route.inner,
                    region: RegionId::ZERO,
                    ..s
                });
        }
        for j in &states.joints {
            let route = g
                .maps
                .joints
                .get(j.index(), j.generation())
                .ok_or(PhysicsError::SnapshotMismatch)?;
            per_region
                .entry(route.region)
                .or_default()
                .joints
                .push(route.inner);
        }
        for (id, w) in g.regions.iter_mut() {
            match per_region.get_mut(id) {
                Some(mine) => {
                    mine.bodies.sort_by_key(|b| b.handle);
                    mine.joints.sort();
                    let snap = PhysicsSnapshot {
                        tick,
                        layout: w.layout(),
                        content: Content::Bodies(std::mem::take(mine)),
                    };
                    w.restore(&snap)?;
                    if let (Some(part), Content::Bodies(mine)) = (parts.get(id), &snap.content) {
                        let moving = mine.bodies.iter().filter(|s| s.kind != BodyKind::Static);
                        let moving = moving.map(|s| s.handle);
                        w.state
                            .restore_kept(moving, &part.kept, part.pairs(), part.rounds);
                    }
                }
                None => {
                    // No body here is restored: the region's buffer drops its newer slots and
                    // records the tick again, as a restore that changes nothing would.
                    w.state.tick = tick;
                    w.events.clear();
                    if let Some(buf) = w.rewind.as_mut() {
                        buf.restore(tick, |_| false, |_, _, _| false);
                    }
                    w.invalidate(false);
                    w.record_rewind();
                }
            }
        }
        if let Some(kept) = &states.kept {
            g.settle_copies(&moving, kept);
            g.settle_statics(&gone);
            for (body, _) in &moves {
                let route = route_of(&g.maps, *body)?;
                g.region_mut(route.region).state.settle_moved(route.inner);
            }
        }
        let hung = states.hung.iter().filter(|(j, _)| !g.contains_joint(*j));
        for body in hung.map(|(_, b)| *b).collect::<Vec<_>>() {
            if let Ok(route) = route_of(&g.maps, body) {
                g.region_mut(route.region).wake_up(route.inner)?;
            }
        }
        Ok(())
    }

    /// Replaces the whole grid: maps, outer state and every region.
    pub(super) fn grid_restore_full(&mut self, snap: &GridSnapshot) -> Result<(), PhysicsError> {
        let desc_world = &self.desc;
        let g = self.grid.as_deref_mut().expect("grid world");
        let grid = g.grid;
        let mut regions = BTreeMap::new();
        for (id, s) in &snap.regions {
            let mut w = match g.regions.remove(id) {
                Some(w) => w,
                None => region_world(
                    desc_world,
                    &grid,
                    &mut g.maps.handles,
                    *id,
                    s.tick,
                    &g.shapes,
                ),
            };
            w.restore(s)?;
            regions.insert(*id, w);
        }
        g.regions = regions;
        g.maps = snap.maps.clone();
        g.active = snap.active;
        g.seams = snap.seams.clone();
        self.state = snap.state.clone();
        self.take_detection_back();
        Ok(())
    }

    /// [`PhysicsWorld::restore_present`]'s filter on a grid world: the bodies that still exist
    /// with the same kind (a static one in the same region), and the joints that still exist.
    pub(super) fn grid_present(&self, states: &BodyStates, kept: &mut BodyStates) -> u32 {
        let g = self.g();
        let mut gone = 0;
        for s in &states.bodies {
            let same = g
                .maps
                .bodies
                .get(s.handle.index(), s.handle.generation())
                .is_some_and(|r| {
                    (r.region == s.region || s.kind != BodyKind::Static)
                        && g.region(r.region).body_kind(r.inner) == Some(s.kind)
                });
            if same {
                kept.bodies.push(*s);
            } else {
                gone += 1;
            }
        }
        kept.joints.extend(
            states
                .joints
                .iter()
                .copied()
                .filter(|j| g.contains_joint(*j)),
        );
        kept.regioned = true;
        gone
    }

    /// Whether this region world has anything the step would move: an awake dynamic body, one that
    /// was put to sleep and has yet to come to rest, a kinematic body, or a body that may have lost
    /// what it rests on.
    pub(super) fn wants_step(&self) -> bool {
        self.state.seam.unsettled
            || self.state.body_meta.iter().any(|(h, m)| match m.kind {
                BodyKind::Kinematic => true,
                BodyKind::Dynamic => {
                    self.is_sleeping(*h) != Some(true)
                        || self.body_velocity(*h) != Some((Vec3::ZERO, Vec3::ZERO))
                }
                BodyKind::Static => false,
            })
    }

    /// A tick for a region with nothing to move: the tick advances and held bodies are
    /// released, as a step would, without running the backend. `record` as in a full step.
    pub(super) fn skip_step(&mut self, record: bool) {
        self.state.rested.clear();
        self.release_held();
        self.events.clear();
        self.state.tick += 1;
        self.state.moves.clear();
        self.finish_step(None);
        if record {
            self.record_rewind();
        }
    }
}
