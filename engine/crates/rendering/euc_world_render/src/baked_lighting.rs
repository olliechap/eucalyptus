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

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::World;
use euc_lighting::time_keys::{held_key_blend, KeyBlend};
use euc_lighting::{
    BakedCellLighting, BakedChannelLight, BakedKeyLighting, LightKey, LightingHandle, LightmapId,
    LightmapReceiver, ProbeCellDesc, BAKED_LIGHTING_KEY_NAME, BAKED_LIGHTING_NAME,
};
use euc_math::Vec3;
use euc_renderer::InstanceId;
use euc_world::{
    CellId, CellIo, CellPayloadKind, DataLayerId, IoPoll, IoTicket, PayloadRecord, PayloadRequest,
    WorldError, WorldPartition,
};

use crate::statics::WorldStatics;

/// Counters of [`WorldBakedLighting`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BakedLightingCounters {
    /// Indexes staged by the payload kind, wanted or not.
    pub staged: u32,
    /// Cells whose lighting is placed.
    pub live_cells: u32,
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
}

#[derive(Default)]
struct State {
    staged: BTreeMap<CellId, Staged>,
    live: BTreeMap<CellId, Live>,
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
/// baked.sync(&partition, &mut io, &lighting, &statics, &mut |light| keys.get(light));
/// ```
#[derive(Clone, Default)]
pub struct WorldBakedLighting {
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for WorldBakedLighting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldBakedLighting")
            .field("counters", &self.counters())
            .finish()
    }
}

