//! A streamed world's reflection captures (LGT-27): the captures authored in each cell's
//! `static_lighting` payload, baked by the world cook (LGT-22's cell bake, a scene a capture),
//! come and go with the cell and with the view.
//!
//! [`StreamedCapturesKind`] is the `reflection_captures` payload kind: it stages each cell's
//! decoded index ([`StreamedCaptures`]) as world partition loads, activates, deactivates and
//! unloads the cell. The `reflection_capture` parts are deferred ([`WorldCaptures::register`]):
//! world partition never reads them with the cell. [`WorldCaptures::sync`] runs once a tick
//! after the partition's update: it ranks the active cells' captures by the distance from the
//! view to their boxes and keeps the nearest `r.gi.capture_slots` placed in lighting, reading
//! each one's parts through the game's [`CellIo`] and taking out at once any that fall out of
//! the nearest (reads cancelled). A capture is keyed by [`streamed_capture_id`], from its cell
//! and its index.
//!
//! Relit captures (LGT-31) read only the sun terms of the keys LGT-36's pair names for the sun.
//! When the pair moves, a placed capture reads the new key, keeps the keys it has until the pair
//! is in, then swaps its terms in place (`LightingHandle::set_reflection_capture_terms`): no
//! upload, and its slot is relit with the new terms.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::World;
use euc_lighting::captures::FIXED_TERMS;
use euc_lighting::streamed_captures::{assemble_capture, split_capture};
use euc_lighting::time_keys::{held_key_blend, KeyBlend};
use euc_lighting::{
    CaptureId, LightingError, LightingHandle, ReflectionCapture, StreamedCapture, StreamedCaptures,
    REFLECTION_CAPTURES_NAME, REFLECTION_CAPTURE_NAME,
};
use euc_math::{Vec3, WorldPos};
use euc_world::{
    CellId, CellIo, CellPayloadKind, DataLayerId, IoPoll, IoTicket, PayloadRecord, PayloadRequest,
    WorldError, WorldPartition,
};

/// Counters of [`WorldCaptures`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamedCaptureCounters {
    /// Indexes staged by the payload kind, wanted or not.
    pub staged: u32,
    /// Captures of active cells, and those wanted (the nearest, at most the slots).
    pub candidates: u32,
    pub wanted: u32,
    /// Captures placed in lighting now, and the most placed at once since the start.
    pub placed: u32,
    pub most_placed: u32,
    /// Parts read in flight.
    pub reading: u32,
    /// Since the start: part reads asked for, finished, failed (read or decode) and cancelled.
    pub reads: u64,
    pub read_done: u64,
    pub read_failed: u64,
    pub read_cancelled: u64,
    /// Since the start: captures placed, removed, refused by lighting, and terms swapped.
    pub placements: u64,
    pub removals: u64,
    pub refused: u64,
    pub swaps: u64,
}

#[derive(Debug)]
struct Staged {
    index: Arc<StreamedCaptures>,
    wanted: bool,
    generation: u64,
}

/// A capture part: its base (`None`) or a sun key's term.
type Part = Option<usize>;

struct Live {
    cell: CellId,
    generation: u64,
    entry: StreamedCapture,
    sun_keys: Arc<Vec<Vec3>>,
    /// The base's then each key's payload record in the manifest.
    base_record: Option<PayloadRecord>,
    key_records: Vec<Option<PayloadRecord>>,
    /// Parts read and not yet placed or swapped in.
    base: Option<ReflectionCapture>,
    keys: BTreeMap<usize, ReflectionCapture>,
    reads: BTreeMap<Part, IoTicket>,
    /// What lighting holds: the capture and the keys whose sun terms it carries.
    placed: Option<Arc<ReflectionCapture>>,
    held_keys: Vec<usize>,
    /// The pair the sun names over the capture's keys.
    pair: Option<KeyBlend>,
    /// Lighting refused it (another face size or encoding than the placed captures'): not
    /// read again while it stays wanted.
    refused: bool,
}

