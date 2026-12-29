//! The virtual agent store (module spec, What to build 7; POP-03): every population member as a
//! record, in columns, by id and by leaf cell.

use std::collections::BTreeMap;

use euc_ecs::Resource;
use euc_math::{mix64, WorldPos};
use euc_world::{CellId, GridDesc};

use crate::route::{lerp, point_at_time};
use crate::{
    ActivityRef, AgentId, AgentKind, ArchetypeId, PopTier, PopulationError, RouteCache, RouteId,
    VirtualAgent, VirtualBand, VirtualFlags, VirtualMotion,
};

/// Every virtual agent, and the agents in a live tier whose records wait for them to come back
/// (their identity, seed and schedule stay here). Columns by slot with a free list; lookups by
/// id through an ordered index, and a list per leaf cell (slab 0) in id order. Holds the
/// [`RouteCache`] the agents' trips share. An ECS resource.
#[derive(Clone, Debug)]
pub struct VirtualAgentStore {
    grid: GridDesc,
    ids: Vec<AgentId>,
    /// Bumped when a slot's agent is removed, so stale schedule entries can tell.
    generation: Vec<u32>,
    occupied: Vec<bool>,
    kind: Vec<AgentKind>,
    archetype: Vec<ArchetypeId>,
    seed: Vec<u64>,
    tier: Vec<PopTier>,
    /// The tick of the last tier change; none for a record still in the tier it came in with.
    tier_tick: Vec<Option<u64>>,
    flags: Vec<VirtualFlags>,
    pos: Vec<WorldPos>,
    activity: Vec<ActivityRef>,
    cursor: Vec<u32>,
    motion: Vec<VirtualMotion>,
    cell: Vec<CellId>,
    /// The band of the agent's last virtual step; none before its first.
    band: Vec<Option<VirtualBand>>,
    free: Vec<u32>,
    by_id: BTreeMap<AgentId, u32>,
    /// Slots per leaf cell, in id order. Empty lists stay, so a warm city does not allocate.
    cells: BTreeMap<CellId, Vec<u32>>,
    routes: RouteCache,
    /// Slots inserted since the simulation last scheduled them.
    added: Vec<u32>,
    /// How often a member was sent somewhere, for whoever keeps what the records say.
    sent: u64,
}

impl Resource for VirtualAgentStore {}

