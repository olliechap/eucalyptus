//! Interiors and portals (WPART-15): the records the manifest lists, and [`PortalGraph`], the
//! run-time graph the planner searches to decide which interiors stream.
//!
//! An **interior** is identified by an authored, world-unique [`InteriorId`] and keyed to one
//! exterior **host cell**: the cell [`GridDesc::assign`] gives the interior's bounds. Interiors
//! are not cells and use no slab bits. A **portal** joins an interior to another interior or to
//! the exterior: a door (with the door entity's guid, when it has one) or an opening, with a
//! rectangle (centre, normal, half extents).
//!
//! [`PortalGraph`] is built once from the manifest. It keeps the adjacency in sorted vectors, the
//! exterior portals by the leaf cell under their centre and the interiors by host cell, so a
//! search from a source looks at the portals near it and never at the world. It also holds door
//! state: an openness from 0 (closed) to 1 (open) and whether the portal is sealed, both set by
//! gameplay. Openings are always open. Door state is not saved: the door entity's component is,
//! and gameplay sets the portal from it when the door spawns.
//!
//! # The search
//!
//! From a source, a shortest-path search over portals: the source stands in an interior
//! ([`PortalGraph::interior_at`]) or in the exterior; legs inside one space (an interior, or the
//! exterior) are straight lines in 3D between portal centres; a sealed portal is reached but
//! never crossed; nothing past the limit is settled. Order is by distance (`f64::total_cmp`),
//! then [`PortalId`]; no hash container is used, so the same graph and source give the same
//! result on every machine, on a client and a server alike.
//!
//! # Sight
//!
//! What a source sees goes through portals in line with each other, not along the shortest path:
//! [`PortalGraph::look`] follows every line of portals from a source and gives the interiors it
//! sees into and what it sees of the exterior (WPART-40).

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use euc_ecs::EntityGuid;
use euc_math::{DAabb, DVec3, WorldPos};

use crate::view::SightVolume;
use crate::{CellId, GridDesc, InteriorId, PortalId, WorldManifest};

/// What a portal is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PortalKind {
    /// A door: open, closed or anywhere between, as gameplay sets it.
    Door,
    /// An opening with no door: always open.
    Opening,
}

/// Portal flag: the door starts open.
pub const PORTAL_STARTS_OPEN: u16 = 1;
/// Portal flag: the portal starts sealed (boarded up, locked for good): searches never cross
/// it until gameplay unseals it.
pub const PORTAL_STARTS_SEALED: u16 = 2;
/// Every portal flag this build knows.
pub const PORTAL_FLAGS: u16 = PORTAL_STARTS_OPEN | PORTAL_STARTS_SEALED;

/// One interior's entry in the manifest.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InteriorRecord {
    /// The interior's position in the manifest's interior table.
    pub index: u32,
    pub id: InteriorId,
    /// The exterior cell the interior is keyed to: the cell `GridDesc::assign` gives `bounds`.
    pub host: CellId,
    /// Where the interior's content is, in metres.
    pub bounds: DAabb,
    /// Stored (on-disk) bytes of all the interior's payloads.
    pub bytes: u32,
    pub(crate) payload_first: u32,
    pub(crate) payload_count: u16,
    pub(crate) dep_first: u32,
    pub(crate) dep_count: u16,
}

impl InteriorRecord {
    /// Number of payloads.
    pub fn payload_count(&self) -> u16 {
        self.payload_count
    }

    /// Number of assets the interior's content depends on.
    pub fn dependency_count(&self) -> u16 {
        self.dep_count
    }
}

/// One portal's entry in the manifest.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PortalRecord {
    pub id: PortalId,
    /// The interior the portal belongs to.
    pub from: InteriorId,
    /// The space on the other side: another interior, or `None` for the exterior.
    pub to: Option<InteriorId>,
    pub kind: PortalKind,
    /// [`PORTAL_STARTS_OPEN`] and [`PORTAL_STARTS_SEALED`].
    pub flags: u16,
    /// The door entity, for a door that has one.
    pub door: Option<EntityGuid>,
    /// The centre of the portal's rectangle.
    pub centre: WorldPos,
    /// The rectangle's normal: a unit vector.
    pub normal: [f32; 3],
    /// Half the rectangle's width and height, in metres.
    pub half_extents: [f32; 2],
}

/// A portal as the graph names it: the interiors it joins and the host of the one it belongs
/// to, for audio's propagation and anything else that walks the graph.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PortalLink {
    pub id: PortalId,
    pub from: InteriorId,
    /// `None`: the exterior.
    pub to: Option<InteriorId>,
    /// The host cell of `from`.
    pub host: CellId,
    pub centre: WorldPos,
    pub kind: PortalKind,
}