impl Live {
    /// The keys whose sun terms the capture should hold: the pair's, none for a capture
    /// without terms or with no sun.
    fn wanted_keys(&self) -> Vec<usize> {
        if !self.entry.relit || self.sun_keys.is_empty() {
            return Vec::new();
        }
        self.pair.map(|p| p.reads()).unwrap_or_default()
    }
}

#[derive(Default)]
struct State {
    staged: BTreeMap<CellId, Staged>,
    live: BTreeMap<CaptureId, Live>,
    next_generation: u64,
    counters: StreamedCaptureCounters,
}

/// A streamed world's reflection captures. Cloning shares it: the payload kind registered with
/// the partition and the copy the client syncs are one.
///
/// A client wires it as:
///
/// ```ignore
/// let captures = WorldCaptures::new();
/// captures.register(&mut partition)?;
/// // Each tick, after the partition's update, with the camera's position:
/// captures.sync(&partition, &mut io, &lighting, camera);
/// ```
#[derive(Clone, Default)]
pub struct WorldCaptures {
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for WorldCaptures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldCaptures")
            .field("counters", &self.counters())
            .finish()
    }
}

/// The id lighting holds a streamed capture under: the top bit set, then a mix of the cell and
/// the capture's index (a game's own capture ids should leave the top bit clear).
pub fn streamed_capture_id(cell: CellId, index: u32) -> CaptureId {
    let mut z = cell.to_bits()
        ^ (u64::from(index) ^ 0x6c62_272e_07bb_0142).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    CaptureId((z ^ (z >> 31)) | (1 << 63))
}

impl WorldCaptures {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The payload kind to register with world partition; it shares this handle's state.
    pub fn payload_kind(&self) -> StreamedCapturesKind {
        StreamedCapturesKind {
            captures: self.clone(),
        }
    }

    /// Registers the `reflection_captures` kind and defers `reflection_capture`, whose parts
    /// [`Self::sync`] reads itself. Do it before the partition's first update.
    pub fn register<B: AsRef<[u8]>>(
        &self,
        partition: &mut WorldPartition<B>,
    ) -> Result<(), WorldError> {
        partition.defer_payload_kind(REFLECTION_CAPTURE_NAME);
        partition.register_payload_kind(Box::new(self.payload_kind()))
    }

