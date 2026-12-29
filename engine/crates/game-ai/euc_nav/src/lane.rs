//! Lane graphs (NAV-06): directed lanes cooked from road splines, joined across cell edges and
//! through junctions, with lane changes between parallel lanes, signal slots, and A* routes on
//! time.
//!
//! The graph is made of [`LaneChunk`]s, one per cell, cooked by `euc_nav_build`. A lane is named
//! by its [`LaneKey`] (road, lane, way) and the road distance `s` where it is entered, so the
//! graph joins a lane to the one entered where it is left whenever both are loaded, whichever
//! cell arrives first; junction connectors name their lanes the same way. Chunk geometry is
//! cell-local `f32` around the chunk's origin; everything public is `WorldPos`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use euc_math::{Vec3, WorldPos};

use crate::lane_follow::{flatten_route, LaneRoute, RouteVia};
use crate::{LaneSettings, NavError};

/// Bits of a [`LaneId`] that hold the slot.
const SLOT_BITS: u32 = 20;
/// Most lanes a graph holds at once.
pub const MAX_LOADED_LANES: usize = 1 << SLOT_BITS;
const GENERATION_MASK: u16 = 0x0fff;
/// Lane ends this close along their road (in centimetres) are the same place.
const JOIN_TOLERANCE_CM: i64 = 5;
/// What [`LaneGraph::nearest_lane`] allows for rounding when it passes over a lane.
const PASS_OVER_M: f32 = 0.01;
/// The slowest speed routing divides by, so lanes with no limit (sidewalks) still cost time.
const MIN_ROUTE_SPEED_MPS: f32 = 0.5;

/// A lane in a [`LaneGraph`]: a 20-bit slot and a 12-bit generation. The id stops resolving
/// when its chunk is removed, even after the slot is reused.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct LaneId(u32);

impl LaneId {
    fn new(slot: u32, generation: u16) -> Self {
        Self((u32::from(generation & GENERATION_MASK) << SLOT_BITS) | slot)
    }

    /// The slot the lane is stored in.
    pub fn slot(self) -> u32 {
        self.0 & ((1 << SLOT_BITS) - 1)
    }

    /// The slot's generation when the id was made.
    pub fn generation(self) -> u16 {
        (self.0 >> SLOT_BITS) as u16
    }

    pub fn to_bits(self) -> u32 {
        self.0
    }

    /// An id from raw bits; it resolves only if they name a loaded lane.
    pub fn from_bits(bits: u32) -> Self {
        Self(bits)
    }
}

/// One lane of one road spline, one way: the name a lane has in every cell it runs through.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct LaneKey {
    /// The road spline's id in its world.
    pub road: u32,
    /// The lane's index on its road.
    pub lane: u8,
    /// True when traffic runs against the way the spline was drawn.
    pub reverse: bool,
}

/// The cell a chunk belongs to, as its owner numbers cells (a world's `CellId` bits).
/// Navigation does not read it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct LaneChunkKey(pub u64);

/// A junction, numbered by the world's road cook.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct JunctionId(pub u32);

/// The signal on one approach (arm) of a junction. Population's traffic controller writes its
/// state; navigation reads it for route costs and hands it to drivers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SignalSlotId {
    pub junction: JunctionId,
    /// The arm's index in the junction.
    pub arm: u8,
}

/// What a signal shows. `Off` is a junction with no signal working, the state of every slot
/// until it is written.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum SignalState {
    #[default]
    Off,
    Green,
    Amber,
    Red,
}

/// What may use a lane.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum LaneKind {
    Car,
    Bus,
    Bike,
    Tram,
    Rail,
    Sidewalk,
    Parking,
}

impl LaneKind {
    /// Every kind, in code order.
    pub const ALL: [LaneKind; 7] = [
        LaneKind::Car,
        LaneKind::Bus,
        LaneKind::Bike,
        LaneKind::Tram,
        LaneKind::Rail,
        LaneKind::Sidewalk,
        LaneKind::Parking,
    ];

    /// The kind's number in `.mlane`: 0 to 6, in declaration order.
    pub const fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(code: u8) -> Option<LaneKind> {
        Self::ALL.get(usize::from(code)).copied()
    }

    /// Kinds that share a road surface join through junctions and change into each other:
    /// cars, buses and bikes; trams; rail. Sidewalks and parking lanes join nothing (the
    /// sidewalk graph is NAV-09's).
    pub const fn road_group(self) -> Option<u8> {
        match self {
            LaneKind::Car | LaneKind::Bus | LaneKind::Bike => Some(0),
            LaneKind::Tram => Some(1),
            LaneKind::Rail => Some(2),
            LaneKind::Sidewalk | LaneKind::Parking => None,
        }
    }
}

