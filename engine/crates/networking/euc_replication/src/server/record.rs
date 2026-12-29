//! The replay recorder (REPL-09): the server's side of `crate::replay`.
//!
//! Each send, after the gather, the recorder writes what a viewer that owns nothing, has no team
//! and sees every entity would be sent, in the live wire format: `Despawn`, `Spawn`,
//! `EventState`, multicast `Rpc` and `SnapshotMsg`. It reads the state history and the send's
//! change lists and writes into its own buffers, so recording changes nothing a client is sent.
//! Its baselines are its own (a file loses nothing), so the log does not depend on which
//! clients are connected, what they acknowledged or what they lost.
//!
//! A chunk starts with a keyframe: a `Spawn` for every entity and a full body for each. In the
//! keyframe's tick the messages are tagged: `Spawn`s of entities the log already held are for a
//! reader starting at the chunk, `Despawn`s and `EventState`s for one continuing from the tick
//! before, and the rest for both. Every baseline is forgotten at a keyframe, so no delta in a
//! chunk reaches back before it.
//!
//! The file names entities by the recorder's own net ids (REPL-38), not the server's. The server
//! reuses an index only once every client has been sent its `Despawn`, so its ids depend on the
//! clients and their losses. The recorder gives an id to every entity the server creates, in the
//! order the server created them that send, whether or not its `Spawn` is written then: the
//! lowest free index of its own, below 2^21, at that index's next generation. An index is freed
//! at the entity's `Despawn` and is free from the next send; one whose generation reaches 1023 is
//! retired for the rest of the recording, so no id is issued twice. That is the server's rule
//! with no client connected, but the ids are not claimed equal to the server's. (At 2^21 live
//! entities the server parks entities until clients ack, so its create order could depend on
//! the clients; that limit predates REPL-38.)
//!
//! Every `NetEntity` inside a recorded payload is mapped too: a component or RPC whose
//! `EntityRefs::ENTITY_REFS` is true is decoded, each reference is replaced by the recorder's id
//! for it, and the value is encoded again, always (never copied because the mapping happened to
//! be the identity, which would make the bytes depend on the clients). A reference to an entity
//! the recorder does not hold, stale or unknown, becomes [`NetEntity::UNMAPPED`], counted in
//! `ReplayStatus::unmapped_refs`. A reference to an entity that later despawns is not recorded
//! again; its id's generation no longer matches any entity, as on the live wire. Every baseline
//! and "last recorded" value holds mapped bytes, so the file is self-consistent and playback
//! maps nothing.

use super::*;
use crate::replay::container::{ChunkWriter, ReplayHeader, ReplayManifest};
use crate::replay::keyframe::{check_name, keyframe_hook_id, KeyframeOut, KeyframeSourceStatus};
use crate::replay::{
    ReplayDesc, ReplayOut, WhenBehind, CH_EVENTS, CH_KEYFRAME_EXT, CH_RPC_UNRELIABLE, CH_SNAPSHOT,
    TAG_ALWAYS, TAG_KEYFRAME, TAG_SEQUENTIAL,
};
use crate::KeyframeSource;

/// The bytes the recorder fills a `SnapshotMsg` to, as a live one fills a packet. An entity
/// whose body is larger goes alone in a message of its own.
const SNAPSHOT_BYTES: usize = 1200;

/// What the log holds of one entity.
#[derive(Debug, Default)]
struct RecEnt {
    net: Option<NetEntity>,
    /// The recorder's id for the server's entity at this index, from the tick it was first
    /// written (or tried, if that `Spawn` could not be written) until its `Despawn` (REPL-38).
    local: Option<(NetEntity, NetEntity)>,
    /// The tick of its last recorded snapshot state in this chunk.
    base: Option<u64>,
    /// Its mapped values at `base` of components that hold entity references (REPL-38): the
    /// delta base, since mapping the server's state at `base` again could differ.
    refs: StateBuf,
    /// Its event-stream values as last recorded.
    events: StateBuf,
}

pub(super) struct Recorder {
    /// Until the first recorded tick, which the header names.
    pending: Option<(ReplayHeader, ReplayOut, bool, u16)>,
    writer: Option<ChunkWriter>,
    /// Why the recording could not start writing.
    failed: Option<String>,
    chunk_ticks: u32,
    /// Per component: not recorded (its condition, or the exclude list).
    skip: Vec<bool>,
    skip_rpc: Vec<bool>,
    ents: Vec<RecEnt>,
    plan: Vec<Planned>,
    arena: Vec<u8>,
    parts: Vec<(u16, u32)>,
    base: StateBuf,
    target: StateBuf,
    current: StateBuf,
    msg: Vec<u8>,
    nets: Vec<NetEntity>,
    /// The recorder's net ids (REPL-38).
    ids: LocalIds,
    /// Entities the server held before the recording gave them ids, by `Entity` bits.
    unheld: Vec<(u64, NetEntity)>,
    /// Scratch for a mapped encoding (REPL-38).
    mapped: Vec<u8>,
    /// References mapped to `NetEntity::UNMAPPED` (REPL-38).
    unmapped: u64,
    /// Messages that could not be written: over the message limit, or an encode failure.
    dropped: u64,
    /// A benchmark records each tick itself ([`ReplicationServer::bench_record_tick`]).
    held: bool,
    /// The keyframe sources recorded, in ascending id order, `exclude`d ones left out (REPL-41).
    sources: Vec<(u64, KeyframeSource)>,
    /// One source's records at a keyframe, reused.
    ext: KeyframeOut,
    /// Each source's cap per keyframe: `repl.replay.keyframe_ext_max_bytes`.
    ext_cap: usize,
    /// Per source in `sources`, what it wrote.
    ext_status: Vec<KeyframeSourceStatus>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("writer", &self.writer)
            .field("dropped", &self.dropped)
            .finish_non_exhaustive()
    }
}