    /// Once a tick, after the partition's update: keeps the active cells' captures nearest
    /// `eye` (the view's position) placed in lighting, at most `r.gi.capture_slots`, and their
    /// sun terms those of the sun's pair of keys.
    pub fn sync<B: AsRef<[u8]>>(
        &self,
        partition: &WorldPartition<B>,
        io: &mut dyn CellIo,
        lighting: &LightingHandle,
        eye: WorldPos,
    ) {
        let settings = lighting.settings();
        let to_sun = lighting.time_key_stats().to_sun;
        let slots = settings.capture_slots.clamp(2, 256) as usize;
        let hysteresis = settings.capture_stream_hysteresis_m.max(0.0);
        let mut guard = self.lock();
        let state = &mut *guard;
        let counters = &mut state.counters;

        // Captures whose cell went, or was loaded again.
        let stale: Vec<CaptureId> = state
            .live
            .iter()
            .filter(|(_, live)| {
                state
                    .staged
                    .get(&live.cell)
                    .is_none_or(|s| !s.wanted || s.generation != live.generation)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(live) = state.live.remove(&id) {
                take_out(id, live, io, lighting, counters);
            }
        }

        // The active cells' captures, nearest first: the distance to the box (0 inside), a
        // live capture's less the hysteresis; ties by the smaller box, then the id.
        let mut ranked: Vec<(f32, f32, CaptureId, CellId, usize)> = Vec::new();
        for (cell, staged) in &state.staged {
            if !staged.wanted {
                continue;
            }
            for (n, entry) in staged.index.captures.iter().enumerate() {
                let id = streamed_capture_id(*cell, entry.index);
                let mut d = entry.desc.bounds.distance(eye);
                if state.live.contains_key(&id) {
                    d = (d - hysteresis).max(0.0);
                }
                ranked.push((d, entry.desc.bounds.volume(), id, *cell, n));
            }
        }
        ranked.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        counters.candidates = ranked.len() as u32;
        ranked.truncate(slots);
        counters.wanted = ranked.len() as u32;
        let wanted: BTreeSet<CaptureId> = ranked.iter().map(|r| r.2).collect();

        // Out of the nearest: taken out at once, so no more than the slots are ever placed.
        let gone: Vec<CaptureId> = state
            .live
            .keys()
            .copied()
            .filter(|id| !wanted.contains(id))
            .collect();
        for id in gone {
            if let Some(live) = state.live.remove(&id) {
                take_out(id, live, io, lighting, counters);
            }
        }

        // Newly wanted.
        for &(_, _, id, cell, n) in &ranked {
            if state.live.contains_key(&id) {
                continue;
            }
            let staged = &state.staged[&cell];
            let entry = staged.index.captures[n].clone();
            let payloads: Vec<PayloadRecord> = partition
                .manifest()
                .find(cell)
                .map(|record| partition.manifest().payloads(&record).collect())
                .unwrap_or_default();
            let find = |asset: u128| payloads.iter().find(|p| p.asset == AssetId(asset)).copied();
            state.live.insert(
                id,
                Live {
                    cell,
                    generation: staged.generation,
                    base_record: find(entry.base_asset),
                    key_records: entry.key_assets.iter().map(|a| find(*a)).collect(),
                    sun_keys: Arc::new(staged.index.sun_keys.clone()),
                    entry,
                    base: None,
                    keys: BTreeMap::new(),
                    reads: BTreeMap::new(),
                    placed: None,
                    held_keys: Vec::new(),
                    pair: None,
                    refused: false,
                },
            );
        }

        let mut reading: usize = state.live.values().map(|l| l.reads.len()).sum();
        let budget = settings.capture_stream_reads.max(1) as usize;
        // Nearest first, so reads go to the nearest captures when the budget is short.
        for &(_, _, id, _, _) in &ranked {
            let Some(live) = state.live.get_mut(&id) else {
                continue;
            };
            if live.refused {
                continue;
            }
            // The sun's pair over the capture's keys (LGT-36's rule, with its hysteresis).
            if live.entry.relit && !live.sun_keys.is_empty() {
                let all = vec![true; live.sun_keys.len()];
                let pair = held_key_blend(
                    live.pair,
                    &live.sun_keys,
                    &all,
                    to_sun.unwrap_or(Vec3::ZERO),
                    settings.time_key_hysteresis_deg,
                );
                live.pair = if settings.time_key_blend {
                    pair
                } else {
                    pair.map(|p| p.nearest())
                };
            }
            let wanted_keys = live.wanted_keys();

            // Reads that came back.
            let polled: Vec<(Part, IoTicket)> = live.reads.iter().map(|(p, t)| (*p, *t)).collect();
            for (part, ticket) in polled {
                match io.poll(ticket) {
                    IoPoll::Pending => {}
                    IoPoll::Failed(_) => {
                        live.reads.remove(&part);
                        reading -= 1;
                        counters.read_failed += 1;
                    }
                    IoPoll::Ready(bytes) => {
                        live.reads.remove(&part);
                        reading -= 1;
                        let read = ReflectionCapture::from_bytes(&bytes).and_then(|c| {
                            StreamedCaptures::check_part(&live.entry, part, &c).map(|()| c)
                        });
                        match (read, part) {
                            (Ok(c), None) => {
                                live.base = Some(c);
                                counters.read_done += 1;
                            }
                            (Ok(c), Some(k)) => {
                                live.keys.insert(k, c);
                                counters.read_done += 1;
                            }
                            (Err(_), _) => counters.read_failed += 1,
                        }
                    }
                }
            }

            // Reads of the parts wanted and not in, within the budget.
            let mut parts: Vec<Part> = Vec::new();
            if live.placed.is_none() && live.base.is_none() {
                parts.push(None);
            }
            for &k in &wanted_keys {
                if !live.held_keys.contains(&k) && !live.keys.contains_key(&k) {
                    parts.push(Some(k));
                }
            }
            for part in parts {
                if live.reads.contains_key(&part) || reading >= budget {
                    continue;
                }
                let record = match part {
                    None => live.base_record,
                    Some(k) => live.key_records.get(k).copied().flatten(),
                };
                let Some(record) = record else {
                    continue;
                };
                let ticket = io.request(&PayloadRequest {
                    cell: live.cell,
                    asset: record.asset,
                    level: record.level,
                    stored_bytes: record.stored_bytes,
                    due_tick: None,
                });
                live.reads.insert(part, ticket);
                reading += 1;
                counters.reads += 1;
            }

            // Placed once its base and its pair's keys are in.
            let have = |k: &usize| live.keys.contains_key(k) || live.held_keys.contains(k);
            let ready = wanted_keys.iter().all(have);
            if live.placed.is_none() && ready {
                if let Some(base) = live.base.take() {
                    let keys: Vec<(Vec3, ReflectionCapture)> = wanted_keys
                        .iter()
                        .filter_map(|k| Some((live.sun_keys[*k], live.keys.remove(k)?)))
                        .collect();
                    let placed = assemble_capture(&base, &keys).map(Arc::new).and_then(|c| {
                        lighting
                            .set_reflection_capture(id, Some(c.clone()))
                            .map(|()| c)
                    });
                    match placed {
                        Ok(c) => {
                            live.placed = Some(c);
                            live.held_keys = wanted_keys.clone();
                            counters.placements += 1;
                        }
                        Err(_) => {
                            live.refused = true;
                            live.keys.clear();
                            counters.refused += 1;
                        }
                    }
                }
            } else if let Some(placed) = live.placed.clone()
                && ready
                && live.held_keys != wanted_keys
            {
                // The pair moved: its keys swapped in place, the keys it no longer names dropped.
                let held = placed.terms();
                let term = |k: usize| -> Option<ReflectionCapture> {
                    if let Some(t) = live.keys.get(&k) {
                        return Some(t.clone());
                    }
                    let at = live.held_keys.iter().position(|h| *h == k)?;
                    Some(held?.terms.get(FIXED_TERMS + at)?.clone())
                };
                let keys: Option<Vec<(Vec3, ReflectionCapture)>> = wanted_keys
                    .iter()
                    .map(|k| Some((live.sun_keys[*k], term(*k)?)))
                    .collect();
                let swapped = keys
                    .ok_or_else(|| LightingError::BadCapture("a held key is missing".into()))
                    .and_then(|keys| assemble_capture(&split_capture(&placed).0, &keys))
                    .map(Arc::new)
                    .and_then(|c| {
                        lighting
                            .set_reflection_capture_terms(id, c.clone())
                            .map(|()| c)
                    });
                if let Ok(c) = swapped {
                    live.placed = Some(c);
                    live.held_keys = wanted_keys.clone();
                    live.keys.clear();
                    counters.swaps += 1;
                }
            }
            // Once the pair is in, a key read it no longer names is not needed.
            if ready {
                live.keys.retain(|k, _| wanted_keys.contains(k));
                let extra: Vec<Part> = live
                    .reads
                    .keys()
                    .copied()
                    .filter(|p| p.is_some_and(|k| !wanted_keys.contains(&k)))
                    .collect();
                for part in extra {
                    if let Some(t) = live.reads.remove(&part) {
                        io.cancel(t);
                        reading -= 1;
                        counters.read_cancelled += 1;
                    }
                }
            }
        }

        let placed = state.live.values().filter(|l| l.placed.is_some()).count() as u32;
        counters.staged = state.staged.len() as u32;
        counters.placed = placed;
        counters.most_placed = counters.most_placed.max(placed);
        counters.reading = reading as u32;
    }

    pub fn counters(&self) -> StreamedCaptureCounters {
        self.lock().counters
    }

    /// The captures placed in lighting now, by id.
    pub fn placed(&self) -> Vec<CaptureId> {
        self.lock()
            .live
            .iter()
            .filter(|(_, l)| l.placed.is_some())
            .map(|(id, _)| *id)
            .collect()
    }

    /// The captures wanted now (placed, or being read), by id.
    pub fn wanted(&self) -> Vec<CaptureId> {
        self.lock().live.keys().copied().collect()
    }

    /// The keys whose sun terms a placed capture carries.
    pub fn held_keys(&self, id: CaptureId) -> Option<Vec<usize>> {
        self.lock()
            .live
            .get(&id)
            .filter(|l| l.placed.is_some())
            .map(|l| l.held_keys.clone())
    }

    /// The keys a wanted capture holds or has read (held, and read but not yet swapped in).
    pub fn loaded_keys(&self, id: CaptureId) -> Option<Vec<usize>> {
        self.lock().live.get(&id).map(|l| {
            let mut keys: BTreeSet<usize> = l.held_keys.iter().copied().collect();
            keys.extend(l.keys.keys().copied());
            keys.into_iter().collect()
        })
    }

    /// The capture lighting holds for `id`, as this placed it.
    pub fn capture(&self, id: CaptureId) -> Option<Arc<ReflectionCapture>> {
        self.lock().live.get(&id).and_then(|l| l.placed.clone())
    }
}

/// Takes a capture out: its reads cancelled, and out of lighting if it was placed.
fn take_out(
    id: CaptureId,
    live: Live,
    io: &mut dyn CellIo,
    lighting: &LightingHandle,
    counters: &mut StreamedCaptureCounters,
) {
    for (_, ticket) in live.reads {
        io.cancel(ticket);
        counters.read_cancelled += 1;
    }
    if live.placed.is_some() {
        let _ = lighting.set_reflection_capture(id, None);
        counters.removals += 1;
    }
}

/// The `reflection_captures` payload kind of a [`WorldCaptures`]. A client registers it; a
/// server never loads the payload. Only base content carries captures; a data layer's payload
/// of this kind is ignored.
pub struct StreamedCapturesKind {
    captures: WorldCaptures,
}

impl std::fmt::Debug for StreamedCapturesKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StreamedCapturesKind")
    }
}

impl StreamedCapturesKind {
    fn want(&self, cell: CellId, wanted: bool) {
        if let Some(s) = self.captures.lock().staged.get_mut(&cell) {
            s.wanted = wanted;
        }
    }
}

impl CellPayloadKind for StreamedCapturesKind {
    fn name(&self) -> &'static str {
        REFLECTION_CAPTURES_NAME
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
        let index = StreamedCaptures::decode(bytes).map_err(|e| WorldError::PayloadDecode {
            cell,
            kind: REFLECTION_CAPTURES_NAME,
            reason: e.to_string(),
        })?;
        let mut state = self.captures.lock();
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
        self.captures.lock().staged.remove(&cell);
    }

    fn on_layer_activate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_deactivate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_unloaded(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_ids_are_the_streamers_and_differ() {
        let a = CellId::new(0, 3, 4, 0).unwrap();
        let b = CellId::new(0, 4, 3, 0).unwrap();
        let mut seen = BTreeSet::new();
        for cell in [a, b] {
            for i in 0..1000 {
                let id = streamed_capture_id(cell, i);
                assert!(id.0 >> 63 == 1);
                assert!(seen.insert(id));
            }
        }
    }
}
