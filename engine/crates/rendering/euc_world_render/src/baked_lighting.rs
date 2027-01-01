//! A streamed world's baked lighting (LGT-37): each cell's probe volumes and lightmap atlases,
//! baked per time of day by the cell bake (LGT-22), come and go with the cell.
//!
//! [`BakedLightingKind`] is the `baked_lighting` payload kind: it stages each cell's decoded
//! index ([`BakedCellLighting`]) as world partition loads, activates, deactivates and unloads
//! the cell. The `baked_lighting_key` payloads, one per cell and time key, are deferred
//! ([`WorldBakedLighting::register`]): world partition never reads them with the cell.
//! [`WorldBakedLighting::sync`] runs once a tick after the partition's update and
//! [`WorldStatics::sync`]: for each active cell it places the cell's probes
//! (`LightingHandle::set_probe_cell`) and atlas (`add_streamed_lightmap`), reads through the
//! game's [`CellIo`] only the keys LGT-36's pair names for the sun, hands each to lighting as it
//! arrives, places the cell's lightmapped instances as receivers once the statics have spawned
//! them, and takes all of it away, reads included, as the cell deactivates.
//!
//! Residency: a cell holds the keys the sun's pair names (over every key); while a key of a new
//! pair is still being read it keeps the keys it has, so the blend (which picks among loaded
//! keys) never reads a key that is gone; once the pair is loaded, the rest are dropped. Lighting
//! keeps at most the pair of each cell on the GPU.
//!
//! An interior's `baked_lighting` (WPART-46) is an atlas for its own meshes and probes of its own
//! (LGT-67, `LightingHandle::set_probe_room`), which light what is in its bounds in place of its
//! leaf cells'. It is placed, read and taken away as a cell's is, as the interior comes and goes.
//! Its portals are the probes' openings (LGT-69, `LightingHandle::set_probe_room_openings`): light
//! goes through each as far as the partition has it open, and not while it is sealed.
//! Without probes, as those baked before LGT-67 are, its leaf cells' light the room.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::World;
use euc_lighting::time_keys::{held_key_blend, KeyBlend};
use euc_lighting::{
    BakedCellLighting, BakedChannelLight, BakedKeyLighting, LightKey, LightingHandle, LightmapId,
    LightmapReceiver, ProbeCellDesc, ProbeOpening, ProbeRoomDesc, ProbeVolume,
    BAKED_LIGHTING_KEY_NAME, BAKED_LIGHTING_NAME,
};
use euc_math::Vec3;
use euc_renderer::InstanceId;
use euc_world::{
    CellId, CellIo, CellPayloadKind, DataLayerId, InteriorId, IoPoll, IoTicket, PayloadRecord,
    PayloadRequest, PortalGraph, PortalId, PortalRecord, WorldError, WorldManifest, WorldPartition,
};

use crate::statics::WorldStatics;

/// Counters of [`WorldBakedLighting`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BakedLightingCounters {
    /// Indexes staged by the payload kind, wanted or not.
    pub staged: u32,
    /// Cells whose lighting is placed.
    pub live_cells: u32,
    /// Interiors whose lighting is placed (WPART-46). The counts below are of both.
    pub live_interiors: u32,
    /// Keys loaded, every cell, and the most any one cell holds.
    pub loaded_keys: u32,
    pub most_keys_a_cell: u32,
    /// Key reads in flight.
    pub reading: u32,
    /// Since the start: key reads asked for, finished, failed (read or decode) and cancelled.
    pub reads: u64,
    pub read_done: u64,
    pub read_failed: u64,
    pub read_cancelled: u64,
    /// Keys dropped since the start.
    pub dropped: u64,
    /// Receivers and casters placed now.
    pub receivers: u32,
}

/// What baked lighting belongs to. Cells sort first, so they get the read budget first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Cell(CellId),
    /// An interior and its host cell.
    Interior(InteriorId, CellId),
}

impl Place {
    /// The cell its reads are asked for.
    fn cell(self) -> CellId {
        match self {
            Place::Cell(cell) | Place::Interior(_, cell) => cell,
        }
    }