/// The receiver key [`LightingHandle::set_receiver`] holds a streamed instance under: the top
/// bit set, then a mix of the cell and the instance's index (the caller's own keys should leave
/// the top bit clear).
pub fn receiver_key(cell: CellId, instance: u32) -> u64 {
    let mut z = cell.to_bits() ^ (u64::from(instance).wrapping_mul(0x9e37_79b9_7f4a_7c15));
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
        let to_sun = lighting.time_key_stats().to_sun;
        let mut guard = self.lock();
        let state = &mut *guard;
        // Cells that went, or were loaded again, first.
        let stale: Vec<CellId> = state
            .live
            .iter()
            .filter(|(cell, live)| {
                state
                    .staged
                    .get(cell)
                    .is_none_or(|s| !s.wanted || s.generation != live.generation)
            })
            .map(|(cell, _)| *cell)
            .collect();
        for cell in stale {
            if let Some(live) = state.live.remove(&cell) {
                take_out(cell, live, io, lighting, &mut state.counters);
            }
        }
        // Cells that came.
        let grid = *partition.manifest().grid();
        for (cell, staged) in &state.staged {
            if !staged.wanted || state.live.contains_key(cell) {
                continue;
            }
            let index = staged.index.clone();
            let records = partition
                .manifest()
                .find(*cell)
                .map(|record| {
                    let payloads: Vec<PayloadRecord> =
                        partition.manifest().payloads(&record).collect();
                    index
                        .key_assets
                        .iter()
                        .map(|a| payloads.iter().find(|p| p.asset == AssetId(*a)).copied())
                        .collect()
                })
                .unwrap_or_else(|| vec![None; index.keys.len()]);
            let points: Vec<LightKey> = index
                .channel_lights
                .iter()
                .enumerate()
                .map(|(i, l)| lights(l).unwrap_or_else(|| unknown_light(i)))
                .collect();
            let bits = cell.to_bits();
            let probes = index.probes.is_some_and(|p| {
                let bounds = cell.bounds(&grid);
                let desc = ProbeCellDesc {
                    footprint_min: bounds.min,
                    footprint_max: bounds.max,
                    keys: index.keys.clone(),
                    points: points[..p.shadow_points as usize].to_vec(),
                };
                lighting.set_probe_cell(bits, desc).is_ok()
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
            let placements = index.receivers.len() + index.casters.len();
            state.live.insert(
                *cell,
                Live {
                    generation: staged.generation,
                    probes,
                    atlas,
                    records,
                    loaded: vec![false; index.keys.len()],
                    reads: BTreeMap::new(),
                    held: None,
                    placed: vec![None; placements],
                    index,
                },
            );
        }
        // Keys: which each cell wants, reads in and out.
        let mut reading: usize = state.live.values().map(|l| l.reads.len()).sum();
        let budget = settings.stream_key_reads.max(1) as usize;
        for (cell, live) in &mut state.live {
            let bits = cell.to_bits();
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
                        match hand_over(bits, key, &bytes, live, lighting) {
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
                    cell: *cell,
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
                        drop_key(bits, key, live, lighting);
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
                    let now = statics.instance(*cell, None, instance);
                    if now == live.placed[slot] {
                        continue;
                    }
                    let key = receiver_key(*cell, instance);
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
        c.live_cells = state.live.len() as u32;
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
        self.lock().live.get(&cell).map(|l| l.loaded.clone())
    }

    /// The keys a cell is reading.
    pub fn reading_keys(&self, cell: CellId) -> Vec<usize> {
        self.lock()
            .live
            .get(&cell)
            .map(|l| l.reads.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The atlas a cell's lightmaps are in, while placed.
    pub fn atlas(&self, cell: CellId) -> Option<LightmapId> {
        self.lock().live.get(&cell).and_then(|l| l.atlas)
    }
}

/// Decodes a key's payload and hands its halves to lighting.
fn hand_over(
    bits: u64,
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
        lighting
            .set_probe_cell_key(bits, key, decoded.probes)
            .map_err(|e| e.to_string())?;
    }
    if let Some(atlas) = live.atlas {
        lighting
            .set_lightmap_key(atlas, key, decoded.lightmap)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn drop_key(bits: u64, key: usize, live: &mut Live, lighting: &LightingHandle) {
    if live.probes {
        let _ = lighting.set_probe_cell_key(bits, key, None);
    }
    if let Some(atlas) = live.atlas {
        let _ = lighting.set_lightmap_key(atlas, key, None);
    }
    live.loaded[key] = false;
}

/// Takes a cell's lighting away: its reads cancelled, its page, atlas and receivers removed.
fn take_out(
    cell: CellId,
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
        lighting.remove_probe_cell(cell.to_bits());
    }
    if let Some(atlas) = live.atlas {
        lighting.remove_lightmap(atlas);
    }
    let receivers = live.index.receivers.iter().map(|r| r.instance);
    let casters = live.index.casters.iter().copied();
    for (slot, instance) in receivers.chain(casters).enumerate() {
        if live.placed[slot].is_some() {
            lighting.remove_receiver(receiver_key(cell, instance));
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
    fn want(&self, cell: CellId, wanted: bool) {
        if let Some(s) = self.baked.lock().staged.get_mut(&cell) {
            s.wanted = wanted;
        }
    }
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
        let index = BakedCellLighting::decode(bytes).map_err(|e| WorldError::PayloadDecode {
            cell,
            kind: BAKED_LIGHTING_NAME,
            reason: e.to_string(),
        })?;
        let mut state = self.baked.lock();
        state.next_generation += 1;
        let generation = state.next_generation;
        state.staged.insert(
            cell,
            Staged {
                index: Arc::new(index),
                wanted: false,
                generation,
            },
        );
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, _world: &mut World) {
        self.want(cell, true);
    }

    fn on_deactivate(&mut self, cell: CellId, _world: &mut World) {
        self.want(cell, false);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.baked.lock().staged.remove(&cell);
    }

    fn on_layer_activate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_deactivate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_unloaded(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiver_keys_are_the_streamers_and_differ() {
        let a = CellId::new(0, 3, 4, 0).unwrap();
        let b = CellId::new(0, 4, 3, 0).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for cell in [a, b] {
            for i in 0..1000 {
                let k = receiver_key(cell, i);
                assert!(k >> 63 == 1);
                assert!(seen.insert(k));
            }
        }
    }
}