/// A `Spawn` of `state` into `buf`, as [`wire::spawn`] writes it with `owned` false; its length.
fn write_spawn(
    buf: &mut Vec<u8>,
    tick: u64,
    net: NetEntity,
    class: NetClass,
    template: Option<AssetId>,
    state: &StateBuf,
) -> Option<usize> {
    let mut bits = 8 + 64 + 32 + 16 + 1 + 128 + 1 + varuint_bits(state.len() as u64);
    for (id, b, _) in state.iter() {
        bits += varuint_bits(u64::from(id.index())) + u64::from(b);
    }
    write_msg(buf, bits, |w| {
        w.write_bits(u64::from(wire::KIND_SPAWN), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)?;
        w.write_bits(u64::from(class.index()), 16)?;
        w.write_bool(template.is_some())?;
        if let Some(AssetId(id)) = template {
            w.write_bits(id as u64, 64)?;
            w.write_bits((id >> 64) as u64, 64)?;
        }
        w.write_bool(false)?;
        w.write_varuint(state.len() as u64)?;
        for (id, b, bytes) in state.iter() {
            w.write_varuint(u64::from(id.index()))?;
            wire::write_raw(w, bytes, b)?;
        }
        Ok(())
    })
}

/// An `EventState` into `buf`, as [`wire::event_state`] writes it; its length.
fn write_event_state(
    buf: &mut Vec<u8>,
    tick: u64,
    net: NetEntity,
    id: ComponentNetId,
    value: Option<(u32, &[u8])>,
) -> Option<usize> {
    let bits = 8
        + 64
        + 32
        + varuint_bits(u64::from(id.index()))
        + 1
        + value.map_or(0, |(b, _)| u64::from(b));
    write_msg(buf, bits, |w| {
        w.write_bits(u64::from(wire::KIND_EVENT_STATE), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)?;
        w.write_varuint(u64::from(id.index()))?;
        w.write_bool(value.is_some())?;
        match value {
            Some((b, bytes)) => wire::write_raw(w, bytes, b),
            None => Ok(()),
        }
    })
}

/// A `Despawn` into `buf`; its length.
fn write_despawn(buf: &mut Vec<u8>, tick: u64, net: NetEntity) -> Option<usize> {
    write_msg(buf, 8 + 64 + 32, |w| {
        w.write_bits(u64::from(wire::KIND_DESPAWN), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)
    })
}

/// What [`map_value`] did with a value (REPL-38).
enum Mapped {
    /// Its component holds no entity reference: the bytes as they are.
    Unflagged,
    /// Decoded, mapped and encoded into the scratch, this many bits.
    To(u32),
    /// It did not decode or encode: left out.
    Failed,
}

/// The recorder's id for the server's reference `bits`, or [`NetEntity::UNMAPPED`] for one the
/// recorder does not hold (REPL-38).
fn map_ref(ents: &[RecEnt], bits: &mut u32, unmapped: &mut u64) {
    let net = NetEntity::from_bits(*bits);
    let local = ents
        .get(net.index() as usize)
        .and_then(|e| e.local)
        .and_then(|(server, local)| (server == net).then_some(local));
    *bits = match local {
        Some(local) => local.to_bits(),
        None => {
            *unmapped += 1;
            NetEntity::UNMAPPED.to_bits()
        }
    };
}

/// Maps the entity references in component `id`'s encoding `bytes` into `scratch`, when its
/// type holds any; always decoded and encoded again, never copied (REPL-38, E13).
fn map_value(
    registry: &ReplicationRegistry,
    ents: &[RecEnt],
    scratch: &mut Vec<u8>,
    unmapped: &mut u64,
    id: ComponentNetId,
    bytes: &[u8],
) -> Mapped {
    let Some(c) = registry.component(id) else {
        return Mapped::Failed;
    };
    if !c.entity_refs {
        return Mapped::Unflagged;
    }
    scratch.clear();
    let mut r = BitReader::new(bytes);
    match (c.map_refs)(&mut r, scratch, &mut |b| map_ref(ents, b, unmapped)) {
        Ok(bits) => Mapped::To(bits),
        Err(_) => Mapped::Failed,
    }
}

/// The recorder's own net ids (REPL-38): per index, its latest generation; the free indices,
/// sorted highest first so the lowest pops; and those freed this send, free from the next.
#[derive(Debug, Default)]
struct LocalIds {
    gens: Vec<u16>,
    free: Vec<u32>,
    freed_now: Vec<u32>,
}

impl LocalIds {
    /// The highest generation; an index that reaches it is retired, never freed, so no id is
    /// issued twice in one recording.
    const LAST_GENERATION: u16 = (1 << NetEntity::GENERATION_BITS) - 1;

    /// The lowest free index at its next generation, else a new index below 2^21; `None` past
    /// that.
    fn give(&mut self) -> Option<NetEntity> {
        if let Some(index) = self.free.pop() {
            let g = self.gens.get_mut(index as usize)?;
            *g += 1;
            return NetEntity::new(index, *g);
        }
        let index = u32::try_from(self.gens.len()).ok()?;
        if index >= DYNAMIC_INDEX_LIMIT {
            return None;
        }
        self.gens.push(0);
        NetEntity::new(index, 0)
    }

    /// Ends `local`: its index is free from the next send, unless its generation is the last.
    fn end(&mut self, local: NetEntity) {
        if local.generation() < Self::LAST_GENERATION {
            self.freed_now.push(local.index());
        }
    }