/// A set of [`LaneKind`]s, one bit per kind code.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct LaneKindMask(pub u8);

impl LaneKindMask {
    pub const NONE: LaneKindMask = LaneKindMask(0);
    pub const ALL: LaneKindMask = LaneKindMask(0x7f);

    pub const fn of(kind: LaneKind) -> LaneKindMask {
        LaneKindMask(1 << kind.code())
    }

    #[must_use]
    pub const fn with(self, kind: LaneKind) -> LaneKindMask {
        LaneKindMask(self.0 | (1 << kind.code()))
    }

    pub const fn contains(self, kind: LaneKind) -> bool {
        self.0 & (1 << kind.code()) != 0
    }
}

/// One lane as cooked into a chunk: a polyline in travel order.
#[derive(Clone, PartialEq, Debug)]
pub struct ChunkLane {
    pub key: LaneKey,
    pub kind: LaneKind,
    pub width_m: f32,
    pub speed_limit_mps: f32,
    /// Road distance where the lane is entered and left. For a reverse lane the entry is the
    /// greater.
    pub s_entry_m: f32,
    pub s_exit_m: f32,
    /// The centre line in travel order, as offsets from [`LaneChunk::origin`]; at least two
    /// points.
    pub points: Vec<Vec3>,
    /// The parallel lane a vehicle may change into on its left and right, as indices into
    /// [`LaneChunk::lanes`].
    pub left: Option<u16>,
    pub right: Option<u16>,
}

/// A curve through a junction from the end of one lane to the start of another. It names its
/// lanes by key and road distance, so either may be in another chunk.
#[derive(Clone, PartialEq, Debug)]
pub struct ChunkConnector {
    pub from: LaneKey,
    /// Where `from` is left.
    pub from_s_m: f32,
    pub to: LaneKey,
    /// Where `to` is entered.
    pub to_s_m: f32,
    pub junction: JunctionId,
    /// The arm `from` arrives on; its signal slot is `(junction, arm_in)`.
    pub arm_in: u8,
    /// The tightest radius on the curve, in metres (10 km for a straight one).
    pub min_radius_m: f32,
    /// The curve from the end of `from` to the start of `to`, as offsets from the chunk's
    /// origin; at least two points.
    pub points: Vec<Vec3>,
}

/// A junction centred in the chunk's cell.
#[derive(Clone, PartialEq, Debug)]
pub struct ChunkJunction {
    pub id: JunctionId,
    /// Its centre, as an offset from the chunk's origin.
    pub pos: Vec3,
    pub radius_m: f32,
    /// The arms that have a signal slot (those with a lane arriving), ascending.
    pub signal_arms: Vec<u8>,
}

/// The cooked lanes of one cell, the junctions centred in it and their connectors (`.mlane`).
#[derive(Clone, PartialEq, Debug)]
pub struct LaneChunk {
    pub key: LaneChunkKey,
    /// The position the chunk's offsets are from.
    pub origin: WorldPos,
    pub lanes: Vec<ChunkLane>,
    pub connectors: Vec<ChunkConnector>,
    pub junctions: Vec<ChunkJunction>,
}

fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

impl LaneChunk {
    /// Checks everything the graph relies on. `decode` and `insert_chunk` call it.
    pub fn validate(&self) -> Result<(), NavError> {
        let bad = NavError::BadLaneChunk;
        let o = self.origin.0;
        if !(o.x.is_finite() && o.y.is_finite() && o.z.is_finite()) {
            return Err(bad("the origin is not a number"));
        }
        if self.lanes.len() > usize::from(u16::MAX) {
            return Err(bad("more than 65,535 lanes"));
        }
        let mut entries = BTreeSet::new();
        for lane in &self.lanes {
            if lane.points.len() < 2 || !lane.points.iter().all(|p| finite3(*p)) {
                return Err(bad(
                    "a lane has fewer than two points or a point that is not a number",
                ));
            }
            if polyline_length(&lane.points) <= 0.0 {
                return Err(bad("a lane has no length"));
            }
            if !(lane.width_m > 0.0
                && lane.width_m.is_finite()
                && lane.speed_limit_mps >= 0.0
                && lane.speed_limit_mps.is_finite()
                && lane.s_entry_m.is_finite()
                && lane.s_exit_m.is_finite()
                && lane.s_entry_m >= 0.0
                && lane.s_exit_m >= 0.0)
            {
                return Err(bad("a lane has a bad width, speed limit or span"));
            }
            let forward = lane.s_exit_m > lane.s_entry_m;
            if forward == lane.key.reverse || lane.s_exit_m == lane.s_entry_m {
                return Err(bad("a lane's span runs against its way"));
            }
            for side in [lane.left, lane.right].into_iter().flatten() {
                if usize::from(side) >= self.lanes.len() {
                    return Err(bad("a lane's neighbour is out of range"));
                }
            }
            if !entries.insert((lane.key, s_cm(lane.s_entry_m))) {
                return Err(bad("two lanes have one key and entry"));
            }
        }
        for c in &self.connectors {
            if c.points.len() < 2 || !c.points.iter().all(|p| finite3(*p)) {
                return Err(bad(
                    "a connector has fewer than two points or a point that is not a number",
                ));
            }
            if !(c.min_radius_m > 0.0
                && c.min_radius_m.is_finite()
                && c.from_s_m.is_finite()
                && c.to_s_m.is_finite())
            {
                return Err(bad("a connector has a bad radius or span"));
            }
        }
        for j in &self.junctions {
            if !finite3(j.pos) || !(j.radius_m > 0.0 && j.radius_m.is_finite()) {
                return Err(bad("a junction has a bad centre or radius"));
            }
            if j.signal_arms.windows(2).any(|w| w[0] >= w[1]) {
                return Err(bad("a junction's signal arms are not ascending"));
            }
        }
        Ok(())
    }
}