/// The interior streaming radii (`world.interior_stream_radius_m` and
/// `world.interior_activate_radius_m`) and the view margin (`world.portal_view_margin_m`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InteriorConfig {
    /// An interior reached within this path distance of a source is loaded (staged).
    pub stream_radius_m: f64,
    /// Within this path distance an interior is made live; one that a source sees through open
    /// portals is live from the stream radius.
    pub activate_radius_m: f64,
    /// How far from a source its view may start (WPART-40): the camera's distance from the
    /// pawn, and how far the source may go before what comes into view through a portal is read.
    pub view_margin_m: f64,
}

impl Default for InteriorConfig {
    /// 40 m and 15 m, the module spec's radii, and a 4 m view margin.
    fn default() -> Self {
        Self {
            stream_radius_m: 40.0,
            activate_radius_m: 15.0,
            view_margin_m: 4.0,
        }
    }
}

/// What the planner wants of an interior.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum InteriorWant {
    /// Its payloads read and staged; nothing live.
    Loaded,
    /// Live.
    Active,
}

#[derive(Clone, Debug)]
struct GraphInterior {
    id: InteriorId,
    host: CellId,
    bounds: DAabb,
    volume: f64,
    bytes: u32,
    /// Indices of the portals that join it, ascending by id.
    portals: Vec<u32>,
}

#[derive(Clone, Debug)]
struct GraphPortal {
    record: PortalRecord,
    from: u32,
    to: Option<u32>,
    openness: f32,
    sealed: bool,
}

impl GraphPortal {
    fn is_open(&self) -> bool {
        !self.sealed && (self.record.kind == PortalKind::Opening || self.openness > 0.0)
    }
}

/// A space a search can be in: the exterior or an interior (by index).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Space {
    Exterior,
    Interior(u32),
}

/// An `f64` ordered by `total_cmp`, for the search's queue.
#[derive(Clone, Copy, Debug)]
struct Dist(f64);

impl PartialEq for Dist {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0) == Ordering::Equal
    }
}

impl Eq for Dist {}

impl PartialOrd for Dist {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Dist {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// One interior a search reached.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Reach {
    pub(crate) interior: InteriorId,
    /// Path distance from the source, in metres; 0 when the source stands in it.
    pub(crate) distance: f64,
    /// Every portal on some path to it within the limit is open (or the source is inside).
    pub(crate) open: bool,
    /// The source stands in it.
    pub(crate) inside: bool,
}

/// What one [`PortalGraph::search`] found besides the interiors.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Searched {
    /// How many portals it looked at.
    pub(crate) examined: u32,
    /// The source stands in an interior.
    pub(crate) indoors: bool,
    /// From inside: the path distance to the nearest unsealed portal to the exterior, if one is
    /// within the limit.
    pub(crate) way_out: Option<f64>,
}

/// Which portals a [`PortalGraph::look`] sees through.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Look {
    /// The open ones, each no further than this along the line of portals: into interiors.
    Open { limit_m: f64 },
    /// Every unsealed one, open or not, however far, until the line is outside: at the exterior.
    Out,
}

/// What a [`PortalGraph::look`] saw.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sight {
    /// The interiors behind some line of portals.
    pub(crate) interiors: BTreeSet<InteriorId>,
    /// What each line of portals that leads outside shows of the exterior.
    pub(crate) outside: Vec<SightVolume>,
    /// There were too many lines of portals to follow: take everything as seen.
    pub(crate) whole: bool,
    /// How many portals were looked at.
    pub(crate) examined: u32,
}

/// Portals in one line of sight, and portals one look examines, before it gives up and takes
/// everything as seen.
const MAX_SIGHT_DEPTH: usize = 8;
const MAX_SIGHT_PORTALS: u32 = 128;

/// What a search keeps between calls, so a warm planner allocates nothing.
#[derive(Clone, Debug, Default)]
pub(crate) struct SearchScratch {
    best: BTreeMap<u32, (Dist, Space, bool)>,
    settled: BTreeSet<u32>,
    queue: BinaryHeap<Reverse<(Dist, PortalId, u32)>>,
    reached: BTreeMap<u32, (f64, bool)>,
}