    /// Frees the indices ended this send.
    fn next_send(&mut self) {
        if !self.freed_now.is_empty() {
            self.free.append(&mut self.freed_now);
            self.free.sort_unstable_by(|a, b| b.cmp(a));
        }
    }
}

impl Recorder {
    fn holds(&self, net: NetEntity) -> bool {
        self.ents
            .get(net.index() as usize)
            .is_some_and(|e| e.net == Some(net))
    }

    /// The recorder's id for the server's `net`, if it has given it one (REPL-38).
    fn local(&self, net: NetEntity) -> Option<NetEntity> {
        self.ents
            .get(net.index() as usize)
            .and_then(|e| e.local)
            .and_then(|(server, local)| (server == net).then_some(local))
    }

    /// Gives the server's `net` the recorder's id, if it has none; `None` past the id space
    /// (the entity is then not recorded).
    fn give_local(&mut self, net: NetEntity) -> Option<NetEntity> {
        if let Some(local) = self.local(net) {
            return Some(local);
        }
        let local = self.ids.give()?;
        self.ents[net.index() as usize].local = Some((net, local));
        Some(local)
    }

    /// Ends the server's `net`'s recorder id.
    fn end_local(&mut self, net: NetEntity) {
        if let Some(local) = self.local(net) {
            self.ents[net.index() as usize].local = None;
            self.ids.end(local);
        }
    }

    /// Runs each keyframe source and writes its records, each as one message: the source's id,
    /// then the record.
    fn keyframe_sources(&mut self, world: &World, tick: u64) {
        let mut ext = std::mem::take(&mut self.ext);
        for k in 0..self.sources.len() {
            let (id, source) = self.sources[k];
            ext.reset(self.ext_cap);
            // A diagnostic for `ReplayStatus`, never read by the simulation (ruling R8).
            #[allow(clippy::disallowed_methods)]
            let started = std::time::Instant::now();
            source(world, tick, &mut ext);
            #[allow(clippy::disallowed_methods)]
            let took = started.elapsed().as_micros() as u64;
            for record in ext.records() {
                self.msg.clear();
                self.msg.extend_from_slice(&id.to_le_bytes());
                self.msg.extend_from_slice(record);
                let len = self.msg.len();
                self.put(TAG_KEYFRAME | CH_KEYFRAME_EXT, Some(len), true);
            }
            let status = &mut self.ext_status[k];
            status.last_bytes = ext.len() as u64;
            status.most_bytes = status.most_bytes.max(status.last_bytes);
            status.refused += u64::from(ext.refused());
            status.last_us = took;
            status.most_us = status.most_us.max(took);
        }
        self.ext = ext;
    }

    fn put(&mut self, tag: u8, len: Option<usize>, keyframe: bool) -> bool {
        let Some(writer) = &mut self.writer else {
            return false;
        };
        let written = len.is_some_and(|len| writer.message(tag, &self.msg[..len], keyframe));
        if !written {
            self.dropped += 1;
        }
        written
    }