pub(crate) fn s_cm(s_m: f32) -> i64 {
    (f64::from(s_m) * 100.0).round() as i64
}

pub(crate) fn polyline_length(points: &[Vec3]) -> f32 {
    points.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// A loaded lane.
#[derive(Clone, Debug)]
pub struct Lane {
    key: LaneKey,
    kind: LaneKind,
    width_m: f32,
    speed_limit_mps: f32,
    s_entry_m: f32,
    s_exit_m: f32,
    chunk: LaneChunkKey,
    origin: WorldPos,
    points: Vec<Vec3>,
    /// Distance along the lane at each point.
    dist: Vec<f32>,
    left: Option<LaneId>,
    right: Option<LaneId>,
    /// The middle of the box round the points, and the furthest a point is from it.
    middle: Vec3,
    reach_m: f32,
}

impl Lane {
    pub fn key(&self) -> LaneKey {
        self.key
    }

    pub fn kind(&self) -> LaneKind {
        self.kind
    }

    pub fn width_m(&self) -> f32 {
        self.width_m
    }

    pub fn speed_limit_mps(&self) -> f32 {
        self.speed_limit_mps
    }

    /// Road distance where the lane is entered.
    pub fn s_entry_m(&self) -> f32 {
        self.s_entry_m
    }

    /// Road distance where the lane is left.
    pub fn s_exit_m(&self) -> f32 {
        self.s_exit_m
    }

    pub fn chunk(&self) -> LaneChunkKey {
        self.chunk
    }

    /// Length of the centre line.
    pub fn length_m(&self) -> f32 {
        *self.dist.last().unwrap_or(&0.0)
    }

    /// The parallel lane a vehicle may change into on its left, if loaded.
    pub fn left(&self) -> Option<LaneId> {
        self.left
    }

    pub fn right(&self) -> Option<LaneId> {
        self.right
    }

    /// The centre line's points in travel order.
    pub fn points(&self) -> impl Iterator<Item = WorldPos> + '_ {
        self.points.iter().map(|p| self.origin.offset(*p))
    }

    pub(crate) fn local_at(&self, offset_m: f32) -> (Vec3, Vec3) {
        let d = offset_m.clamp(0.0, self.length_m());
        let i = match self.dist.partition_point(|x| *x <= d) {
            0 => 0,
            n => (n - 1).min(self.points.len() - 2),
        };
        let (a, b) = (self.points[i], self.points[i + 1]);
        let seg = self.dist[i + 1] - self.dist[i];
        let t = if seg > 0.0 {
            (d - self.dist[i]) / seg
        } else {
            0.0
        };
        (a.lerp(b, t.clamp(0.0, 1.0)), (b - a).normalize_or_zero())
    }

    /// The middle of the box round the lane, and the furthest a point of it is from there.
    pub fn bounds(&self) -> (WorldPos, f32) {
        (self.origin.offset(self.middle), self.reach_m)
    }

    /// The point `offset_m` along the centre line, clamped to the lane.
    pub fn point_at(&self, offset_m: f32) -> WorldPos {
        self.origin.offset(self.local_at(offset_m).0)
    }

    /// The direction of travel `offset_m` along the lane.
    pub fn direction_at(&self, offset_m: f32) -> Vec3 {
        self.local_at(offset_m).1
    }

    /// The nearest point of the centre line to `pos`: its offset along the lane and the
    /// distance to it.
    pub fn project(&self, pos: WorldPos) -> (f32, f32) {
        let p = pos.relative_to(self.origin);
        let mut best = (0.0, f32::INFINITY);
        for (i, w) in self.points.windows(2).enumerate() {
            let (q, t) = closest(w[0], w[1], p);
            let d = (p - q).length();
            if d < best.1 {
                best = (self.dist[i] + t * (self.dist[i + 1] - self.dist[i]), d);
            }
        }
        best
    }

    /// The local points from `a` to `b` along the lane (`a <= b`), ends included.
    pub(crate) fn slice(&self, a: f32, b: f32, out: &mut Vec<WorldPos>) {
        out.push(self.point_at(a));
        for (p, d) in self.points.iter().zip(&self.dist) {
            if *d > a && *d < b {
                out.push(self.origin.offset(*p));
            }
        }
        out.push(self.point_at(b));
    }
}