    fn payloads<B: AsRef<[u8]>>(self, manifest: &WorldManifest<B>) -> Vec<PayloadRecord> {
        match self {
            Place::Cell(cell) => manifest
                .find(cell)
                .map(|record| manifest.payloads(&record).collect()),
            Place::Interior(interior, _) => manifest
                .find_interior(interior)
                .map(|record| manifest.interior_payloads(&record).collect()),
        }
        .unwrap_or_default()
    }

    fn instance(self, statics: &WorldStatics, index: u32) -> Placed {
        match self {
            Place::Cell(cell) => statics.instance(cell, None, index),
            Place::Interior(interior, _) => statics.interior_instance(interior, index),
        }
    }

    /// Places its probes in lighting; false where it cannot.
    fn place_probes<B: AsRef<[u8]>>(
        self,
        lighting: &LightingHandle,
        manifest: &WorldManifest<B>,
        keys: Vec<Vec3>,
        points: Vec<LightKey>,
    ) -> bool {
        match self {
            Place::Cell(cell) => {
                let bounds = cell.bounds(manifest.grid());
                let desc = ProbeCellDesc {
                    footprint_min: bounds.min,
                    footprint_max: bounds.max,
                    keys,
                    points,
                };
                lighting.set_probe_cell(cell.to_bits(), desc).is_ok()
            }
            Place::Interior(interior, _) => {
                manifest.find_interior(interior).is_some_and(|record| {
                    let desc = ProbeRoomDesc {
                        bounds_min: record.bounds.min,
                        bounds_max: record.bounds.max,
                        keys,
                        points,
                    };
                    lighting.set_probe_room(interior.0.into(), desc).is_ok()
                })
            }
        }
    }

    fn set_probe_key(
        self,
        lighting: &LightingHandle,
        key: usize,
        volume: Option<ProbeVolume>,
    ) -> Result<(), String> {
        match self {
            Place::Cell(cell) => lighting.set_probe_cell_key(cell.to_bits(), key, volume),
            Place::Interior(room, _) => lighting.set_probe_room_key(room.0.into(), key, volume),
        }
        .map_err(|e| e.to_string())
    }

    fn remove_probes(self, lighting: &LightingHandle) {
        match self {
            Place::Cell(cell) => lighting.remove_probe_cell(cell.to_bits()),
            Place::Interior(interior, _) => lighting.remove_probe_room(interior.0.into()),
        }
    }

    fn receiver_key(self, instance: u32) -> u64 {
        match self {
            Place::Cell(cell) => receiver_key(cell, instance),
            Place::Interior(interior, _) => interior_receiver_key(interior, instance),
        }
    }
}

#[derive(Debug)]
struct Staged {
    index: Arc<BakedCellLighting>,
    wanted: bool,
    generation: u64,
}

/// A placed receiver or caster: its instance and the statics' generation it was placed for.
type Placed = Option<(InstanceId, u64)>;

struct Live {
    generation: u64,
    index: Arc<BakedCellLighting>,
    probes: bool,
    atlas: Option<LightmapId>,
    /// Each key's payload record in the manifest.
    records: Vec<Option<PayloadRecord>>,
    loaded: Vec<bool>,
    reads: BTreeMap<usize, IoTicket>,
    /// The pair the sun names over every key.
    held: Option<KeyBlend>,
    /// Each receiver's then each caster's placement.
    placed: Vec<Placed>,
    /// An interior's portals and how open lighting has each.
    portals: Vec<(PortalId, f32)>,
}

/// How far a door moves before lighting hears of it: a step of the light that nobody sees.
const OPENING_STEP: f32 = 0.02;

/// How open the portal is for light.
fn light_openness(graph: &PortalGraph, portal: PortalId) -> f32 {
    if graph.portal_sealed(portal) == Some(true) {
        return 0.0;
    }
    graph.portal_openness(portal).unwrap_or(0.0)
}

/// Whether lighting is to hear of a portal that it has `had` open and that is `now`.
fn has_moved(had: f32, now: f32) -> bool {
    let ends = now != had && (now <= 0.0 || now >= 1.0);
    ends || (now - had).abs() >= OPENING_STEP
}