    /// Records `tick` from the server's state after its gather.
    fn tick(&mut self, s: &ReplicationServer, world: &World, tick: u64) {
        if let Some((mut header, sink, wait, headroom_s)) = self.pending.take() {
            header.start_tick = tick;
            header.tick_rate = s.tick_rate;
            if self.chunk_ticks == 0 {
                self.chunk_ticks = u32::from(s.tick_rate) * crate::replay::KEYFRAME_SECONDS;
            }
            header.chunk_ticks = self.chunk_ticks;
            match ChunkWriter::start(&header, sink, wait, headroom_s) {
                Ok(w) => self.writer = Some(w),
                Err(e) => {
                    tracing::error!(error = %e, "replication could not start recording the replay");
                    self.failed = Some(e.to_string());
                }
            }
        }
        let Some(writer) = &mut self.writer else {
            return;
        };
        if !writer.check() {
            return;
        }
        let key = writer
            .chunk_first()
            .is_none_or(|first| tick - first >= u64::from(self.chunk_ticks));
        if key {
            writer.end_chunk();
        }
        writer.begin_tick(tick);
        if self.ents.len() < s.generations.len() {
            self.ents.resize_with(s.generations.len(), RecEnt::default);
        }
        let resync = s.gatherer.changes.resync;
        let every = key || resync;
        // In the keyframe's tick, what only a reader continuing from the tick before applies.
        let seq = if key { TAG_SEQUENTIAL } else { TAG_ALWAYS };

        // 1. Despawns, in the recorder's id order. An entity given an id whose `Spawn` was
        // never written gives its id back unwritten.
        let mut nets = std::mem::take(&mut self.nets);
        nets.clear();
        for &net in &s.retired_now {
            if self.holds(net) {
                nets.push(net);
            } else {
                self.end_local(net);
            }
        }
        nets.sort_unstable_by_key(|n| self.local(*n).map(NetEntity::index));
        for &net in &nets {
            let Some(local) = self.local(net) else {
                continue;
            };
            let len = write_despawn(&mut self.msg, tick, local);
            self.put(seq | CH_EVENTS, len, false);
            self.end_local(net);
            let e = &mut self.ents[net.index() as usize];
            e.net = None;
            e.base = None;
            e.events.clear();
        }
        if key {
            for e in &mut self.ents {
                e.base = None;
            }
        }

        // 2. Ids, then spawns and event-stream values in the recorder's id order. Every entity
        // the server created this send gets an id first, in the order it created them, whether
        // or not its `Spawn` is written now, so a reference to it maps before its `Spawn`
        // (REPL-38). At a keyframe or a resync, any entity still without one (held before the
        // recording started, or past the id space before) gets one, by its world `Entity` bits.
        for &net in &s.created {
            if s.table.get(&net).is_some() {
                let _ = self.give_local(net);
            }
        }
        if every {
            let mut unheld = std::mem::take(&mut self.unheld);
            unheld.clear();
            for (net, rec) in s.table.iter() {
                if self.local(*net).is_none() {
                    unheld.push((rec.entity.to_bits(), *net));
                }
            }
            unheld.sort_unstable();
            for &(_, net) in &unheld {
                let _ = self.give_local(net);
            }
            self.unheld = unheld;
        }
        // Then the entities written: every entity at a keyframe or a resync, else this send's
        // new entities and the ones an event-stream value changed on.
        nets.clear();
        if every {
            nets.extend(s.table.keys().copied());
        } else {
            nets.extend(s.new.iter().map(|(n, _)| *n));
            nets.extend_from_slice(&s.gatherer.event_changed);
            nets.sort_unstable();
            nets.dedup();
        }
        nets.retain(|n| {
            s.table.get(n).is_some() && s.history.born(*n).is_some() && self.local(*n).is_some()
        });
        nets.sort_unstable_by_key(|n| self.local(*n).map(NetEntity::index));
        for &net in &nets {
            let Some(rec) = s.table.get(&net) else {
                continue;
            };
            let Some(local) = self.local(net) else {
                continue;
            };
            let held = self.holds(net);
            // The event-stream values now.
            self.current.clear();
            self.target.clear();
            for (id, bits, bytes) in s.history.latest_all(net) {
                let i = usize::from(id.index());
                if self.skip.get(i).copied().unwrap_or(true) {
                    continue;
                }
                let (bits, bytes) = match map_value(
                    &s.registry,
                    &self.ents,
                    &mut self.mapped,
                    &mut self.unmapped,
                    id,
                    bytes,
                ) {
                    Mapped::Unflagged => (bits, bytes),
                    Mapped::To(bits) => (bits, &self.mapped[..]),
                    Mapped::Failed => {
                        self.dropped += 1;
                        continue;
                    }
                };
                self.target.push(id, bits, bytes);
                if s.meta[i].0 == StreamKind::Event {
                    self.current.push(id, bits, bytes);
                }
            }
            if held {
                // Changed and added values, then removed ones.
                let mut current = std::mem::take(&mut self.current);
                let mut events = std::mem::take(&mut self.ents[net.index() as usize].events);
                for (id, bits, bytes) in current.iter() {
                    if events.get(id) != Some((bits, bytes)) {
                        let len =
                            write_event_state(&mut self.msg, tick, local, id, Some((bits, bytes)));
                        self.put(seq | CH_EVENTS, len, false);
                    }
                }
                for (id, _, _) in events.iter() {
                    if current.get(id).is_none() {
                        let len = write_event_state(&mut self.msg, tick, local, id, None);
                        self.put(seq | CH_EVENTS, len, false);
                    }
                }
                std::mem::swap(&mut current, &mut events);
                self.ents[net.index() as usize].events = events;
                self.current = current;
            }
            if !held || key {
                let len = write_spawn(
                    &mut self.msg,
                    tick,
                    local,
                    rec.class,
                    rec.template,
                    &self.target,
                );
                let tag = if held { TAG_KEYFRAME } else { TAG_ALWAYS };
                if !self.put(tag | CH_EVENTS, len, key) {
                    // Not in the log: tried again at the next keyframe.
                    continue;
                }
            }
            if !held {
                let mut current = std::mem::take(&mut self.current);
                let e = &mut self.ents[net.index() as usize];
                e.net = Some(net);
                e.base = None;
                std::mem::swap(&mut e.events, &mut current);
                self.current = current;
            }
        }

        // 3. Multicast RPCs about entities the log holds: reliable ones in `events` order, then
        // the unreliable ones.
        for reliable in [true, false] {
            for m in &s.rpc_multicast {
                if m.reliable != reliable
                    || self
                        .skip_rpc
                        .get(usize::from(m.id))
                        .copied()
                        .unwrap_or(true)
                    || !self.holds(m.about)
                {
                    continue;
                }
                let channel = if reliable {
                    CH_EVENTS
                } else {
                    CH_RPC_UNRELIABLE
                };
                // Named by the recorder's id, and its arguments' references mapped (REPL-38).
                self.msg.clear();
                let flagged = s.registry.rpc(m.id).filter(|r| r.entity_refs);
                match flagged {
                    None => self.msg.extend_from_slice(&m.bytes),
                    Some(rpc) => {
                        const ARGS: usize =
                            ((wire::RPC_HEADER_BITS + wire::RPC_ABOUT_BITS) / 8) as usize;
                        let (Some(head), Some(args)) = (m.bytes.get(..ARGS), m.bytes.get(ARGS..))
                        else {
                            self.dropped += 1;
                            continue;
                        };
                        self.msg.extend_from_slice(head);
                        let mut r = BitReader::new(args);
                        let (ents, unmapped) = (&self.ents, &mut self.unmapped);
                        if (rpc.map_refs)(&mut r, &mut self.msg, &mut |b| {
                            map_ref(ents, b, unmapped)
                        })
                        .is_err()
                        {
                            self.dropped += 1;
                            continue;
                        }
                    }
                }
                let named = self
                    .local(m.about)
                    .is_some_and(|local| wire::rpc_set_about(&mut self.msg, local));
                let msg = &self.msg;
                let written = named
                    && self
                        .writer
                        .as_mut()
                        .is_some_and(|w| w.message(TAG_ALWAYS | channel, msg, false));
                if !written {
                    self.dropped += 1;
                }
            }
        }

        // 4. Snapshot state: every entity in full at a keyframe; else what changed, as a delta
        // against the entity's last recorded state while the ring still holds it.
        if every {
            nets.clear();
            nets.extend(s.table.keys().copied());
        } else {
            nets.clear();
            nets.extend_from_slice(&s.changes);
        }
        self.plan.clear();
        self.arena.clear();
        self.parts.clear();
        let ring = u64::from(s.ring_ticks);
        for &net in &nets {
            if !self.holds(net) {
                continue;
            }
            let Some(local) = self.local(net) else {
                continue;
            };
            let skip = &self.skip;
            let recorded =
                |id: ComponentNetId| !skip.get(usize::from(id.index())).copied().unwrap_or(true);
            // The state now, mapped (REPL-38); and the mapped values of components holding
            // references, kept as the next delta's base.
            self.target.clear();
            for (id, bits, bytes) in s.history.components_at(net, tick) {
                if !recorded(id) {
                    continue;
                }
                match map_value(
                    &s.registry,
                    &self.ents,
                    &mut self.mapped,
                    &mut self.unmapped,
                    id,
                    bytes,
                ) {
                    Mapped::Unflagged => self.target.push(id, bits, bytes),
                    Mapped::To(bits) => self.target.push(id, bits, &self.mapped),
                    Mapped::Failed => self.dropped += 1,
                }
            }
            let base = self.ents[net.index() as usize]
                .base
                .filter(|b| tick - b < ring && s.history.born(net).is_some_and(|born| *b >= born));
            let body = match base {
                None => write_full_body(&mut self.arena, &mut self.parts, &self.target),
                Some(b) => {
                    // The base as recorded at `b`: a value holding references from the mapped
                    // copy kept then, since mapping the state at `b` now could differ.
                    self.base.clear();
                    let kept = &self.ents[net.index() as usize].refs;
                    for (id, bits, bytes) in s.history.components_at(net, b) {
                        if !recorded(id) {
                            continue;
                        }
                        if s.registry.component(id).is_some_and(|c| c.entity_refs) {
                            if let Some((bits, bytes)) = kept.get(id) {
                                self.base.push(id, bits, bytes);
                            }
                        } else {
                            self.base.push(id, bits, bytes);
                        }
                    }
                    let start = self.arena.len();
                    let body = write_delta_body(
                        &mut self.arena,
                        &mut self.parts,
                        &s.registry,
                        &self.base,
                        &self.target,
                    );
                    if body.is_some_and(|b| b.empty) {
                        // Nothing the log records changed.
                        self.arena.truncate(start);
                        continue;
                    }
                    body
                }
            };
            let Some(body) = body else {
                self.dropped += 1;
                continue;
            };
            self.plan.push(Planned {
                offset: base.map_or(0, |b| tick - b),
                net: local,
                body,
                full: base.is_none(),
                facts: 0,
                unsettled: false,
            });
            let e = &mut self.ents[net.index() as usize];
            e.base = Some(tick);
            e.refs.clear();
            for (id, bits, bytes) in self.target.iter() {
                if s.registry.component(id).is_some_and(|c| c.entity_refs) {
                    e.refs.push(id, bits, bytes);
                }
            }
        }
        self.nets = nets;
        order_plan(&mut self.plan);
        let limit = (SNAPSHOT_BYTES * 8) as u64;
        let mut k = 0;
        while k < self.plan.len() {
            // Entities while they fit; at least one.
            let mut bits = wire::SNAPSHOT_FIXED_BITS;
            let mut end = k;
            while end < self.plan.len() {
                // Its group's offset and count, its index, generation and length, at most.
                let own = u64::from(self.plan[end].body.bits) + 2 * 80 + 40 + 10 + 40;
                if end > k && bits + own > limit {
                    break;
                }
                bits += own;
                end += 1;
            }
            let len = write_snapshot(
                &mut self.msg,
                &self.arena,
                tick,
                &[],
                &self.plan[k..end],
                bits,
            );
            self.put(TAG_ALWAYS | CH_SNAPSHOT, len, key);
            k = end;
        }
        // 5. Keyframe sources (REPL-41), after the spawns and snapshots so a reader's sinks run
        // once the proxies exist; in ascending id order, never registration order.
        if key {
            self.keyframe_sources(world, tick);
        }
        if let Some(writer) = &mut self.writer {
            writer.end_tick();
        }
        // Indices freed this send are free from the next, lowest first (REPL-38).
        self.ids.next_send();
    }
}