pub(crate) fn closest(a: Vec3, b: Vec3, p: Vec3) -> (Vec3, f32) {
    let ab = b - a;
    let len2 = ab.dot(ab);
    let t = if len2 > 0.0 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t, t)
}

/// How one lane leads to the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConnectorKind {
    /// The same lane in the next cell.
    Continue,
    /// A curve through a junction.
    Junction {
        junction: JunctionId,
        signal: SignalSlotId,
    },
}

/// A way out of the end of a lane.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaneConnector {
    pub to: LaneId,
    pub kind: ConnectorKind,
    /// Length of the curve (zero for a continuation).
    pub length_m: f32,
    /// Tightest radius on the curve (10 km for a continuation).
    pub min_radius_m: f32,
    /// The connector's chunk and index in it, for its curve.
    pub(crate) curve: Option<(LaneChunkKey, u32)>,
}

/// What a route may use and how it weighs time, supplied by the caller (behaviour's driver
/// task, population). It carries the vehicle's footprint, so navigation reads no vehicle types.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaneCost {
    pub kinds: LaneKindMask,
    /// Lanes narrower than this are skipped.
    pub width_m: f32,
    /// Junction connectors tighter than this are skipped.
    pub min_turn_radius_m: f32,
    /// Seconds per second of a lane's congestion (population writes congestion).
    pub congestion_weight: f32,
    /// Seconds added for a junction approach whose signal is red now.
    pub signal_weight: f32,
}

impl Default for LaneCost {
    fn default() -> Self {
        Self {
            kinds: LaneKindMask::of(LaneKind::Car),
            width_m: 0.0,
            min_turn_radius_m: 0.0,
            congestion_weight: 1.0,
            signal_weight: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
struct Slot {
    generation: u16,
    lane: Option<Lane>,
}

#[derive(Clone, Debug)]
struct LoadedChunk {
    origin: WorldPos,
    slots: Vec<u32>,
    connectors: Vec<ChunkConnector>,
    junctions: Vec<ChunkJunction>,
}

/// The loaded lane network: chunks in and out as their cells stream, lanes joined by key
/// across cell edges and through junctions.
#[derive(Clone, Debug, Default)]
pub struct LaneGraph {
    settings: LaneSettings,
    slots: Vec<Slot>,
    free: Vec<u32>,
    chunks: BTreeMap<LaneChunkKey, LoadedChunk>,
    entries: BTreeMap<(LaneKey, i64), u32>,
    exits: BTreeMap<(LaneKey, i64), u32>,
    successors: Vec<Vec<LaneConnector>>,
    approach: Vec<Option<SignalSlotId>>,
    congestion: Vec<f32>,
    /// One entry for each signal slot of the loaded junctions.
    signals: BTreeMap<SignalSlotId, SignalState>,
    max_speed_mps: f32,
    revision: u64,
}

fn find_near(map: &BTreeMap<(LaneKey, i64), u32>, key: LaneKey, s_m: f32) -> Option<u32> {
    let at = s_cm(s_m);
    map.range((key, at - JOIN_TOLERANCE_CM)..=(key, at + JOIN_TOLERANCE_CM))
        .min_by_key(|((_, s), slot)| ((s - at).abs(), **slot))
        .map(|(_, slot)| *slot)
}

impl LaneGraph {
    pub fn new(settings: LaneSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    pub fn settings(&self) -> &LaneSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: LaneSettings) {
        self.settings = settings;
    }

    /// Goes up each time a chunk comes or goes. Lane ids and connectors kept from before may be
    /// stale.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Loaded lanes.
    pub fn lane_count(&self) -> usize {
        self.slots.iter().filter(|s| s.lane.is_some()).count()
    }

    /// Slots ever used: loaded lanes plus free slots waiting for reuse.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// The loaded chunks, ascending.
    pub fn chunk_keys(&self) -> impl Iterator<Item = LaneChunkKey> + '_ {
        self.chunks.keys().copied()
    }

    /// Every loaded lane, by slot.
    pub fn lanes(&self) -> impl Iterator<Item = (LaneId, &Lane)> {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            s.lane
                .as_ref()
                .map(|l| (LaneId::new(i as u32, s.generation), l))
        })
    }