impl VirtualAgentStore {
    pub fn new(grid: GridDesc) -> Self {
        Self {
            grid,
            ids: Vec::new(),
            generation: Vec::new(),
            occupied: Vec::new(),
            kind: Vec::new(),
            archetype: Vec::new(),
            seed: Vec::new(),
            tier: Vec::new(),
            tier_tick: Vec::new(),
            flags: Vec::new(),
            pos: Vec::new(),
            activity: Vec::new(),
            cursor: Vec::new(),
            motion: Vec::new(),
            cell: Vec::new(),
            band: Vec::new(),
            free: Vec::new(),
            by_id: BTreeMap::new(),
            cells: BTreeMap::new(),
            routes: RouteCache::default(),
            added: Vec::new(),
            sent: 0,
        }
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// Adds an agent. Refuses an id already present, a position that is not finite, and a
    /// route the store does not hold (records come in with direct trips or dwelling).
    pub fn insert(&mut self, agent: VirtualAgent) -> Result<(), PopulationError> {
        if self.by_id.contains_key(&agent.id) {
            return Err(PopulationError::DuplicateAgent(agent.id));
        }
        if !finite(agent.pos) {
            return Err(PopulationError::Invalid(format!(
                "virtual agent {:?} position is not finite",
                agent.id
            )));
        }
        if let VirtualMotion::Travel {
            from, to, route, ..
        } = agent.motion
        {
            if !finite(from) || !finite(to) {
                return Err(PopulationError::Invalid(format!(
                    "virtual agent {:?} trip is not finite",
                    agent.id
                )));
            }
            if let Some(route) = route {
                if self.routes.points(route).is_none() {
                    return Err(PopulationError::Invalid(format!(
                        "virtual agent {:?} names route {route:?}, which the store does not hold",
                        agent.id
                    )));
                }
                self.routes.acquire(route);
            }
        }
        let cell = CellId::from_world(agent.pos, 0, &self.grid);
        let slot = match self.free.pop() {
            Some(slot) => {
                let s = slot as usize;
                self.ids[s] = agent.id;
                self.occupied[s] = true;
                self.kind[s] = agent.kind;
                self.archetype[s] = agent.archetype;
                self.seed[s] = agent.seed;
                self.tier[s] = agent.tier;
                self.tier_tick[s] = None;
                self.flags[s] = agent.flags;
                self.pos[s] = agent.pos;
                self.activity[s] = agent.activity;
                self.cursor[s] = agent.cursor;
                self.motion[s] = agent.motion;
                self.cell[s] = cell;
                self.band[s] = None;
                slot
            }
            None => {
                self.ids.push(agent.id);
                self.generation.push(0);
                self.occupied.push(true);
                self.kind.push(agent.kind);
                self.archetype.push(agent.archetype);
                self.seed.push(agent.seed);
                self.tier.push(agent.tier);
                self.tier_tick.push(None);
                self.flags.push(agent.flags);
                self.pos.push(agent.pos);
                self.activity.push(agent.activity);
                self.cursor.push(agent.cursor);
                self.motion.push(agent.motion);
                self.cell.push(cell);
                self.band.push(None);
                (self.ids.len() - 1) as u32
            }
        };
        self.by_id.insert(agent.id, slot);
        self.cell_insert(cell, slot);
        self.added.push(slot);
        Ok(())
    }

    /// Takes an agent out, releasing its route.
    pub fn remove(&mut self, id: AgentId) -> Option<VirtualAgent> {
        let slot = self.by_id.remove(&id)?;
        let agent = self.agent_at(slot);
        if let VirtualMotion::Travel {
            route: Some(route), ..
        } = agent.motion
        {
            self.routes.release(route);
        }
        self.cell_remove(self.cell[slot as usize], slot);
        let s = slot as usize;
        self.occupied[s] = false;
        self.generation[s] = self.generation[s].wrapping_add(1);
        self.free.push(slot);
        Some(agent)
    }

    pub fn get(&self, id: AgentId) -> Option<VirtualAgent> {
        self.slot_of(id).map(|slot| self.agent_at(slot))
    }

    pub fn contains(&self, id: AgentId) -> bool {
        self.by_id.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Every agent's id, ascending.
    pub fn ids(&self) -> impl Iterator<Item = AgentId> + '_ {
        self.by_id.keys().copied()
    }

    /// The agents whose stored position is in the leaf `cell`, ascending. Positions are stored
    /// at each step, so an agent between steps is listed where it last was.
    pub fn in_cell(&self, cell: CellId) -> impl Iterator<Item = AgentId> + '_ {
        self.cells
            .get(&cell)
            .into_iter()
            .flatten()
            .map(|&slot| self.ids[slot as usize])
    }

    /// Marks the agent notable: it is never discarded, only virtualised. False if unknown.
    pub fn mark_notable(&mut self, id: AgentId) -> bool {
        let Some(slot) = self.slot_of(id) else {
            return false;
        };
        let f = &mut self.flags[slot as usize];
        *f = f.with(VirtualFlags::NOTABLE);
        true
    }

    /// Records the agent's tier and the tick it changed. The virtual simulation steps only
    /// [`PopTier::Virtual`] agents; an agent in a live tier belongs to its entity (POP-04).
    /// False if unknown.
    pub fn set_tier(&mut self, id: AgentId, tier: PopTier, tick: u64) -> bool {
        let Some(slot) = self.slot_of(id) else {
            return false;
        };
        let s = slot as usize;
        if self.tier[s] != tier {
            self.tier[s] = tier;
            self.tier_tick[s] = Some(tick);
        }
        true
    }

    /// The tick of the agent's last tier change; none if unknown or never changed.
    pub fn tier_since(&self, id: AgentId) -> Option<u64> {
        self.slot_of(id)
            .and_then(|slot| self.tier_tick[slot as usize])
    }

    /// Takes a virtual agent into a live `tier` at `tick`: the record keeps its place at that
    /// tick and its trip, so a demotion soon after carries on. Returns the record as promoted;
    /// none if the agent is unknown, already live, or `tier` is not a live tier.
    pub fn promote(&mut self, id: AgentId, tier: PopTier, tick: u64) -> Option<VirtualAgent> {
        let slot = self.slot_of(id)?;
        let s = slot as usize;
        if self.tier[s] != PopTier::Virtual || tier == PopTier::Virtual {
            return None;
        }
        let pos = self.position_of(slot, tick);
        let (activity, cursor, motion) = (self.activity[s], self.cursor[s], self.motion[s]);
        self.apply(slot, pos, activity, cursor, motion);
        self.tier[s] = tier;
        self.tier_tick[s] = Some(tick);
        Some(self.agent_at(slot))
    }