/// What a recording is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplayStatus {
    /// Still writing ticks.
    pub recording: bool,
    /// Why it stopped, when it did: the writer failed or fell behind.
    pub error: Option<String>,
    /// Messages left out: over the message limit, or an encode failure.
    pub dropped_messages: u64,
    /// Buffers and chunk ends handed to the writer thread that it has not finished: 0 when it
    /// has caught up.
    pub pending: u64,
    /// Tick-record hand-overs that waited for the writer to return a buffer: Wait mode only,
    /// on a run faster than the writer (REPL-40).
    pub waits: u64,
    /// Mappings of an entity reference that missed, written as `NetEntity::UNMAPPED`
    /// (REPL-38): counted each time a value holding one is recorded, keyframes included, so one
    /// dangling reference re-recorded on many sends counts many times. Not a count of distinct
    /// references.
    pub unmapped_refs: u64,
    /// The headroom asked for, in seconds (`repl.replay.headroom_s`, REPL-36).
    pub headroom_s: u16,
    /// How long a stalled sink can hold the writer before the recording stops, at the raw rate
    /// measured so far, in milliseconds; `None` before a second of stream, or before the first
    /// tick. Stop mode only grows the pool to the headroom; Wait mode waits instead.
    pub headroom_ms: Option<u64>,
    /// Buffers in the writer's pool now.
    pub pool_buffers: u64,
    /// The most buffers the writer held at once: how close the recording came to stopping.
    pub pool_high_water: u64,
    /// The capacity of the buffers waiting in the writer's pool, in bytes: at most
    /// `pool_buffers` × 64 KiB, whatever the largest tick (REPL-43).
    pub pool_bytes: u64,
    /// Each keyframe source the recording writes: its bytes, refusals and time per keyframe
    /// (REPL-41).
    pub keyframe_sources: Vec<KeyframeSourceStatus>,
}