    /// Puts a chunk's lanes into the graph and joins them to what is loaded. A chunk with the
    /// same key is replaced. Nothing changes if the chunk is refused.
    pub fn insert_chunk(&mut self, chunk: LaneChunk) -> Result<(), NavError> {
        chunk.validate()?;
        let replaced = self.chunks.get(&chunk.key);
        for lane in &chunk.lanes {
            let key = (lane.key, s_cm(lane.s_entry_m));
            if let Some(slot) = self.entries.get(&key)
                && !replaced.is_some_and(|c| c.slots.contains(slot))
            {
                return Err(NavError::BadLaneChunk(
                    "a lane is already loaded from another chunk",
                ));
            }
        }
        let loaded = self.lane_count() - replaced.map_or(0, |c| c.slots.len());
        if loaded + chunk.lanes.len() > MAX_LOADED_LANES {
            return Err(NavError::BadLaneChunk("more lanes than a graph holds"));
        }
        self.unload(chunk.key);
        let mut slots = Vec::with_capacity(chunk.lanes.len());
        for lane in &chunk.lanes {
            let slot = match self.free.pop() {
                Some(slot) => slot,
                None => {
                    self.slots.push(Slot {
                        generation: 0,
                        lane: None,
                    });
                    self.successors.push(Vec::new());
                    self.approach.push(None);
                    self.congestion.push(0.0);
                    (self.slots.len() - 1) as u32
                }
            };
            slots.push(slot);
            let mut dist = Vec::with_capacity(lane.points.len());
            let mut d = 0.0;
            dist.push(0.0);
            for w in lane.points.windows(2) {
                d += (w[1] - w[0]).length();
                dist.push(d);
            }
            let box_corner = |of: fn(f32, f32) -> f32| {
                let points = lane.points.iter();
                points.fold(lane.points[0], |a, p| {
                    Vec3::new(of(a.x, p.x), of(a.y, p.y), of(a.z, p.z))
                })
            };
            let middle = (box_corner(f32::min) + box_corner(f32::max)) * 0.5;
            let reach_m = lane
                .points
                .iter()
                .map(|p| (*p - middle).length())
                .fold(0.0, f32::max);
            self.entries.insert((lane.key, s_cm(lane.s_entry_m)), slot);
            self.exits.insert((lane.key, s_cm(lane.s_exit_m)), slot);
            self.slots[slot as usize].lane = Some(Lane {
                key: lane.key,
                kind: lane.kind,
                width_m: lane.width_m,
                speed_limit_mps: lane.speed_limit_mps,
                s_entry_m: lane.s_entry_m,
                s_exit_m: lane.s_exit_m,
                chunk: chunk.key,
                origin: chunk.origin,
                points: lane.points.clone(),
                dist,
                left: None,
                right: None,
                middle,
                reach_m,
            });
        }
        for (lane, slot) in chunk.lanes.iter().zip(&slots) {
            let id = |i: Option<u16>| {
                i.map(|i| {
                    let s = slots[usize::from(i)];
                    LaneId::new(s, self.slots[s as usize].generation)
                })
            };
            let (left, right) = (id(lane.left), id(lane.right));
            if let Some(l) = self.slots[*slot as usize].lane.as_mut() {
                l.left = left;
                l.right = right;
            }
        }
        for j in &chunk.junctions {
            for arm in &j.signal_arms {
                let slot = SignalSlotId {
                    junction: j.id,
                    arm: *arm,
                };
                self.signals.insert(slot, SignalState::Off);
            }
        }
        self.chunks.insert(
            chunk.key,
            LoadedChunk {
                origin: chunk.origin,
                slots,
                connectors: chunk.connectors,
                junctions: chunk.junctions,
            },
        );
        self.refresh();
        Ok(())
    }

    /// Takes a chunk's lanes out. Ids of its lanes stop resolving; routes through them should
    /// be planned again. Returns false if the chunk was not loaded.
    pub fn remove_chunk(&mut self, key: LaneChunkKey) -> bool {
        let found = self.unload(key);
        if found {
            self.refresh();
        }
        found
    }

    fn unload(&mut self, key: LaneChunkKey) -> bool {
        let Some(chunk) = self.chunks.remove(&key) else {
            return false;
        };
        for slot in chunk.slots.iter().rev() {
            let s = &mut self.slots[*slot as usize];
            if let Some(lane) = s.lane.take() {
                self.entries.remove(&(lane.key, s_cm(lane.s_entry_m)));
                self.exits.remove(&(lane.key, s_cm(lane.s_exit_m)));
            }
            s.generation = s.generation.wrapping_add(1) & GENERATION_MASK;
            self.congestion[*slot as usize] = 0.0;
            self.free.push(*slot);
        }
        for j in &chunk.junctions {
            let lo = SignalSlotId {
                junction: j.id,
                arm: 0,
            };
            let hi = SignalSlotId {
                junction: j.id,
                arm: u8::MAX,
            };
            let gone: Vec<_> = self.signals.range(lo..=hi).map(|(k, _)| *k).collect();
            for k in gone {
                self.signals.remove(&k);
            }
        }
        true
    }