/// The portal graph of one world, with door state.
#[derive(Clone, Debug)]
pub struct PortalGraph {
    grid: GridDesc,
    interiors: Vec<GraphInterior>,
    portals: Vec<GraphPortal>,
    /// Exterior portals by the leaf cell under their centre.
    exterior: BTreeMap<CellId, Vec<u32>>,
    /// Interiors by host cell.
    hosted: BTreeMap<CellId, Vec<u32>>,
    /// Door guids, ascending, with the portal index (lowest portal id first).
    doors: Vec<(EntityGuid, u32)>,
}

impl PortalGraph {
    /// The graph of `manifest`'s interiors and portals, with every door as the manifest says
    /// it starts. Linear in the interiors and portals.
    pub fn from_manifest<B: AsRef<[u8]>>(manifest: &WorldManifest<B>) -> Self {
        Self::from_records(*manifest.grid(), manifest.interiors(), manifest.portals())
    }

    /// The graph of these records, each list ascending by id, as a checked manifest gives
    /// them. A portal that names an interior the list does not have is left out.
    pub(crate) fn from_records(
        grid: GridDesc,
        interiors: impl Iterator<Item = InteriorRecord>,
        portals: impl Iterator<Item = PortalRecord>,
    ) -> Self {
        let records = portals;
        let mut interiors: Vec<GraphInterior> = interiors
            .map(|record| {
                let size = record.bounds.size();
                GraphInterior {
                    id: record.id,
                    host: record.host,
                    bounds: record.bounds,
                    volume: size.x * size.y * size.z,
                    bytes: record.bytes,
                    portals: Vec::new(),
                }
            })
            .collect();
        let index_of = |interiors: &[GraphInterior], id: InteriorId| {
            interiors
                .binary_search_by_key(&id, |i| i.id)
                .ok()
                .map(|at| at as u32)
        };
        let mut portals = Vec::new();
        let mut exterior: BTreeMap<CellId, Vec<u32>> = BTreeMap::new();
        let mut doors = Vec::new();
        for record in records {
            // The manifest checked both ends exist.
            let Some(from) = index_of(&interiors, record.from) else {
                continue;
            };
            let to = match record.to {
                Some(to) => match index_of(&interiors, to) {
                    Some(at) => Some(at),
                    None => continue,
                },
                None => None,
            };
            let at = portals.len() as u32;
            interiors[from as usize].portals.push(at);
            match to {
                Some(to) => interiors[to as usize].portals.push(at),
                None => exterior
                    .entry(CellId::from_world(record.centre, 0, &grid))
                    .or_default()
                    .push(at),
            }
            if let Some(door) = record.door {
                doors.push((door, at));
            }
            portals.push(GraphPortal {
                openness: if record.flags & PORTAL_STARTS_OPEN != 0 {
                    1.0
                } else {
                    0.0
                },
                sealed: record.flags & PORTAL_STARTS_SEALED != 0,
                record,
                from,
                to,
            });
        }
        // Portals arrive by id, so every list is ascending by id already.
        doors.sort_unstable();
        let mut hosted: BTreeMap<CellId, Vec<u32>> = BTreeMap::new();
        for (at, interior) in interiors.iter().enumerate() {
            hosted.entry(interior.host).or_default().push(at as u32);
        }
        Self {
            grid,
            interiors,
            portals,
            exterior,
            hosted,
            doors,
        }
    }

    /// Number of interiors.
    pub fn interior_count(&self) -> usize {
        self.interiors.len()
    }

    /// Number of portals.
    pub fn portal_count(&self) -> usize {
        self.portals.len()
    }