/// How long a server dropped with a recording running waits for the replay writer to write
/// the last chunk and the index (REPL-30): the kernel spec's hard limit on draining at shutdown.
pub const REPLAY_SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The least the plugin's shutdown hook waits for the replay writer, even when the plugins shut
/// down before it used up the kernel's shutdown limit (review N4 of KERN-27). Without it the hook
/// would be handed zero, its finish would time out at once, and since the finish takes the
/// recorder the drop's backstop could not try again, so the file would lose its index. It can
/// take the app's whole shutdown past the kernel's 2 s limit by at most this much, and only when
/// earlier hooks overran it.
pub const REPLAY_SHUTDOWN_FLOOR: std::time::Duration = std::time::Duration::from_millis(100);

/// How long the shutdown hook waits for the replay writer when `left` is what remains of the
/// kernel's shutdown limit: at least [`REPLAY_SHUTDOWN_FLOOR`], at most [`REPLAY_SHUTDOWN_WAIT`].
pub(crate) fn replay_shutdown_wait(left: std::time::Duration) -> std::time::Duration {
    left.clamp(REPLAY_SHUTDOWN_FLOOR, REPLAY_SHUTDOWN_WAIT)
}

/// A server dropped with a recording still running finishes it, so its file keeps the last
/// chunk and the index (REPL-30). The plugin's shutdown hook does this when the app exits
/// (KERN-27); the drop is the backstop for an exit that ran no hook, such as a panic. The wait
/// is bounded by [`REPLAY_SHUTDOWN_WAIT`]; a writer that failed or does not finish in time is
/// reported, not waited on.
impl Drop for ReplicationServer {
    fn drop(&mut self) {
        self.finish_replay_at_shutdown(REPLAY_SHUTDOWN_WAIT);
    }
}

impl ReplicationServer {
    /// Finishes a running recording within `limit` and reports how it went: the plugin's
    /// shutdown hook and the drop's backstop (KERN-27). Nothing to do when none runs.
    pub(crate) fn finish_replay_at_shutdown(&mut self, limit: std::time::Duration) {
        match self.finish_replay_within(Some(limit)) {
            None => {}
            Some(Ok(m)) => tracing::info!(
                "replication: the replay was finished at shutdown: {} ticks, {} bytes",
                m.ticks,
                m.bytes
            ),
            Some(Err(e)) => {
                tracing::warn!("replication: the replay was not finished at shutdown: {e}")
            }
        }
    }
}

impl ReplicationServer {
    /// Starts recording a replay log to `sink`, from the next [`Self::send`] on (REPL-09). The
    /// log is the message stream of a viewer that owns nothing, has no team and sees every
    /// entity: see `crate::replay` for what it holds and the rule on who may be sent it.
    ///
    /// Refused: in [`SendMode::FullState`], which keeps no history, and while a recording runs
    /// (`ReplayStart`); a `chunk_ticks` of zero or over [`crate::MAX_CHUNK_TICKS`], or a build id
    /// over 64 bytes (`ReplayStart`); an `exclude` entry that names nothing registered
    /// (`ReplayExclude`); and any public component or multicast RPC whose name reads as personal
    /// data and is in neither `exclude` nor `public` (`ReplayPrivacy`).
    ///
    /// The tick thread only encodes. A writer thread compresses and writes; when it fails or
    /// falls behind, the recording stops, which [`Self::replay_status`] and
    /// [`Self::finish_replay`] report.
    pub fn start_replay(
        &mut self,
        desc: ReplayDesc,
        sink: ReplayOut,
    ) -> Result<(), ReplicationError> {
        if self.mode != SendMode::Delta {
            return Err(ReplicationError::ReplayStart(
                "recording needs `SendMode::Delta`",
            ));
        }
        if self.recorder.is_some() {
            return Err(ReplicationError::ReplayStart(
                "a replay is already being recorded",
            ));
        }
        if desc
            .chunk_ticks
            .is_some_and(|t| t == 0 || t > crate::MAX_CHUNK_TICKS)
        {
            return Err(ReplicationError::ReplayStart(
                "a keyframe interval of zero or over 2400 ticks",
            ));
        }
        if desc.build_id.len() > crate::MAX_BUILD_ID_BYTES {
            return Err(ReplicationError::ReplayStart("a build id over 64 bytes"));
        }
        let headroom_s = desc.headroom_s.unwrap_or(self.replay_headroom_s);
        if !crate::REPLAY_HEADROOM_S_RANGE.contains(&headroom_s) {
            return Err(ReplicationError::ReplayStart(
                "a replay headroom outside 1 to 60 seconds",
            ));
        }
        let names: Vec<&str> = self
            .keyframe_sources
            .iter()
            .map(|(_, name, _)| name.as_str())
            .collect();
        let (mut skip, skip_rpc) = crate::replay::filter(&self.registry, &desc, &names)?;
        // Registration closes here, whether or not the recording writes a tick (ruling R4).
        self.keyframe_hooks_closed = true;
        let recorded: Vec<&(u64, String, KeyframeSource)> = self
            .keyframe_sources
            .iter()
            .filter(|(_, name, _)| !desc.exclude.iter().any(|n| n == name))
            .collect();
        for (i, (_, condition)) in self.meta.iter().enumerate() {
            // The recorder owns nothing and has no team.
            if !passes(*condition, 0) {
                skip[i] = true;
            }
        }
        let header = ReplayHeader {
            wire_version: WIRE_VERSION,
            registry_schema_hash: self.registry.schema_hash(),
            class_table_hash: self.registry.class_table_hash(),
            tick_rate: self.tick_rate,
            ring_ticks: self.ring_ticks,
            chunk_ticks: desc.chunk_ticks.unwrap_or(0),
            map: desc.map.map_or(0, |AssetId(id)| id),
            start_tick: 0,
            replay_id: desc.replay_id,
            build_id: desc.build_id,
            keyframe_sources: recorded
                .iter()
                .map(|(id, name, _)| (*id, name.clone()))
                .collect(),
        };
        let sources = recorded.iter().map(|(id, _, f)| (*id, *f)).collect();
        let ext_status = recorded
            .iter()
            .map(|(id, name, _)| KeyframeSourceStatus {
                id: *id,
                name: name.clone(),
                ..KeyframeSourceStatus::default()
            })
            .collect();
        self.recorder = Some(Box::new(Recorder {
            pending: Some((
                header,
                sink,
                desc.when_behind == WhenBehind::Wait,
                headroom_s,
            )),
            writer: None,
            failed: None,
            chunk_ticks: desc.chunk_ticks.unwrap_or(0),
            skip,
            skip_rpc,
            ents: Vec::new(),
            ids: LocalIds::default(),
            unheld: Vec::new(),
            mapped: Vec::new(),
            unmapped: 0,
            plan: Vec::new(),
            arena: Vec::new(),
            parts: Vec::new(),
            base: StateBuf::default(),
            target: StateBuf::default(),
            current: StateBuf::default(),
            msg: Vec::new(),
            nets: Vec::new(),
            dropped: 0,
            held: false,
            sources,
            ext: KeyframeOut::default(),
            ext_cap: self.replay_keyframe_ext_max_bytes as usize,
            ext_status,
        }));
        Ok(())
    }