    /// Joins every loaded lane to what follows it. Runs after each insert and remove.
    fn refresh(&mut self) {
        self.revision += 1;
        for list in &mut self.successors {
            list.clear();
        }
        self.approach.fill(None);
        let mut max_speed: f32 = MIN_ROUTE_SPEED_MPS;
        for (slot, s) in self.slots.iter().enumerate() {
            let Some(lane) = &s.lane else { continue };
            max_speed = max_speed.max(lane.speed_limit_mps);
            if let Some(next) = find_near(&self.entries, lane.key, lane.s_exit_m)
                && next as usize != slot
            {
                self.successors[slot].push(LaneConnector {
                    to: LaneId::new(next, self.slots[next as usize].generation),
                    kind: ConnectorKind::Continue,
                    length_m: 0.0,
                    min_radius_m: 10_000.0,
                    curve: None,
                });
            }
        }
        for (key, chunk) in &self.chunks {
            for (index, c) in chunk.connectors.iter().enumerate() {
                let (Some(from), Some(to)) = (
                    find_near(&self.exits, c.from, c.from_s_m),
                    find_near(&self.entries, c.to, c.to_s_m),
                ) else {
                    continue;
                };
                let signal = SignalSlotId {
                    junction: c.junction,
                    arm: c.arm_in,
                };
                self.successors[from as usize].push(LaneConnector {
                    to: LaneId::new(to, self.slots[to as usize].generation),
                    kind: ConnectorKind::Junction {
                        junction: c.junction,
                        signal,
                    },
                    length_m: polyline_length(&c.points),
                    min_radius_m: c.min_radius_m,
                    curve: Some((*key, index as u32)),
                });
                self.approach[from as usize] = Some(signal);
            }
        }
        self.max_speed_mps = max_speed;
    }

    fn slot_of(&self, id: LaneId) -> Option<usize> {
        let s = self.slots.get(id.slot() as usize)?;
        (s.lane.is_some() && s.generation == id.generation()).then_some(id.slot() as usize)
    }

    pub fn lane(&self, id: LaneId) -> Option<&Lane> {
        self.slot_of(id).and_then(|s| self.slots[s].lane.as_ref())
    }

    /// The ways out of the end of a lane: its continuation into the next cell and its junction
    /// connectors. Lane changes are [`Lane::left`] and [`Lane::right`].
    pub fn successors(&self, id: LaneId) -> &[LaneConnector] {
        match self.slot_of(id) {
            Some(s) => &self.successors[s],
            None => &[],
        }
    }

    pub(crate) fn connector_curve(&self, at: (LaneChunkKey, u32)) -> Option<(WorldPos, &[Vec3])> {
        let chunk = self.chunks.get(&at.0)?;
        let c = chunk.connectors.get(at.1 as usize)?;
        Some((chunk.origin, &c.points))
    }

    /// The place `offset_m` along a connector's curve, clamped to it, and the way it goes there.
    /// None for a continuation, which has no curve, and for a connector whose chunk or lane has
    /// gone.
    pub fn connector_at(
        &self,
        connector: &LaneConnector,
        offset_m: f32,
    ) -> Option<(WorldPos, Vec3)> {
        let (key, index) = connector.curve?;
        let chunk = self.chunks.get(&key)?;
        let c = chunk.connectors.get(index as usize)?;
        // A chunk that came again under its key may hold another connector at this index.
        let to = self.lane(connector.to)?;
        if to.key != c.to || c.min_radius_m != connector.min_radius_m {
            return None;
        }
        let mut left = offset_m.max(0.0);
        let mut at = None;
        for w in c.points.windows(2) {
            let step = w[1] - w[0];
            let length = step.length();
            if length <= 0.0 {
                continue;
            }
            let dir = step / length;
            if left <= length {
                return Some((chunk.origin.offset(w[0] + dir * left), dir));
            }
            left -= length;
            at = Some((chunk.origin.offset(w[1]), dir));
        }
        at
    }