    /// Counts a virtual agent's tier as changed at `tick`: it stays as it is for the dwell.
    pub(crate) fn put_off(&mut self, id: AgentId, tick: u64) {
        if let Some(slot) = self.slot_of(id) {
            self.tier_tick[slot as usize] = Some(tick);
        }
    }

    /// Brings a live agent back to the virtual tier at `tick`, where its entity left it: its
    /// position and activity are written back. A dwell keeps its end; a trip under way goes
    /// on from `pos` to the same destination by the same arrival tick (at least one tick on),
    /// direct, its route released. The simulation steps it again within one near period.
    /// False if the agent is unknown, already virtual, or `pos` is not finite.
    pub fn demote(&mut self, id: AgentId, pos: WorldPos, activity: ActivityRef, tick: u64) -> bool {
        let Some(slot) = self.slot_of(id) else {
            return false;
        };
        let s = slot as usize;
        if self.tier[s] == PopTier::Virtual || !finite(pos) {
            return false;
        }
        let motion = match self.motion[s] {
            dwell @ VirtualMotion::Dwell { .. } => dwell,
            VirtualMotion::Travel {
                to,
                arrive_tick,
                dwell_ticks,
                ..
            } => VirtualMotion::Travel {
                from: pos,
                to,
                depart_tick: tick,
                arrive_tick: arrive_tick.max(tick + 1),
                dwell_ticks,
                route: None,
            },
        };
        let cursor = self.cursor[s];
        self.apply(slot, pos, activity, cursor, motion);
        self.tier[s] = PopTier::Virtual;
        self.tier_tick[s] = Some(tick);
        // A new generation drops its far-rate schedule entry; it is scheduled afresh.
        self.generation[s] = self.generation[s].wrapping_add(1);
        self.added.push(slot);
        true
    }

    /// Sends an agent off from `pos`, whatever it was doing. What is parked is not any more. False
    /// if it is unknown.
    pub(crate) fn send(
        &mut self,
        id: AgentId,
        pos: WorldPos,
        activity: ActivityRef,
        motion: VirtualMotion,
        stops: bool,
    ) -> bool {
        let Some(slot) = self.slot_of(id) else {
            return false;
        };
        let s = slot as usize;
        let cursor = self.cursor[s].wrapping_add(1);
        self.apply(slot, pos, activity, cursor, motion);
        self.flags[s] = self.flags[s].without(VirtualFlags::PARKED);
        self.set_stops(slot, stops);
        self.sent += 1;
        true
    }

    /// How often an agent was sent somewhere.
    pub(crate) fn sent(&self) -> u64 {
        self.sent
    }

    /// The trip of a live agent ends here and now, and it dwells for what its errand said.
    pub(crate) fn arrive(&mut self, id: AgentId, pos: WorldPos, tick: u64) {
        let Some(slot) = self.slot_of(id) else { return };
        let s = slot as usize;
        let (activity, cursor) = (self.activity[s], self.cursor[s]);
        if let VirtualMotion::Travel { dwell_ticks, .. } = self.motion[s] {
            let until_tick = tick + dwell_ticks;
            self.apply(
                slot,
                pos,
                activity,
                cursor,
                VirtualMotion::Dwell { until_tick },
            );
        }
    }

    pub(crate) fn set_stops(&mut self, slot: u32, stops: bool) {
        let flags = &mut self.flags[slot as usize];
        *flags = if stops {
            flags.with(VirtualFlags::STOPS)
        } else {
            flags.without(VirtualFlags::STOPS)
        };
    }

    /// Where the agent is at `tick`: where it dwells, or along its trip by time (its route's
    /// points, or a straight line). Before a trip starts it is at the trip's start, after it ends
    /// at the destination.
    pub fn position_at(&self, id: AgentId, tick: u64) -> Option<WorldPos> {
        let slot = self.slot_of(id)?;
        Some(self.position_of(slot, tick))
    }

    /// The band of the agent's last virtual step; none before its first. A live tier's
    /// checks leave it as it was.
    pub fn band(&self, id: AgentId) -> Option<VirtualBand> {
        self.slot_of(id).and_then(|slot| self.band[slot as usize])
    }