/// The portal as an opening of `room`, one of the two it joins.
fn opening(portal: &PortalRecord, room: InteriorId, open: f32) -> ProbeOpening {
    let other = if portal.from == room {
        portal.to
    } else {
        Some(portal.from)
    };
    ProbeOpening {
        centre: portal.centre,
        normal: Vec3::new(portal.normal[0], portal.normal[1], portal.normal[2]),
        half_extents: portal.half_extents,
        to_room: other.map(|room| room.0.into()),
        open,
    }
}

/// Hands an interior's portals to its probes, if one moved or with `all`.
fn follow_portals(
    interior: InteriorId,
    portals: &mut [(PortalId, f32)],
    graph: &PortalGraph,
    lighting: &LightingHandle,
    all: bool,
) {
    let mut moved = all;
    for (id, had) in portals.iter() {
        moved |= has_moved(*had, light_openness(graph, *id));
    }
    if !moved || portals.is_empty() {
        return;
    }
    let mut openings = Vec::with_capacity(portals.len());
    for (id, had) in portals {
        *had = light_openness(graph, *id);
        if let Some(portal) = graph.portal(*id) {
            openings.push(opening(portal, interior, *had));
        }
    }
    // The manifest has checked every portal's shape.
    let _ = lighting.set_probe_room_openings(interior.0.into(), &openings);
}

#[derive(Default)]
struct State {
    staged: BTreeMap<Place, Staged>,
    live: BTreeMap<Place, Live>,
    next_generation: u64,
    counters: BakedLightingCounters,
}

/// A streamed world's baked lighting. Cloning shares it: the payload kind registered with the
/// partition and the copy the client syncs are one.
///
/// A client wires it as:
///
/// ```ignore
/// let baked = WorldBakedLighting::new();
/// baked.register(&mut partition)?;
/// // Each tick, after the partition's update and the statics' sync:
/// baked.sync(&partition, &mut io, &lighting, &statics, &mut |light| {
///     Some(WorldLamps::light_key(light))
/// });
/// ```
#[derive(Clone, Default)]
pub struct WorldBakedLighting {
    state: Arc<Mutex<State>>,
}

impl State {
    fn stage(&mut self, place: Place, index: BakedCellLighting) {
        self.next_generation += 1;
        let staged = Staged {
            index: Arc::new(index),
            wanted: false,
            generation: self.next_generation,
        };
        self.staged.insert(place, staged);
    }

    fn live_interior(&self, interior: InteriorId) -> Option<&Live> {
        self.live
            .iter()
            .find(|(place, _)| matches!(place, Place::Interior(id, _) if *id == interior))
            .map(|(_, live)| live)
    }
}

impl std::fmt::Debug for WorldBakedLighting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldBakedLighting")
            .field("counters", &self.counters())
            .finish()
    }
}

/// The receiver key [`LightingHandle::set_receiver`] holds a streamed cell's instance under: the
/// top bit set and the next clear, then a mix of the cell and the instance's index (the caller's
/// own keys should leave the top bit clear).
pub fn receiver_key(cell: CellId, instance: u32) -> u64 {
    mixed(cell.to_bits(), instance) & !INTERIOR_KEY
}

/// The receiver key of a streamed interior's instance: the top two bits set, so none is a cell's
/// ([`receiver_key`]), then the same mix of the interior and the index.
pub fn interior_receiver_key(interior: InteriorId, instance: u32) -> u64 {
    mixed(u64::from(interior.0), instance) | INTERIOR_KEY
}

pub(crate) const INTERIOR_KEY: u64 = 1 << 62;

/// A key of the streamed world's: the top bit set, then a mix of what it is `of` and the number.
pub(crate) fn mixed(of: u64, instance: u32) -> u64 {
    let mut z = of ^ (u64::from(instance).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) | (1 << 63)
}

/// The light a channel names when the game does not know it: a key no light has, so the channel
/// shadows nothing.
fn unknown_light(channel: usize) -> LightKey {
    LightKey::UserPart(u64::MAX, channel as u32)
}