    /// Adds a keyframe source (REPL-41): `write` runs in every replay keyframe tick, after the
    /// entities, and its records are handed to the matching sink of a client that seeks to that
    /// keyframe ([`crate::ReplicationClient::add_keyframe_sink`]). Sources run in ascending id
    /// order ([`crate::keyframe_hook_id`] of `name`, which follows the `module::Name` rule of
    /// [`crate::Rpc::NAME`]), each within `repl.replay.keyframe_ext_max_bytes` per keyframe.
    /// `name` is checked by the replay privacy rule at `start_replay`, and
    /// [`ReplayDesc::exclude`] and [`ReplayDesc::public`] may list it.
    ///
    /// Refused with [`ReplicationError::KeyframeHooksClosed`] once a recording has started, and
    /// with [`ReplicationError::KeyframeHook`] for a name that is empty or over 255 bytes or
    /// whose id another source already has. The source's code is pinned
    /// ([`euc_kernel::code_pin`]) while this server lives, so a plugin host refuses to unload
    /// the plugin it came from until the server is dropped (SCRIPT-31).
    pub fn add_keyframe_source(
        &mut self,
        name: &str,
        write: KeyframeSource,
    ) -> Result<(), ReplicationError> {
        if self.keyframe_hooks_closed {
            return Err(ReplicationError::KeyframeHooksClosed);
        }
        check_name(name)?;
        let id = keyframe_hook_id(name);
        let at = match self.keyframe_sources.binary_search_by_key(&id, |s| s.0) {
            Ok(k) => {
                return Err(ReplicationError::KeyframeHook(format!(
                    "`{name}` has the id of `{}` ({id:#018x})",
                    self.keyframe_sources[k].1
                )))
            }
            Err(at) => at,
        };
        self.keyframe_pins.push(euc_kernel::code_pin::CodePin::new(
            format!("`{name}` keyframe source"),
            write as usize,
        ));
        self.keyframe_sources
            .insert(at, (id, name.to_string(), write));
        Ok(())
    }

    /// Whether a recording runs and has not stopped by itself: [`ReplayStatus::recording`], for
    /// every tick.
    pub(crate) fn is_replaying(&self) -> bool {
        self.recorder.as_ref().is_some_and(|r| {
            r.failed.is_none() && r.writer.as_ref().is_none_or(|w| w.stopped().is_none())
        })
    }

    /// Whether a recording waits for its first tick.
    pub(crate) fn replay_is_new(&self) -> bool {
        self.recorder.as_ref().is_some_and(|r| r.pending.is_some())
    }

    /// The recording's state; `None` when none was started.
    pub fn replay_status(&self) -> Option<ReplayStatus> {
        let r = self.recorder.as_ref()?;
        let error = r.failed.clone().or_else(|| {
            r.writer
                .as_ref()
                .and_then(|w| w.stopped().map(str::to_string))
        });
        Some(ReplayStatus {
            recording: error.is_none(),
            error,
            dropped_messages: r.dropped,
            pending: r.writer.as_ref().map_or(0, ChunkWriter::pending),
            waits: r.writer.as_ref().map_or(0, ChunkWriter::waits),
            unmapped_refs: r.unmapped,
            headroom_s: r
                .writer
                .as_ref()
                .map(ChunkWriter::headroom_s)
                .or(r.pending.as_ref().map(|p| p.3))
                .unwrap_or(0),
            headroom_ms: r.writer.as_ref().and_then(ChunkWriter::headroom_ms),
            pool_buffers: r.writer.as_ref().map_or(0, ChunkWriter::pool_buffers),
            pool_high_water: r.writer.as_ref().map_or(0, ChunkWriter::pool_high_water),
            pool_bytes: r.writer.as_ref().map_or(0, ChunkWriter::pool_capacity),
            keyframe_sources: r.ext_status.clone(),
        })
    }