    pub fn routes(&self) -> &RouteCache {
        &self.routes
    }

    /// A hash of every record in id order, a route by its points, for determinism checks.
    pub fn state_hash(&self) -> u64 {
        let mut h = Hasher(0x7669_7274_7561_6c00);
        for &slot in self.by_id.values() {
            let a = self.agent_at(slot);
            h.u64(a.id.0);
            h.u64(a.kind as u64);
            h.u64(u64::from(a.archetype.0));
            h.u64(a.seed);
            h.u64(a.tier as u64);
            h.u64(u64::from(a.flags.0));
            h.pos(a.pos);
            h.u64(u64::from(a.activity.0));
            h.u64(u64::from(a.cursor));
            match a.motion {
                VirtualMotion::Dwell { until_tick } => {
                    h.u64(0);
                    h.u64(until_tick);
                }
                VirtualMotion::Travel {
                    from,
                    to,
                    depart_tick,
                    arrive_tick,
                    dwell_ticks,
                    route,
                } => {
                    h.u64(1);
                    h.pos(from);
                    h.pos(to);
                    h.u64(depart_tick);
                    h.u64(arrive_tick);
                    h.u64(dwell_ticks);
                    let points = route.and_then(|r| self.routes.points(r)).unwrap_or(&[]);
                    h.u64(points.len() as u64);
                    for p in points {
                        h.pos(p.pos);
                        h.u64(u64::from(p.t_s.to_bits()));
                    }
                }
            }
        }
        h.0
    }

    // ---- crate-internal access for the simulation ----

    pub(crate) fn slot_of(&self, id: AgentId) -> Option<u32> {
        self.by_id.get(&id).copied()
    }

    /// Whether `slot` still holds the agent it held at `generation`.
    pub(crate) fn is_current(&self, slot: u32, generation: u32) -> bool {
        let s = slot as usize;
        s < self.occupied.len() && self.occupied[s] && self.generation[s] == generation
    }

    #[cfg(test)]
    pub(crate) fn generation(&self, slot: u32) -> u32 {
        self.generation[slot as usize]
    }

    pub(crate) fn id_at(&self, slot: u32) -> AgentId {
        self.ids[slot as usize]
    }

    pub(crate) fn agent_at(&self, slot: u32) -> VirtualAgent {
        let s = slot as usize;
        VirtualAgent {
            id: self.ids[s],
            kind: self.kind[s],
            archetype: self.archetype[s],
            seed: self.seed[s],
            tier: self.tier[s],
            flags: self.flags[s],
            pos: self.pos[s],
            activity: self.activity[s],
            cursor: self.cursor[s],
            motion: self.motion[s],
        }
    }

    pub(crate) fn position_of(&self, slot: u32, tick: u64) -> WorldPos {
        let s = slot as usize;
        self.motion_position(self.pos[s], self.motion[s], tick)
    }

    /// Where an agent with `motion` is at `tick`; `pos` while it dwells. A trip that has ended
    /// is at its destination; one under way is along its route by the share of its ticks gone,
    /// or on the straight line.
    pub(crate) fn motion_position(
        &self,
        pos: WorldPos,
        motion: VirtualMotion,
        tick: u64,
    ) -> WorldPos {
        match motion {
            VirtualMotion::Dwell { .. } => pos,
            VirtualMotion::Travel {
                from,
                to,
                depart_tick,
                arrive_tick,
                route,
                ..
            } => {
                if tick >= arrive_tick {
                    return to;
                }
                let span = arrive_tick.saturating_sub(depart_tick);
                let f = if span == 0 {
                    1.0
                } else {
                    (tick.saturating_sub(depart_tick) as f64 / span as f64).clamp(0.0, 1.0)
                };
                match route.and_then(|r| self.routes.points(r)) {
                    Some(points) => {
                        let total = points.last().map_or(0.0, |p| f64::from(p.t_s));
                        point_at_time(points, f * total)
                    }
                    None => lerp(from, to, f),
                }
            }
        }
    }

    pub(crate) fn set_band(&mut self, slot: u32, band: VirtualBand) {
        self.band[slot as usize] = Some(band);
    }