    /// The nearest lane of the given kinds to `pos` and the offset along it. With a non-zero
    /// `heading`, lanes running more than 90 degrees from it are skipped.
    pub fn nearest_lane(
        &self,
        pos: WorldPos,
        heading: Vec3,
        kinds: LaneKindMask,
    ) -> Option<(LaneId, f32)> {
        let h = Vec3::new(heading.x, 0.0, heading.z).normalize_or_zero();
        let mut best: Option<(LaneId, f32, f32)> = None;
        for (id, lane) in self.lanes() {
            if !kinds.contains(lane.kind) {
                continue;
            }
            let p = pos.relative_to(lane.origin);
            // No part of it is nearer than its middle less its reach.
            let least = (p - lane.middle).length() - lane.reach_m;
            if best.is_some_and(|b| least > b.2 + PASS_OVER_M) {
                continue;
            }
            for (i, w) in lane.points.windows(2).enumerate() {
                let dir = w[1] - w[0];
                if h != Vec3::ZERO && Vec3::new(dir.x, 0.0, dir.z).dot(h) < 0.0 {
                    continue;
                }
                let (q, t) = closest(w[0], w[1], p);
                let d = (p - q).length();
                if best.is_none_or(|b| d < b.2) {
                    let off = lane.dist[i] + t * (lane.dist[i + 1] - lane.dist[i]);
                    best = Some((id, off, d));
                }
            }
        }
        best.map(|(id, off, _)| (id, off))
    }

    /// The signal slot on the approach `approach` makes to `junction`, if it ends there.
    pub fn signal_slot(&self, junction: JunctionId, approach: LaneId) -> Option<SignalSlotId> {
        let s = self.slot_of(approach)?;
        self.approach[s].filter(|slot| slot.junction == junction)
    }

    /// The slot's state; `Off` until written.
    pub fn signal_state(&self, slot: SignalSlotId) -> SignalState {
        self.signals.get(&slot).copied().unwrap_or_default()
    }

    /// Written by population's traffic controller. Writes to slots of junctions that are not
    /// loaded are dropped.
    pub fn set_signal_state(&mut self, slot: SignalSlotId, state: SignalState) {
        if let Some(held) = self.signals.get_mut(&slot) {
            *held = state;
        }
    }