    /// Ends the recording: closes the last chunk, writes the index and waits for the writer
    /// thread. `None` when none was started. `Err` (`ReplayIo`) when the recording stopped early
    /// or the writer failed; the file then holds the chunks written before that and no index,
    /// and still opens.
    pub fn finish_replay(&mut self) -> Option<Result<ReplayManifest, ReplicationError>> {
        self.finish_replay_within(None)
    }

    /// [`Self::finish_replay`], waiting at most `limit` for the writer thread, which is then
    /// left to end on its own and reported as `Err` (REPL-30). A server dropped with a
    /// recording running finishes it this way, within [`REPLAY_SHUTDOWN_WAIT`].
    pub fn finish_replay_within(
        &mut self,
        limit: Option<std::time::Duration>,
    ) -> Option<Result<ReplayManifest, ReplicationError>> {
        let mut r = self.recorder.take()?;
        if let Some(why) = r.failed.take() {
            return Some(Err(ReplicationError::ReplayIo(why)));
        }
        Some(match r.writer.take() {
            Some(w) => w.finish_within(limit),
            // No tick was sent: the header alone.
            None => match r.pending.take() {
                Some((mut header, sink, wait, headroom_s)) => {
                    header.tick_rate = self.tick_rate;
                    if header.chunk_ticks == 0 {
                        header.chunk_ticks =
                            u32::from(self.tick_rate) * crate::replay::KEYFRAME_SECONDS;
                    }
                    ChunkWriter::start(&header, sink, wait, headroom_s)
                        .and_then(|w| w.finish_within(limit))
                }
                None => Err(ReplicationError::ReplayIo("nothing was recorded".into())),
            },
        })
    }

    /// Records `tick`, when a recording runs. Called by `send` after the gather and before the
    /// multicast queue is flushed.
    pub(super) fn record_tick(&mut self, world: &World, tick: u64) {
        if self.recorder.as_ref().is_some_and(|r| r.held) {
            return;
        }
        if let Some(mut r) = self.recorder.take() {
            r.tick(self, world, tick);
            self.recorder = Some(r);
        }
    }

    /// For benchmarks: with `hold` set, `send` leaves the tick to [`Self::bench_record_tick`],
    /// so the recorder's cost can be timed alone.
    #[doc(hidden)]
    pub fn bench_hold_replay(&mut self, hold: bool) {
        if let Some(r) = &mut self.recorder {
            r.held = hold;
        }
    }

    /// For benchmarks: records the tick the last `send` gathered, once, after that `send`. Any
    /// multicast of the tick is not recorded: `send` has flushed them.
    #[doc(hidden)]
    pub fn bench_record_tick(&mut self, world: &World) {
        if let (Some(tick), Some(mut r)) = (self.last_sent, self.recorder.take()) {
            r.tick(self, world, tick);
            self.recorder = Some(r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_shutdown_hook_waits_at_least_the_floor_and_at_most_the_limit() {
        // Earlier hooks used up the kernel's limit: the writer still gets the floor.
        assert_eq!(replay_shutdown_wait(Duration::ZERO), REPLAY_SHUTDOWN_FLOOR);
        assert_eq!(
            replay_shutdown_wait(Duration::from_millis(10)),
            REPLAY_SHUTDOWN_FLOOR
        );
        assert_eq!(
            replay_shutdown_wait(Duration::from_millis(700)),
            Duration::from_millis(700)
        );
        assert_eq!(
            replay_shutdown_wait(Duration::from_secs(5)),
            REPLAY_SHUTDOWN_WAIT
        );
        assert!(REPLAY_SHUTDOWN_FLOOR < REPLAY_SHUTDOWN_WAIT);
    }

    /// REPL-38 (T6): an index is reused at its next generation, lowest first and only from the
    /// next send; one that reaches the last generation is retired, so no id is issued twice.
    #[test]
    fn an_index_is_retired_at_its_last_generation_and_no_id_is_issued_twice() {
        let mut ids = LocalIds::default();
        let a = ids.give().unwrap();
        let b = ids.give().unwrap();
        assert_eq!(
            (a, b),
            (NetEntity::new(0, 0).unwrap(), NetEntity::new(1, 0).unwrap())
        );
        ids.end(b);
        ids.end(a);
        // Not free until the next send.
        assert_eq!(ids.give().unwrap(), NetEntity::new(2, 0).unwrap());
        ids.next_send();
        assert_eq!(ids.give().unwrap(), NetEntity::new(0, 1).unwrap());
        assert_eq!(ids.give().unwrap(), NetEntity::new(1, 1).unwrap());

        // One index through every generation.
        let mut ids = LocalIds::default();
        let mut seen = std::collections::BTreeSet::new();
        let mut id = ids.give().unwrap();
        loop {
            assert!(seen.insert(id), "{id:?} was issued twice");
            ids.end(id);
            ids.next_send();
            id = ids.give().unwrap();
            if id.index() != 0 {
                break;
            }
        }
        assert_eq!(seen.len(), 1 << NetEntity::GENERATION_BITS);
        assert_eq!(id, NetEntity::new(1, 0).unwrap(), "index 0 was not retired");
        assert!(seen.iter().all(|n| n.index() == 0));
    }
}