impl WorldBakedLighting {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The payload kind to register with world partition; it shares this handle's state.
    pub fn payload_kind(&self) -> BakedLightingKind {
        BakedLightingKind {
            baked: self.clone(),
        }
    }

    /// Registers the `baked_lighting` kind and defers `baked_lighting_key`, whose payloads
    /// [`Self::sync`] reads itself. Do it before the partition's first update.
    pub fn register<B: AsRef<[u8]>>(
        &self,
        partition: &mut WorldPartition<B>,
    ) -> Result<(), WorldError> {
        partition.defer_payload_kind(BAKED_LIGHTING_KEY_NAME);
        partition.register_payload_kind(Box::new(self.payload_kind()))
    }

    /// Once a tick, after the partition's update and [`WorldStatics::sync`]: brings lighting to
    /// the active cells' baked lighting. `lights` names the run-time light of a static light
    /// a shadow channel holds (`None`: none, and the channel shadows nothing).
    pub fn sync<B: AsRef<[u8]>>(
        &self,
        partition: &WorldPartition<B>,
        io: &mut dyn CellIo,
        lighting: &LightingHandle,
        statics: &WorldStatics,
        lights: &mut dyn FnMut(&BakedChannelLight) -> Option<LightKey>,
    ) {
        let settings = lighting.settings();
        let graph = partition.portal_graph();
        let to_sun = lighting.time_key_stats().to_sun;
        let mut guard = self.lock();
        let state = &mut *guard;
        // Cells that went, or were loaded again, first.
        let stale: Vec<Place> = state
            .live
            .iter()
            .filter(|(place, live)| {
                state
                    .staged
                    .get(place)
                    .is_none_or(|s| !s.wanted || s.generation != live.generation)
            })
            .map(|(place, _)| *place)
            .collect();
        for place in stale {
            if let Some(live) = state.live.remove(&place) {
                take_out(place, live, io, lighting, &mut state.counters);
            }
        }
        // Cells that came.
        for (place, staged) in &state.staged {
            if !staged.wanted || state.live.contains_key(place) {
                continue;
            }
            let index = staged.index.clone();
            let payloads = place.payloads(partition.manifest());
            let records = index
                .key_assets
                .iter()
                .map(|a| payloads.iter().find(|p| p.asset == AssetId(*a)).copied())
                .collect();
            let points: Vec<LightKey> = index
                .channel_lights
                .iter()
                .enumerate()
                .map(|(i, l)| lights(l).unwrap_or_else(|| unknown_light(i)))
                .collect();
            let probes = index.probes.is_some_and(|p| {
                let points = points[..p.shadow_points as usize].to_vec();
                place.place_probes(lighting, partition.manifest(), index.keys.clone(), points)
            });
            let atlas = index.lightmap.as_ref().and_then(|l| {
                lighting
                    .add_streamed_lightmap(
                        &index.keys,
                        l.to_lightmap(),
                        &points[..l.shadow_points as usize],
                    )
                    .ok()
            });
            let mut portals = Vec::new();
            if let (true, Place::Interior(interior, _)) = (probes, *place) {
                let mut links = Vec::new();
                graph.portals(interior, &mut links);
                portals = links.iter().map(|link| (link.id, 0.0)).collect();
                follow_portals(interior, &mut portals, graph, lighting, true);
            }
            let placements = index.receivers.len() + index.casters.len();
            state.live.insert(
                *place,
                Live {
                    generation: staged.generation,
                    probes,
                    atlas,
                    records,
                    loaded: vec![false; index.keys.len()],
                    reads: BTreeMap::new(),
                    held: None,
                    placed: vec![None; placements],
                    portals,
                    index,
                },
            );
        }
        // Keys: which each cell wants, reads in and out.
        let mut reading: usize = state.live.values().map(|l| l.reads.len()).sum();
        let budget = settings.stream_key_reads.max(1) as usize;
        for (place, live) in &mut state.live {
            if let Place::Interior(interior, _) = place {
                follow_portals(*interior, &mut live.portals, graph, lighting, false);
            }
            let all = vec![true; live.index.keys.len()];
            let mut pair = held_key_blend(
                live.held,
                &live.index.keys,
                &all,
                to_sun.unwrap_or(Vec3::ZERO),
                settings.time_key_hysteresis_deg,
            )
            .unwrap_or(KeyBlend::single(0));
            if !settings.time_key_blend {
                pair = pair.nearest();
            }
            live.held = Some(pair);
            let wanted = pair.reads();
            // Reads that came back.
            let done: Vec<(usize, IoTicket)> = live.reads.iter().map(|(k, t)| (*k, *t)).collect();
            for (key, ticket) in done {
                match io.poll(ticket) {
                    IoPoll::Pending => {}
                    IoPoll::Failed(_) => {
                        live.reads.remove(&key);
                        reading -= 1;
                        state.counters.read_failed += 1;
                    }
                    IoPoll::Ready(bytes) => {
                        live.reads.remove(&key);
                        reading -= 1;
                        match hand_over(*place, key, &bytes, live, lighting) {
                            Ok(()) => {
                                live.loaded[key] = true;
                                state.counters.read_done += 1;
                            }
                            Err(_) => state.counters.read_failed += 1,
                        }
                    }
                }
            }
            // Reads of wanted keys not loaded, within the budget.
            for &key in &wanted {
                if live.loaded[key] || live.reads.contains_key(&key) || reading >= budget {
                    continue;
                }
                let Some(record) = live.records.get(key).copied().flatten() else {
                    continue;
                };
                let ticket = io.request(&PayloadRequest {
                    cell: place.cell(),
                    asset: record.asset,
                    level: record.level,
                    stored_bytes: record.stored_bytes,
                    due_tick: None,
                });
                live.reads.insert(key, ticket);
                reading += 1;
                state.counters.reads += 1;
            }
            // Drops, once the wanted keys are all in: until then the blend keeps what it has.
            let ready = wanted.iter().all(|k| live.loaded[*k]);
            if ready {
                for key in 0..live.loaded.len() {
                    if live.loaded[key] && !wanted.contains(&key) {
                        drop_key(*place, key, live, lighting);
                        state.counters.dropped += 1;
                    }
                }
                // A key no longer wanted that is still being read is not needed either.
                let extra: Vec<usize> = live
                    .reads
                    .keys()
                    .copied()
                    .filter(|k| !wanted.contains(k))
                    .collect();
                for key in extra {
                    if let Some(t) = live.reads.remove(&key) {
                        io.cancel(t);
                        reading -= 1;
                        state.counters.read_cancelled += 1;
                    }
                }
            }
            // Receivers and casters, as the statics spawn them (and again when they respawn).
            if let Some(atlas) = live.atlas {
                let receivers = live
                    .index
                    .receivers
                    .iter()
                    .map(|r| (r.instance, Some(r.rect)));
                let casters = live.index.casters.iter().map(|c| (*c, None));
                for (slot, (instance, rect)) in receivers.chain(casters).enumerate() {
                    let now = place.instance(statics, instance);
                    if now == live.placed[slot] {
                        continue;
                    }
                    let key = place.receiver_key(instance);
                    match now {
                        Some((id, _)) => {
                            let receiver = match rect {
                                Some(rect) => LightmapReceiver::new(id, atlas, rect),
                                None => LightmapReceiver::caster(id, atlas),
                            };
                            lighting.set_receiver(key, receiver);
                        }
                        None => lighting.remove_receiver(key),
                    }
                    live.placed[slot] = now;
                }
            }
        }
        let c = &mut state.counters;
        c.staged = state.staged.len() as u32;
        let cells = state.live.keys().filter(|p| matches!(p, Place::Cell(_)));
        c.live_cells = cells.count() as u32;
        c.live_interiors = state.live.len() as u32 - c.live_cells;
        c.loaded_keys = 0;
        c.most_keys_a_cell = 0;
        c.reading = reading as u32;
        c.receivers = 0;
        for live in state.live.values() {
            let n = live.loaded.iter().filter(|l| **l).count() as u32;
            c.loaded_keys += n;
            c.most_keys_a_cell = c.most_keys_a_cell.max(n);
            c.receivers += live.placed.iter().filter(|p| p.is_some()).count() as u32;
        }
    }