    /// Every interior, ascending by id.
    pub fn interiors(&self) -> impl ExactSizeIterator<Item = InteriorId> + '_ {
        self.interiors.iter().map(|i| i.id)
    }

    fn interior_index(&self, id: InteriorId) -> Option<usize> {
        self.interiors.binary_search_by_key(&id, |i| i.id).ok()
    }

    fn portal_index(&self, id: PortalId) -> Option<usize> {
        self.portals.binary_search_by_key(&id, |p| p.record.id).ok()
    }

    /// The interior `pos` is in: of those whose bounds hold it, the smallest, then the lowest
    /// id. Looks at the hosts whose loose bounds hold `pos`, a few cells a level.
    pub fn interior_at(&self, pos: WorldPos) -> Option<InteriorId> {
        self.interior_index_at(pos)
            .map(|at| self.interiors[at as usize].id)
    }

    fn interior_index_at(&self, pos: WorldPos) -> Option<u32> {
        if self.interiors.is_empty() || !(pos.0.x.is_finite() && pos.0.z.is_finite()) {
            return None;
        }
        let mut best: Option<(Dist, InteriorId, u32)> = None;
        for level in 0..self.grid.levels {
            // A host's loose bounds reach half a cell past it.
            let pad = self.grid.cell_size_m(level) * 0.5;
            let query = DAabb::from_center_half_extents(pos, DVec3::new(pad, 0.0, pad));
            for host in self.grid.cell_range(level, query) {
                let Some(list) = self.hosted.get(&host) else {
                    continue;
                };
                for &at in list {
                    let interior = &self.interiors[at as usize];
                    if !interior.bounds.contains_point(pos) {
                        continue;
                    }
                    let key = (Dist(interior.volume), interior.id, at);
                    if best.is_none_or(|b| key < b) {
                        best = Some(key);
                    }
                }
            }
        }
        best.map(|(_, _, at)| at)
    }

    /// The interiors whose bounds touch `bounds`, ascending by id, into `out` (cleared first).
    pub fn interiors_overlapping(&self, bounds: DAabb, out: &mut Vec<InteriorId>) {
        out.clear();
        for level in 0..self.grid.levels {
            let pad = self.grid.cell_size_m(level) * 0.5;
            let mut query = bounds;
            query.min.0.x -= pad;
            query.min.0.z -= pad;
            query.max.0.x += pad;
            query.max.0.z += pad;
            for host in self.grid.cell_range(level, query) {
                for &at in self.hosted.get(&host).into_iter().flatten() {
                    let interior = &self.interiors[at as usize];
                    if interior.bounds.intersects(bounds) {
                        out.push(interior.id);
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// The portals that join `interior`, ascending by id, into `out` (cleared first). Empty for
    /// an interior the graph does not have.
    pub fn portals(&self, interior: InteriorId, out: &mut Vec<PortalLink>) {
        out.clear();
        let Some(at) = self.interior_index(interior) else {
            return;
        };
        out.extend(self.interiors[at].portals.iter().map(|&p| self.link(p)));
    }

    fn link(&self, at: u32) -> PortalLink {
        let portal = &self.portals[at as usize];
        PortalLink {
            id: portal.record.id,
            from: portal.record.from,
            to: portal.record.to,
            host: self.interiors[portal.from as usize].host,
            centre: portal.record.centre,
            kind: portal.record.kind,
        }
    }

    /// The portal's record as the manifest lists it.
    pub fn portal(&self, id: PortalId) -> Option<&PortalRecord> {
        self.portal_index(id).map(|at| &self.portals[at].record)
    }

    /// How open the portal is: 0 closed, 1 fully open; an opening is always 1. `None` for a
    /// portal the graph does not have.
    pub fn portal_openness(&self, portal: PortalId) -> Option<f32> {
        let portal = &self.portals[self.portal_index(portal)?];
        Some(match portal.record.kind {
            PortalKind::Opening => 1.0,
            PortalKind::Door => portal.openness,
        })
    }

    /// Whether the portal is sealed. `None` for a portal the graph does not have.
    pub fn portal_sealed(&self, portal: PortalId) -> Option<bool> {
        Some(self.portals[self.portal_index(portal)?].sealed)
    }

    /// The portal whose door is `door`: the lowest portal id when several name it.
    pub fn portal_of_door(&self, door: EntityGuid) -> Option<PortalId> {
        let at = self.doors.partition_point(|(guid, _)| *guid < door);
        let (guid, portal) = self.doors.get(at)?;
        (*guid == door).then(|| self.portals[*portal as usize].record.id)
    }

    /// The host cell of `interior`.
    pub fn host(&self, interior: InteriorId) -> Option<CellId> {
        Some(self.interiors[self.interior_index(interior)?].host)
    }

    /// The bounds of `interior`.
    pub fn bounds(&self, interior: InteriorId) -> Option<DAabb> {
        Some(self.interiors[self.interior_index(interior)?].bounds)
    }

    /// Stored bytes of `interior`'s payloads.
    pub(crate) fn bytes(&self, interior: InteriorId) -> u64 {
        self.interior_index(interior)
            .map_or(0, |at| u64::from(self.interiors[at].bytes))
    }

    /// Sets a door's openness, clamped to 0 to 1. False, and nothing changes, for a portal
    /// the graph does not have or a NaN. An opening stays open.
    pub fn set_portal_openness(&mut self, portal: PortalId, openness: f32) -> bool {
        if openness.is_nan() {
            return false;
        }
        let Some(at) = self.portal_index(portal) else {
            return false;
        };
        self.portals[at].openness = openness.clamp(0.0, 1.0);
        true
    }

    /// Seals or unseals a portal: a search never crosses a sealed one. False for a portal the
    /// graph does not have.
    pub fn set_portal_sealed(&mut self, portal: PortalId, sealed: bool) -> bool {
        let Some(at) = self.portal_index(portal) else {
            return false;
        };
        self.portals[at].sealed = sealed;
        true
    }

    /// The other side of portal `at` from `space`.
    fn across(&self, at: u32, space: Space) -> Space {
        let portal = &self.portals[at as usize];
        let from = Space::Interior(portal.from);
        let to = portal.to.map_or(Space::Exterior, Space::Interior);
        if space == from {
            to
        } else {
            from
        }
    }

    /// Offers the portals of `space` reachable from `at` (at path distance `distance`) within
    /// `limit` to the search. Returns how many portals it looked at.
    #[allow(clippy::too_many_arguments)]
    fn relax(
        &self,
        space: Space,
        at: WorldPos,
        distance: f64,
        open: bool,
        skip: Option<u32>,
        limit: f64,
        scratch: &mut SearchScratch,
    ) -> u32 {
        let mut examined = 0;
        let mut offer = |p: u32, scratch: &mut SearchScratch| {
            if Some(p) == skip || scratch.settled.contains(&p) {
                return;
            }
            examined += 1;
            let portal = &self.portals[p as usize];
            let leg = at.distance(portal.record.centre);
            let d = distance + leg;
            // A NaN distance is never within the limit.
            if d.is_nan() || d > limit {
                return;
            }
            let better = scratch
                .best
                .get(&p)
                .is_none_or(|(best, _, _)| Dist(d) < *best);
            if better {
                scratch.best.insert(p, (Dist(d), space, open));
                scratch.queue.push(Reverse((Dist(d), portal.record.id, p)));
            }
        };
        self.portals_near(space, at, limit - distance, |p| offer(p, scratch));
        examined
    }

    /// Hands `each` the portals of `space`: all of an interior's, and the exterior's in the
    /// leaf cells within `reach` metres of `at`.
    fn portals_near(&self, space: Space, at: WorldPos, reach: f64, mut each: impl FnMut(u32)) {
        match space {
            Space::Interior(i) => {
                for &p in &self.interiors[i as usize].portals {
                    each(p);
                }
            }
            Space::Exterior => {
                if reach.is_nan() || reach < 0.0 {
                    return;
                }
                let query = DAabb::from_center_half_extents(at, DVec3::new(reach, 0.0, reach));
                for leaf in self.grid.cell_range(0, query) {
                    for &p in self.exterior.get(&leaf).into_iter().flatten() {
                        each(p);
                    }
                }
            }
        }
    }

    /// The space a source at `pos` is in.
    fn space_at(&self, pos: WorldPos) -> Space {
        self.interior_index_at(pos)
            .map_or(Space::Exterior, Space::Interior)
    }

    /// What a view from within `margin_m` of `eye` sees through portals in line with each
    /// other. The interior or the exterior `eye` is in is not listed for that alone.
    pub(crate) fn look(&self, eye: WorldPos, margin_m: f64, look: Look) -> Sight {
        let mut sight = Sight::default();
        if !(eye.0.x.is_finite() && eye.0.y.is_finite() && eye.0.z.is_finite()) {
            return sight;
        }
        let from = Line {
            eye,
            margin_m,
            look,
        };
        let start = self.space_at(eye);
        let mut passed = Vec::new();
        self.follow(
            &from,
            (start, eye, 0.0),
            &SightVolume::default(),
            &mut passed,
            &mut sight,
        );
        if sight.whole {
            sight.outside = vec![SightVolume::default()];
        }
        sight
    }

    /// Follows the lines of sight on from `space`, seen through the portals `passed` as
    /// `volume`, the last of them at a place and a path distance.
    fn follow(
        &self,
        from: &Line,
        (space, at, distance): (Space, WorldPos, f64),
        volume: &SightVolume,
        passed: &mut Vec<u32>,
        sight: &mut Sight,
    ) {
        let limit = match from.look {
            Look::Open { limit_m } => limit_m,
            Look::Out => f64::INFINITY,
        };
        let mut next = Vec::new();
        self.portals_near(space, at, limit - distance, |p| next.push(p));
        for p in next {
            if sight.whole {
                return;
            }
            if passed.contains(&p) {
                continue;
            }
            sight.examined += 1;
            if sight.examined > MAX_SIGHT_PORTALS {
                sight.whole = true;
                return;
            }
            let portal = &self.portals[p as usize];
            let clear = match from.look {
                Look::Open { .. } => portal.is_open(),
                Look::Out => !portal.sealed,
            };
            let d = distance + at.distance(portal.record.centre);
            if !clear || d.is_nan() || d > limit {
                continue;
            }
            let Some(beyond) = volume.through(&portal.record, from.eye, from.margin_m) else {
                continue;
            };
            let other = self.across(p, space);
            match other {
                Space::Interior(i) => {
                    sight.interiors.insert(self.interiors[i as usize].id);
                }
                Space::Exterior => {
                    sight.outside.push(beyond.clone());
                    // Back in through another door is no more of the exterior.
                    if from.look == Look::Out {
                        continue;
                    }
                }
            }
            if passed.len() + 1 == MAX_SIGHT_DEPTH {
                sight.whole = true;
                return;
            }
            passed.push(p);
            self.follow(
                from,
                (other, portal.record.centre, d),
                &beyond,
                passed,
                sight,
            );
            passed.pop();
        }
    }

    /// The interiors reachable from `source` within `limit` metres of path, ascending by id,
    /// into `out` (cleared first).
    pub(crate) fn search(
        &self,
        source: WorldPos,
        limit: f64,
        scratch: &mut SearchScratch,
        out: &mut Vec<Reach>,
    ) -> Searched {
        out.clear();
        scratch.best.clear();
        scratch.settled.clear();
        scratch.queue.clear();
        scratch.reached.clear();
        if !(source.0.x.is_finite() && source.0.y.is_finite() && source.0.z.is_finite()) {
            return Searched::default();
        }
        let start = self.space_at(source);
        let mut way_out = None;
        if let Space::Interior(at) = start {
            scratch.reached.insert(at, (0.0, true));
        }
        let mut examined = self.relax(start, source, 0.0, true, None, limit, scratch);
        while let Some(Reverse((Dist(d), _, p))) = scratch.queue.pop() {
            let Some(&(best, from, open)) = scratch.best.get(&p) else {
                continue;
            };
            if best.0.total_cmp(&d) != Ordering::Equal || !scratch.settled.insert(p) {
                continue;
            }
            let portal = &self.portals[p as usize];
            if portal.sealed {
                continue;
            }
            let open = open && portal.is_open();
            let other = self.across(p, from);
            if other == Space::Exterior && start != Space::Exterior && way_out.is_none() {
                // Portals settle nearest first.
                way_out = Some(d);
            }
            if let Space::Interior(i) = other {
                let entry = scratch.reached.entry(i).or_insert((d, open));
                if d < entry.0 {
                    entry.0 = d;
                }
                entry.1 |= open;
            }
            examined += self.relax(
                other,
                portal.record.centre,
                d,
                open,
                Some(p),
                limit,
                scratch,
            );
        }
        let inside = match start {
            Space::Interior(at) => Some(at),
            Space::Exterior => None,
        };
        out.extend(
            scratch
                .reached
                .iter()
                .map(|(&at, &(distance, open))| Reach {
                    interior: self.interiors[at as usize].id,
                    distance,
                    open,
                    inside: inside == Some(at),
                }),
        );
        out.sort_unstable_by_key(|r| r.interior);
        Searched {
            examined,
            indoors: inside.is_some(),
            way_out,
        }
    }
}

/// The start of a [`PortalGraph::look`].
struct Line {
    eye: WorldPos,
    margin_m: f64,
    look: Look,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn interior(index: u32, id: u32, min: [f64; 3], max: [f64; 3]) -> InteriorRecord {
        let grid = GridDesc::default();
        let bounds = DAabb {
            min: pos(min[0], min[1], min[2]),
            max: pos(max[0], max[1], max[2]),
        };
        InteriorRecord {
            index,
            id: InteriorId(id),
            host: grid.assign(bounds).cell,
            bounds,
            bytes: 0,
            payload_first: 0,
            payload_count: 0,
            dep_first: 0,
            dep_count: 0,
        }
    }

    fn door(id: u32, from: u32, to: Option<u32>, guid: Option<u64>, at: WorldPos) -> PortalRecord {
        PortalRecord {
            id: PortalId(id),
            from: InteriorId(from),
            to: to.map(InteriorId),
            kind: PortalKind::Door,
            flags: 0,
            door: guid.map(EntityGuid),
            centre: at,
            normal: [1.0, 0.0, 0.0],
            half_extents: [0.5, 1.0],
        }
    }

    /// A hall (1, large), a closet inside it (2, small), and a twin closet (3) with the same
    /// bounds as 2; an opening (4) far away.
    fn graph() -> PortalGraph {
        let interiors = [
            interior(0, 1, [0.0, 0.0, 0.0], [20.0, 5.0, 20.0]),
            interior(1, 2, [5.0, 0.0, 5.0], [8.0, 3.0, 8.0]),
            interior(2, 3, [5.0, 0.0, 5.0], [8.0, 3.0, 8.0]),
            interior(3, 4, [300.0, 0.0, 300.0], [304.0, 3.0, 304.0]),
        ];
        let mut opening = door(40, 4, None, None, pos(300.0, 1.0, 302.0));
        opening.kind = PortalKind::Opening;
        let portals = [
            door(10, 1, None, Some(0xD00D), pos(0.0, 1.0, 10.0)),
            door(20, 2, Some(1), Some(0xBEEF), pos(5.0, 1.0, 6.0)),
            door(30, 3, Some(1), Some(0xBEEF), pos(5.0, 1.0, 7.0)),
            opening,
        ];
        PortalGraph::from_records(
            GridDesc::default(),
            interiors.into_iter(),
            portals.into_iter(),
        )
    }

    #[test]
    fn interior_at_picks_the_smallest_then_lowest_id() {
        let g = graph();
        assert_eq!(g.interior_at(pos(1.0, 1.0, 1.0)), Some(InteriorId(1)));
        // 2 and 3 are both smaller than the hall and the same size: the lower id.
        assert_eq!(g.interior_at(pos(6.0, 1.0, 6.0)), Some(InteriorId(2)));
        assert_eq!(g.interior_at(pos(6.0, 4.0, 6.0)), Some(InteriorId(1)));
        assert_eq!(g.interior_at(pos(-1.0, 1.0, 1.0)), None);
        assert_eq!(g.interior_at(pos(302.0, 1.0, 302.0)), Some(InteriorId(4)));
        assert_eq!(g.interior_at(pos(f64::NAN, 1.0, 1.0)), None);
        let mut links = Vec::new();
        g.portals(InteriorId(1), &mut links);
        let ids: Vec<_> = links.iter().map(|l| l.id).collect();
        assert_eq!(ids, [PortalId(10), PortalId(20), PortalId(30)]);
        assert!(links.iter().all(|l| l.host == g.host(l.from).unwrap()));
        g.portals(InteriorId(99), &mut links);
        assert!(links.is_empty());
    }

    #[test]
    fn door_guids_map_to_portals() {
        let g = graph();
        assert_eq!(g.portal_of_door(EntityGuid(0xD00D)), Some(PortalId(10)));
        // Two portals name the same door: the lower id.
        assert_eq!(g.portal_of_door(EntityGuid(0xBEEF)), Some(PortalId(20)));
        assert_eq!(g.portal_of_door(EntityGuid(0xF00D)), None);
    }

    #[test]
    fn set_portal_openness_clamps_and_refuses_unknown() {
        let mut g = graph();
        assert_eq!(g.portal_openness(PortalId(10)), Some(0.0));
        assert!(g.set_portal_openness(PortalId(10), 0.25));
        assert_eq!(g.portal_openness(PortalId(10)), Some(0.25));
        assert!(g.set_portal_openness(PortalId(10), 7.0));
        assert_eq!(g.portal_openness(PortalId(10)), Some(1.0));
        assert!(g.set_portal_openness(PortalId(10), -3.0));
        assert_eq!(g.portal_openness(PortalId(10)), Some(0.0));
        assert!(!g.set_portal_openness(PortalId(10), f32::NAN));
        assert_eq!(g.portal_openness(PortalId(10)), Some(0.0));
        assert!(!g.set_portal_openness(PortalId(11), 1.0));
        assert_eq!(g.portal_openness(PortalId(11)), None);
        // An opening is always open.
        assert!(g.set_portal_openness(PortalId(40), 0.0));
        assert_eq!(g.portal_openness(PortalId(40)), Some(1.0));
        assert!(g.set_portal_sealed(PortalId(10), true));
        assert_eq!(g.portal_sealed(PortalId(10)), Some(true));
        assert!(!g.set_portal_sealed(PortalId(11), true));
    }

    /// Three rooms in a row along x, 10 m each, doors in line at z = 5: 1 opens outside at x = 0,
    /// 1 to 2 at x = 10, 2 to 3 at x = 20.
    fn row() -> PortalGraph {
        let room = |id: u32| {
            let x = f64::from(id - 1) * 10.0;
            interior(id - 1, id, [x, 0.0, 0.0], [x + 10.0, 4.0, 10.0])
        };
        let portals = [
            door(1, 1, None, None, pos(0.0, 1.0, 5.0)),
            door(2, 2, Some(1), None, pos(10.0, 1.0, 5.0)),
            door(3, 3, Some(2), None, pos(20.0, 1.0, 5.0)),
        ];
        PortalGraph::from_records(
            GridDesc::default(),
            [room(1), room(2), room(3)].into_iter(),
            portals.into_iter(),
        )
    }

    #[test]
    fn a_look_goes_through_open_doors_in_line_as_far_as_its_limit() {
        let mut g = row();
        let ids = |sight: &Sight| sight.interiors.iter().map(|id| id.0).collect::<Vec<_>>();
        let eye = pos(-5.0, 1.0, 5.0);
        let open = |limit_m: f64| Look::Open { limit_m };
        assert_eq!(ids(&g.look(eye, 0.0, open(40.0))), [0u32; 0]);
        for id in 1..=3 {
            g.set_portal_openness(PortalId(id), 1.0);
        }
        let sight = g.look(eye, 0.0, open(40.0));
        assert_eq!(ids(&sight), [1, 2, 3]);
        assert!(!sight.whole && sight.outside.is_empty());
        // 5 m to the first door, 15 to the second.
        assert_eq!(ids(&g.look(eye, 0.0, open(16.0))), [1, 2]);
        // Off to the side the second door is out of line.
        assert_eq!(ids(&g.look(pos(-5.0, 1.0, 9.0), 0.0, open(40.0))), [1]);
        assert_eq!(
            ids(&g.look(pos(f64::NAN, 0.0, 0.0), 0.0, open(40.0))),
            [0; 0]
        );
    }

    #[test]
    fn a_look_out_goes_through_closed_doors_and_never_a_sealed_one() {
        let mut g = row();
        let eye = pos(29.0, 1.0, 5.0);
        let leaf = |x: f64, z: f64| {
            DAabb::from_center_half_extents(pos(x, 1.0, z), DVec3::new(1.0, 1.0, 1.0))
        };
        let sight = g.look(eye, 0.0, Look::Out);
        assert_eq!(sight.outside.len(), 1);
        assert!(sight.outside[0].touches(leaf(-100.0, 5.0)));
        assert!(!sight.outside[0].touches(leaf(-100.0, 20.0)));
        assert!(!sight.outside[0].touches(leaf(100.0, 5.0)));
        g.set_portal_sealed(PortalId(2), true);
        assert!(g.look(eye, 0.0, Look::Out).outside.is_empty());
    }

    #[test]
    fn a_look_with_too_many_doors_takes_everything_as_seen() {
        // A hall with 200 doors to the street along one wall.
        let doors =
            (0..200u32).map(|i| door(i + 1, 1, None, None, pos(f64::from(i) * 2.0, 1.0, 0.0)));
        let hall = interior(0, 1, [0.0, 0.0, 0.0], [400.0, 5.0, 50.0]);
        let g = PortalGraph::from_records(GridDesc::default(), [hall].into_iter(), doors);
        let sight = g.look(pos(200.0, 1.0, 45.0), 0.0, Look::Out);
        assert!(sight.whole && sight.examined <= MAX_SIGHT_PORTALS + 1);
        assert_eq!(sight.outside.len(), 1);
        assert!(sight.outside[0].touches(DAabb::from_center_half_extents(
            pos(200.0, 1.0, 900.0),
            DVec3::new(1.0, 1.0, 1.0)
        )));
    }

    #[test]
    fn the_search_never_crosses_a_sealed_portal() {
        let mut g = graph();
        let mut scratch = SearchScratch::default();
        let mut out = Vec::new();
        g.search(pos(-5.0, 1.0, 10.0), 100.0, &mut scratch, &mut out);
        let ids: Vec<_> = out.iter().map(|r| r.interior).collect();
        assert_eq!(ids, [InteriorId(1), InteriorId(2), InteriorId(3)]);
        assert_eq!(out[0].distance, 5.0);
        assert!(!out[0].open, "the street door is closed");
        g.set_portal_sealed(PortalId(10), true);
        g.search(pos(-5.0, 1.0, 10.0), 100.0, &mut scratch, &mut out);
        assert!(out.is_empty());
        // From inside, the source's own interior is reached at 0 and open.
        g.search(pos(6.0, 1.0, 6.0), 100.0, &mut scratch, &mut out);
        assert_eq!(out[0].interior, InteriorId(1));
        let closet = out.iter().find(|r| r.interior == InteriorId(2)).unwrap();
        assert!(closet.inside && closet.open && closet.distance == 0.0);
    }
}