    /// Writes a step's result: position, activity, cursor and motion. Route references move
    /// with the motion and the cell lists follow the position.
    pub(crate) fn apply(
        &mut self,
        slot: u32,
        pos: WorldPos,
        activity: ActivityRef,
        cursor: u32,
        motion: VirtualMotion,
    ) {
        let s = slot as usize;
        let old = route_of(self.motion[s]);
        let new = route_of(motion);
        if old != new {
            if let Some(r) = new {
                self.routes.acquire(r);
            }
            if let Some(r) = old {
                self.routes.release(r);
            }
        }
        self.pos[s] = pos;
        self.activity[s] = activity;
        self.cursor[s] = cursor;
        self.motion[s] = motion;
        let cell = CellId::from_world(pos, 0, &self.grid);
        if cell != self.cell[s] {
            self.cell_remove(self.cell[s], slot);
            self.cell[s] = cell;
            self.cell_insert(cell, slot);
        }
    }

    pub(crate) fn routes_mut(&mut self) -> &mut RouteCache {
        &mut self.routes
    }

    /// Hands the slots inserted since the last call to `out`, with their generations.
    pub(crate) fn drain_added(&mut self, out: &mut Vec<(u32, u32)>) {
        for &slot in &self.added {
            if self.occupied[slot as usize] {
                out.push((slot, self.generation[slot as usize]));
            }
        }
        self.added.clear();
    }

    fn cell_insert(&mut self, cell: CellId, slot: u32) {
        let id = self.ids[slot as usize];
        let ids = &self.ids;
        let list = self.cells.entry(cell).or_default();
        let at = list.partition_point(|&s| ids[s as usize] < id);
        list.insert(at, slot);
    }

    fn cell_remove(&mut self, cell: CellId, slot: u32) {
        if let Some(list) = self.cells.get_mut(&cell)
            && let Some(at) = list.iter().position(|&s| s == slot)
        {
            list.remove(at);
        }
    }
}

fn route_of(motion: VirtualMotion) -> Option<RouteId> {
    match motion {
        VirtualMotion::Travel { route, .. } => route,
        VirtualMotion::Dwell { .. } => None,
    }
}