    pub fn counters(&self) -> BakedLightingCounters {
        self.lock().counters
    }

    /// The keys a cell has loaded, while its lighting is placed.
    pub fn loaded_keys(&self, cell: CellId) -> Option<Vec<bool>> {
        let state = self.lock();
        state.live.get(&Place::Cell(cell)).map(|l| l.loaded.clone())
    }

    /// The keys a cell is reading.
    pub fn reading_keys(&self, cell: CellId) -> Vec<usize> {
        self.lock()
            .live
            .get(&Place::Cell(cell))
            .map(|l| l.reads.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The atlas a cell's lightmaps are in, while placed.
    pub fn atlas(&self, cell: CellId) -> Option<LightmapId> {
        let state = self.lock();
        state.live.get(&Place::Cell(cell)).and_then(|l| l.atlas)
    }

    /// The keys an interior has loaded, while its lighting is placed (WPART-46).
    pub fn interior_loaded_keys(&self, interior: InteriorId) -> Option<Vec<bool>> {
        let state = self.lock();
        state.live_interior(interior).map(|l| l.loaded.clone())
    }

    /// The keys an interior is reading.
    pub fn interior_reading_keys(&self, interior: InteriorId) -> Vec<usize> {
        self.lock()
            .live_interior(interior)
            .map(|l| l.reads.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The atlas an interior's lightmaps are in, while placed.
    pub fn interior_atlas(&self, interior: InteriorId) -> Option<LightmapId> {
        self.lock().live_interior(interior).and_then(|l| l.atlas)
    }
}

/// Decodes a key's payload and hands its halves to lighting.
fn hand_over(
    place: Place,
    key: usize,
    bytes: &[u8],
    live: &Live,
    lighting: &LightingHandle,
) -> Result<(), String> {
    let decoded = BakedKeyLighting::decode(bytes).map_err(|e| e.to_string())?;
    if decoded.key as usize != key {
        return Err(format!("key {} read for key {key}", decoded.key));
    }
    live.index.check_key(&decoded).map_err(|e| e.to_string())?;
    if live.probes {
        place.set_probe_key(lighting, key, decoded.probes)?;
    }
    if let Some(atlas) = live.atlas {
        lighting
            .set_lightmap_key(atlas, key, decoded.lightmap)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn drop_key(place: Place, key: usize, live: &mut Live, lighting: &LightingHandle) {
    if live.probes {
        let _ = place.set_probe_key(lighting, key, None);
    }
    if let Some(atlas) = live.atlas {
        let _ = lighting.set_lightmap_key(atlas, key, None);
    }
    live.loaded[key] = false;
}

/// Takes a cell's or an interior's lighting away: its reads cancelled, its page, atlas and
/// receivers removed.
fn take_out(
    place: Place,
    live: Live,
    io: &mut dyn CellIo,
    lighting: &LightingHandle,
    counters: &mut BakedLightingCounters,
) {
    for (_, ticket) in live.reads {
        io.cancel(ticket);
        counters.read_cancelled += 1;
    }
    if live.probes {
        place.remove_probes(lighting);
    }
    if let Some(atlas) = live.atlas {
        lighting.remove_lightmap(atlas);
    }
    let receivers = live.index.receivers.iter().map(|r| r.instance);
    let casters = live.index.casters.iter().copied();
    for (slot, instance) in receivers.chain(casters).enumerate() {
        if live.placed[slot].is_some() {
            lighting.remove_receiver(place.receiver_key(instance));
        }
    }
    counters.dropped += live.loaded.iter().filter(|l| **l).count() as u64;
}

/// The `baked_lighting` payload kind of a [`WorldBakedLighting`]. A client registers it; a
/// server never loads the payload. Only base content carries baked lighting; a data layer's
/// payload of this kind is ignored.
pub struct BakedLightingKind {
    baked: WorldBakedLighting,
}

impl std::fmt::Debug for BakedLightingKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BakedLightingKind")
    }
}

impl BakedLightingKind {
    fn want(&self, place: Place, wanted: bool) {
        if let Some(s) = self.baked.lock().staged.get_mut(&place) {
            s.wanted = wanted;
        }
    }
}

/// The index in `bytes`, loaded for `cell` or an interior it hosts.
fn decode(cell: CellId, bytes: &[u8]) -> Result<BakedCellLighting, WorldError> {
    BakedCellLighting::decode(bytes).map_err(|e| WorldError::PayloadDecode {
        cell,
        kind: BAKED_LIGHTING_NAME,
        reason: e.to_string(),
    })
}

impl CellPayloadKind for BakedLightingKind {
    fn name(&self) -> &'static str {
        BAKED_LIGHTING_NAME
    }

    fn server_relevant(&self) -> bool {
        false
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        if layer.is_some() {
            return Ok(());
        }
        let index = decode(cell, bytes)?;
        self.baked.lock().stage(Place::Cell(cell), index);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, _world: &mut World) {
        self.want(Place::Cell(cell), true);
    }

    fn on_deactivate(&mut self, cell: CellId, _world: &mut World) {
        self.want(Place::Cell(cell), false);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.baked.lock().staged.remove(&Place::Cell(cell));
    }

    fn on_layer_activate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_deactivate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_unloaded(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn supports_interiors(&self) -> bool {
        true
    }

    fn on_interior_loaded(
        &mut self,
        host: CellId,
        interior: InteriorId,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let index = decode(host, bytes)?;
        let place = Place::Interior(interior, host);
        self.baked.lock().stage(place, index);
        Ok(())
    }

    fn on_interior_activate(&mut self, host: CellId, interior: InteriorId, _world: &mut World) {
        self.want(Place::Interior(interior, host), true);
    }

    fn on_interior_deactivate(&mut self, host: CellId, interior: InteriorId, _world: &mut World) {
        self.want(Place::Interior(interior, host), false);
    }

    fn on_interior_unloaded(&mut self, host: CellId, interior: InteriorId, _world: &mut World) {
        let place = Place::Interior(interior, host);
        self.baked.lock().staged.remove(&place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LGT-69: both rooms of a door see it lead to the other, and lighting hears of a door that has
    /// moved enough or has come to its end.
    #[test]
    fn a_portal_is_an_opening_of_both_its_rooms() {
        let mut door = PortalRecord {
            id: PortalId(4),
            from: InteriorId(1),
            to: Some(InteriorId(2)),
            kind: euc_world::PortalKind::Door,
            flags: 0,
            door: None,
            centre: euc_math::WorldPos::ORIGIN,
            normal: [1.0, 0.0, 0.0],
            half_extents: [0.5, 1.0],
        };
        let other = |door: &PortalRecord, room| opening(door, InteriorId(room), 0.3).to_room;
        assert_eq!((other(&door, 1), other(&door, 2)), (Some(2), Some(1)));
        door.to = None;
        assert_eq!(other(&door, 1), None);
        assert_eq!(opening(&door, InteriorId(1), 0.3).open, 0.3);

        for (had, now, moved) in [
            (0.5, 0.5, false),
            (0.5, 0.51, false),
            (0.5, 0.53, true),
            (0.01, 0.0, true),
            (0.0, 0.0, false),
            (0.99, 1.0, true),
            (1.0, 1.0, false),
            (1.0, 0.995, false),
        ] {
            assert_eq!(has_moved(had, now), moved, "{had} to {now}");
        }
    }

    #[test]
    fn receiver_keys_are_the_streamers_and_differ() {
        let a = CellId::new(0, 3, 4, 0).unwrap();
        let b = CellId::new(0, 4, 3, 0).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for cell in [a, b] {
            for i in 0..1000 {
                let k = receiver_key(cell, i);
                assert_eq!(k >> 62, 0b10);
                assert!(seen.insert(k));
            }
        }
        // Interiors' are apart from every cell's (WPART-46).
        for interior in [InteriorId(1), InteriorId(2)] {
            for i in 0..1000 {
                let k = interior_receiver_key(interior, i);
                assert_eq!(k >> 62, 0b11);
                assert!(seen.insert(k));
            }
        }
    }
}