    /// The signal slots of the loaded junctions, ascending.
    pub fn signal_slots(&self) -> impl Iterator<Item = SignalSlotId> + '_ {
        self.signals.keys().copied()
    }

    /// Seconds of delay population measures on a lane; routes weigh it by
    /// [`LaneCost::congestion_weight`]. Cleared when the lane's chunk goes.
    pub fn set_congestion(&mut self, id: LaneId, seconds: f32) {
        if let Some(s) = self.slot_of(id) {
            self.congestion[s] = if seconds.is_finite() {
                seconds.max(0.0)
            } else {
                0.0
            };
        }
    }

    pub fn congestion(&self, id: LaneId) -> f32 {
        self.slot_of(id).map_or(0.0, |s| self.congestion[s])
    }

    /// The junctions of the loaded chunks, with their centres.
    pub fn junctions(&self) -> impl Iterator<Item = (JunctionId, WorldPos, f32)> + '_ {
        self.chunks.values().flat_map(|c| {
            c.junctions
                .iter()
                .map(move |j| (j.id, c.origin.offset(j.pos), j.radius_m))
        })
    }

    /// The fastest route on time from `from` to `to` (each a lane and an offset along it),
    /// changing lanes where that is shorter. Ties break by lane slot.
    pub fn route(
        &self,
        from: (LaneId, f32),
        to: (LaneId, f32),
        cost: &LaneCost,
    ) -> Result<LaneRoute, NavError> {
        let start = self.slot_of(from.0).ok_or(NavError::StaleLane(from.0))?;
        let goal = self.slot_of(to.0).ok_or(NavError::StaleLane(to.0))?;
        let lane_at = |s: usize| self.slots[s].lane.as_ref().expect("live slot");
        let usable = |s: usize| {
            let l = lane_at(s);
            cost.kinds.contains(l.kind) && l.width_m >= cost.width_m
        };
        if !usable(start) || !usable(goal) {
            return Err(NavError::NoLaneRoute);
        }
        let start_off = from.1.clamp(0.0, lane_at(start).length_m());
        let goal_off = to.1.clamp(0.0, lane_at(goal).length_m());
        let goal_pos = lane_at(goal).point_at(goal_off);
        let speed = |s: usize| lane_at(s).speed_limit_mps.max(MIN_ROUTE_SPEED_MPS);
        let max_speed = f64::from(self.max_speed_mps.max(MIN_ROUTE_SPEED_MPS));
        let blend = self.settings.change_length_m;

        // Nodes: slot * 2 + (entered by a lane change), and the goal.
        let n = self.slots.len() * 2;
        let goal_node = n;
        let mut g = vec![f64::INFINITY; n + 1];
        let mut entry = vec![0.0f32; n];
        let mut parent: Vec<Option<(usize, Edge)>> = vec![None; n + 1];
        let mut closed = vec![false; n + 1];
        let mut open = BinaryHeap::new();
        let start_node = start * 2;
        g[start_node] = 0.0;
        entry[start_node] = start_off;
        let h = |s: usize, off: f32| lane_at(s).point_at(off).distance(goal_pos) / max_speed;
        open.push(Open {
            f: h(start, start_off),
            node: start_node,
        });
        while let Some(Open { node, .. }) = open.pop() {
            if closed[node] {
                continue;
            }
            closed[node] = true;
            if node == goal_node {
                break;
            }
            let s = node / 2;
            let changed = node % 2 == 1;
            let lane = lane_at(s);
            let e = entry[node];
            let len = lane.length_m();
            let v = speed(s);
            let jam = f64::from(cost.congestion_weight * self.congestion[s]);
            let mut relax = |open: &mut BinaryHeap<Open>,
                             to_node: usize,
                             to_entry: f32,
                             step: f64,
                             edge: Edge| {
                let cand = g[node] + step;
                if !closed[to_node] && cand < g[to_node] {
                    g[to_node] = cand;
                    parent[to_node] = Some((node, edge));
                    let hh = if to_node == goal_node {
                        0.0
                    } else {
                        entry[to_node] = to_entry;
                        h(to_node / 2, to_entry)
                    };
                    open.push(Open {
                        f: cand + hh,
                        node: to_node,
                    });
                }
            };
            if s == goal && e <= goal_off + 0.01 {
                let t = f64::from((goal_off - e).max(0.0) / v) + jam;
                relax(&mut open, goal_node, 0.0, t, Edge::Goal);
            }
            let run = f64::from((len - e).max(0.0) / v) + jam;
            for c in &self.successors[s] {
                let t = c.to.slot() as usize;
                if !usable(t) || c.min_radius_m < cost.min_turn_radius_m {
                    continue;
                }
                let mut step = run + f64::from(c.length_m / v.min(speed(t)));
                if let ConnectorKind::Junction { signal, .. } = c.kind {
                    step += f64::from(self.settings.junction_penalty_s);
                    if self.signal_state(signal) == SignalState::Red {
                        step += f64::from(cost.signal_weight);
                    }
                }
                relax(&mut open, t * 2, 0.0, step, Edge::Connector(*c));
            }
            if !changed {
                for side in [lane.left, lane.right].into_iter().flatten() {
                    let Some(t) = self.slot_of(side) else {
                        continue;
                    };
                    if !usable(t) {
                        continue;
                    }
                    let other = lane_at(t);
                    let scale = other.length_m() / len.max(f32::EPSILON);
                    let to_entry = (e + blend) * scale;
                    if to_entry > other.length_m() - 1.0 {
                        continue;
                    }
                    let step = f64::from(blend / v.min(speed(t)) + self.settings.change_penalty_s)
                        + jam * f64::from(blend / len.max(f32::EPSILON));
                    relax(&mut open, t * 2 + 1, to_entry, step, Edge::Change);
                }
            }
        }
        if !closed[goal_node] {
            return Err(NavError::NoLaneRoute);
        }
        // Walk back from the goal: each node is one step.
        let mut chain = Vec::new();
        let mut at = goal_node;
        let mut end_off = goal_off;
        while let Some((p, edge)) = parent[at] {
            let s = p / 2;
            let lane = lane_at(s);
            let to_m = match edge {
                Edge::Goal => end_off,
                Edge::Connector(_) => lane.length_m(),
                Edge::Change => entry[p],
            };
            chain.push((s, entry[p], to_m, edge));
            end_off = 0.0;
            at = p;
        }
        chain.reverse();
        let mut steps = Vec::with_capacity(chain.len());
        let (mut via, mut curve) = (RouteVia::Start, None);
        for (s, from_m, to_m, edge) in chain {
            steps.push(crate::lane_follow::LaneRouteStep {
                lane: LaneId::new(s as u32, self.slots[s].generation),
                from_m,
                to_m: to_m.max(from_m),
                via,
                curve,
            });
            (via, curve) = match edge {
                Edge::Goal => (RouteVia::Start, None),
                Edge::Change => (RouteVia::Change, None),
                Edge::Connector(c) => match c.kind {
                    ConnectorKind::Continue => (RouteVia::Continue, None),
                    ConnectorKind::Junction { junction, signal } => {
                        (RouteVia::Junction { junction, signal }, c.curve)
                    }
                },
            };
        }
        Ok(flatten_route(self, steps, g[goal_node] as f32))
    }
}

#[derive(Clone, Copy, Debug)]
enum Edge {
    Goal,
    Change,
    Connector(LaneConnector),
}

/// An open-list entry: least `f` first, then least node, so ties never depend on push order.
#[derive(Clone, Copy, Debug)]
struct Open {
    f: f64,
    node: usize,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.node.cmp(&self.node))
    }
}