fn finite(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

struct Hasher(u64);

impl Hasher {
    fn u64(&mut self, v: u64) {
        self.0 = mix64(self.0 ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
    }

    fn pos(&mut self, p: WorldPos) {
        self.u64(p.0.x.to_bits());
        self.u64(p.0.y.to_bits());
        self.u64(p.0.z.to_bits());
    }
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;

    use super::*;
    use crate::route::RouteKey;
    use crate::{CoarsePoint, CoarseRouter, SpawnTile};

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    fn agent(id: u64, pos: WorldPos) -> VirtualAgent {
        VirtualAgent::new(
            AgentId(id),
            AgentKind::Pedestrian,
            ArchetypeId(3),
            9,
            pos,
            ActivityRef(1),
            100,
        )
    }

    #[test]
    fn insert_get_remove_round_trip() {
        let mut store = VirtualAgentStore::new(grid());
        let a = agent(5, at(10.0, 10.0));
        store.insert(a).unwrap();
        store.insert(agent(2, at(20.0, 10.0))).unwrap();
        assert_eq!(store.len(), 2);
        assert_eq!(store.get(AgentId(5)), Some(a));
        assert_eq!(store.ids().collect::<Vec<_>>(), [AgentId(2), AgentId(5)]);
        assert!(store.mark_notable(AgentId(5)));
        assert!(store.get(AgentId(5)).unwrap().is_notable());
        assert!(store.set_tier(AgentId(5), PopTier::Minimal, 3));
        assert_eq!(store.tier_since(AgentId(5)), Some(3));
        let slot = store.slot_of(AgentId(5)).unwrap();
        let removed = store.remove(AgentId(5)).unwrap();
        assert_eq!(removed.tier, PopTier::Minimal);
        assert_eq!(store.get(AgentId(5)), None);
        assert!(!store.mark_notable(AgentId(5)));
        assert!(!store.set_tier(AgentId(5), PopTier::Virtual, 4));
        // The slot is reused, under a new generation.
        let g = store.generation(slot);
        store.insert(agent(7, at(0.0, 0.0))).unwrap();
        assert_eq!(store.slot_of(AgentId(7)), Some(slot));
        assert_eq!(g, 1);
        assert!(!store.is_current(slot, 0));
        assert!(store.is_current(slot, 1));
    }

    #[test]
    fn insert_refuses_duplicates_and_bad_positions() {
        let mut store = VirtualAgentStore::new(grid());
        store.insert(agent(1, at(0.0, 0.0))).unwrap();
        assert_eq!(
            store.insert(agent(1, at(5.0, 0.0))),
            Err(PopulationError::DuplicateAgent(AgentId(1)))
        );
        assert!(store.insert(agent(2, at(f64::NAN, 0.0))).is_err());
        let mut trip = agent(3, at(0.0, 0.0));
        trip.motion = VirtualMotion::Travel {
            from: at(0.0, 0.0),
            to: at(f64::INFINITY, 0.0),
            depart_tick: 0,
            arrive_tick: 10,
            dwell_ticks: 0,
            route: None,
        };
        assert!(store.insert(trip).is_err());
        let mut routed = agent(4, at(0.0, 0.0));
        routed.motion = VirtualMotion::Travel {
            from: at(0.0, 0.0),
            to: at(1.0, 0.0),
            depart_tick: 0,
            arrive_tick: 10,
            dwell_ticks: 0,
            route: Some(RouteId(0)),
        };
        assert!(store.insert(routed).is_err());
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn cells_list_their_agents_in_id_order() {
        let mut store = VirtualAgentStore::new(grid());
        let here = CellId::from_world(at(10.0, 10.0), 0, store.grid());
        let there = CellId::from_world(at(300.0, 10.0), 0, store.grid());
        assert_ne!(here, there);
        for id in [9, 3, 6] {
            store.insert(agent(id, at(10.0, 10.0))).unwrap();
        }
        store.insert(agent(4, at(300.0, 10.0))).unwrap();
        let list = |s: &VirtualAgentStore, c| s.in_cell(c).map(|a| a.0).collect::<Vec<_>>();
        assert_eq!(list(&store, here), [3, 6, 9]);
        assert_eq!(list(&store, there), [4]);
        let slot = store.slot_of(AgentId(6)).unwrap();
        store.apply(
            slot,
            at(300.0, 20.0),
            ActivityRef(1),
            0,
            VirtualMotion::Dwell { until_tick: 0 },
        );
        assert_eq!(list(&store, here), [3, 9]);
        assert_eq!(list(&store, there), [4, 6]);
        store.remove(AgentId(4));
        assert_eq!(list(&store, there), [6]);
    }

    struct Bend;

    impl CoarseRouter for Bend {
        fn route(
            &mut self,
            _: AgentKind,
            from: WorldPos,
            to: WorldPos,
            out: &mut Vec<CoarsePoint>,
        ) -> bool {
            out.clear();
            out.push(CoarsePoint {
                pos: from,
                t_s: 0.0,
            });
            out.push(CoarsePoint {
                pos: WorldPos(DVec3::new(to.0.x, 0.0, from.0.z)),
                t_s: 30.0,
            });
            out.push(CoarsePoint { pos: to, t_s: 40.0 });
            true
        }
    }

    fn routed_trip(store: &mut VirtualAgentStore, id: u64) -> RouteId {
        let key = RouteKey {
            kind: AgentKind::Pedestrian,
            from: SpawnTile { z: 0, x: 0 },
            to: SpawnTile { z: 1, x: 1 },
        };
        let route = match store.routes.find(&key) {
            Some(r) => r,
            None => store
                .routes_mut()
                .build(key, at(0.0, 0.0), at(30.0, 10.0), &mut Bend)
                .unwrap(),
        };
        let slot = store.slot_of(AgentId(id)).unwrap();
        store.apply(
            slot,
            at(0.0, 0.0),
            ActivityRef(2),
            1,
            VirtualMotion::Travel {
                from: at(0.0, 0.0),
                to: at(31.0, 11.0),
                depart_tick: 100,
                arrive_tick: 140,
                dwell_ticks: 0,
                route: Some(route),
            },
        );
        route
    }

    #[test]
    fn position_follows_the_trip_and_its_route() {
        let mut store = VirtualAgentStore::new(grid());
        store.insert(agent(1, at(0.0, 0.0))).unwrap();
        store.insert(agent(2, at(0.0, 0.0))).unwrap();
        // Dwelling: where it is.
        assert_eq!(store.position_at(AgentId(1), 5), Some(at(0.0, 0.0)));
        // Direct: a straight line by ticks.
        let slot = store.slot_of(AgentId(2)).unwrap();
        store.apply(
            slot,
            at(0.0, 0.0),
            ActivityRef(2),
            1,
            VirtualMotion::Travel {
                from: at(0.0, 0.0),
                to: at(100.0, 0.0),
                depart_tick: 10,
                arrive_tick: 20,
                dwell_ticks: 0,
                route: None,
            },
        );
        assert_eq!(store.position_at(AgentId(2), 0), Some(at(0.0, 0.0)));
        assert_eq!(store.position_at(AgentId(2), 15), Some(at(50.0, 0.0)));
        assert_eq!(store.position_at(AgentId(2), 25), Some(at(100.0, 0.0)));
        // Routed: the route's points by time, scaled to the trip; the destination at the end.
        routed_trip(&mut store, 1);
        assert_eq!(store.position_at(AgentId(1), 115), Some(at(15.0, 0.0)));
        assert_eq!(store.position_at(AgentId(1), 135), Some(at(30.0, 5.0)));
        assert_eq!(store.position_at(AgentId(1), 140), Some(at(31.0, 11.0)));
        assert_eq!(store.position_at(AgentId(9), 140), None);
    }

    #[test]
    fn removing_an_agent_frees_its_route() {
        let mut store = VirtualAgentStore::new(grid());
        store.insert(agent(1, at(0.0, 0.0))).unwrap();
        store.insert(agent(2, at(0.0, 0.0))).unwrap();
        let r = routed_trip(&mut store, 1);
        assert_eq!(routed_trip(&mut store, 2), r);
        assert_eq!(store.routes().refs(r), 2);
        let h = store.state_hash();
        store.remove(AgentId(1));
        assert_ne!(store.state_hash(), h);
        assert_eq!(store.routes().refs(r), 1);
        // Arriving (a dwell) drops the reference too.
        let slot = store.slot_of(AgentId(2)).unwrap();
        store.apply(
            slot,
            at(31.0, 11.0),
            ActivityRef(2),
            1,
            VirtualMotion::Dwell { until_tick: 500 },
        );
        assert!(store.routes().is_empty());
    }

    #[test]
    fn promote_and_demote_keep_the_record() {
        let mut store = VirtualAgentStore::new(grid());
        store.insert(agent(1, at(0.0, 0.0))).unwrap();
        let slot = store.slot_of(AgentId(1)).unwrap();
        store.apply(
            slot,
            at(0.0, 0.0),
            ActivityRef(4),
            2,
            VirtualMotion::Travel {
                from: at(0.0, 0.0),
                to: at(100.0, 0.0),
                depart_tick: 0,
                arrive_tick: 100,
                dwell_ticks: 30,
                route: None,
            },
        );
        assert_eq!(store.promote(AgentId(1), PopTier::Virtual, 10), None);
        let p = store.promote(AgentId(1), PopTier::Minimal, 40).unwrap();
        assert_eq!(p.pos, at(40.0, 0.0));
        assert_eq!(p.tier, PopTier::Minimal);
        assert_eq!(store.tier_since(AgentId(1)), Some(40));
        assert_eq!(store.promote(AgentId(1), PopTier::Active, 41), None);
        let g = store.generation(slot);
        // Back at a pose off the line, with a new activity: the trip goes on from there.
        assert!(!store.demote(AgentId(1), at(f64::NAN, 0.0), ActivityRef(5), 60));
        assert!(store.demote(AgentId(1), at(55.0, 3.0), ActivityRef(5), 60));
        let a = store.get(AgentId(1)).unwrap();
        assert_eq!(a.pos, at(55.0, 3.0));
        assert_eq!(a.activity, ActivityRef(5));
        assert_eq!(a.cursor, 2);
        assert_eq!(a.tier, PopTier::Virtual);
        assert_eq!(
            a.motion,
            VirtualMotion::Travel {
                from: at(55.0, 3.0),
                to: at(100.0, 0.0),
                depart_tick: 60,
                arrive_tick: 100,
                dwell_ticks: 30,
                route: None,
            }
        );
        assert_eq!(store.generation(slot), g + 1);
        assert!(!store.demote(AgentId(1), at(0.0, 0.0), ActivityRef(5), 61));
        // A dwell keeps its end.
        store.insert(agent(2, at(0.0, 0.0))).unwrap();
        store.promote(AgentId(2), PopTier::Active, 5).unwrap();
        assert!(store.demote(AgentId(2), at(1.0, 1.0), ActivityRef(1), 9));
        assert_eq!(
            store.get(AgentId(2)).unwrap().motion,
            VirtualMotion::Dwell { until_tick: 100 }
        );
    }
}
