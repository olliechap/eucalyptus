//! Replication's wire format, version 8 (REPL-04; REPL-08 adds ownership, REPL-05 RPCs, REPL-10
//! the join's `SpawnBatch`, REPL-25 the full body's exact flag, NETC-59 the `Hello`'s settings).
//!
//! Every message starts with a `u8` kind, then the tick. Fields use `BitWriter`; the writer pads
//! to a byte with zeros, and a reader refuses more than 7 trailing bits or any set padding bit.
//! `NetEntity` is 32 bits except in a `SnapshotMsg`, `ComponentNetId` a varuint below the
//! registry's count, ticks `u64`. Kinds are append-only: kind 1 (version 1's `SnapshotChunk`) is
//! retired and never reused, and kinds 10 to 255 are reserved.
//!
//! ```text
//! events (Reliable ordered):
//!   Hello      { kind 0, version u16 = 8, schema_hash u64, class_table_hash u64, tick_rate u16,
//!                server_tick u64, ring_ticks u16 (0 from a client),           // 31 bytes so far
//!                settings: count u8, [ name: len u8 + bytes, value: len u8 + bytes ] }
//!                                                          // by name; see `AgreedSettings`
//!   Spawn      { kind 2, tick u64, NetEntity, NetClass u16, template: bool [+ AssetId u128],
//!                owned: bool, components: count varuint, [ ComponentNetId, encode(T) ] }
//!                                                          // full, filtered; owned: by this client
//!   Despawn    { kind 3, tick u64, NetEntity }
//!   EventState { kind 4, tick u64, NetEntity, ComponentNetId, present: bool [+ encode(T)] }
//!   Ownership  { kind 7, tick u64, NetEntity, owned: bool, at_tick u64 }  // server to client;
//!                at_tick >= tick, the tick the change takes effect; newest by tick wins
//! events (reliable RPCs) and rpc_unreliable (unreliable RPCs), both ways:
//!   Rpc        { kind 8, tick u64, rpc id u16, [about NetEntity 32: Multicast only],
//!                payload: the RPC's NetCodec bits }       // payload at most 1,024 bytes padded
//!                tick: the server's tick from the server; the newest server tick heard from a
//!                client. A client may send only kind 0 and kind 8 on `events`; the server
//!                disconnects one that sends a server kind (2, 3, 4, 7).
//! blob (Reliable unordered), server to client only:
//!   SpawnBatch { kind 9, tick u64, seq u32, remaining u32, count u16,
//!                [ len: varuint (bits of the entry that follows), entry ] }
//!                entry: a `Spawn` from its NetEntity on, written by the same function. seq
//!                counts the connection's batches from 0; remaining is how many entities are
//!                still to come after this batch, and the join's last batch has 0. A join in
//!                progress (REPL-10): the entities relevant at the client's first send, never
//!                before the server's `Hello` is acked. An entity counts as spawned on the
//!                server when its batch is acked, so nothing about it is sent before the client
//!                holds it. No other kind goes on `blob`, and a client sends nothing on it.
//! snapshot (Unreliable), server to client:
//!   SnapshotMsg { kind 5, tick u64,
//!     owner_slot: len varuint (0..=64), bytes,          // netcode's, opaque (REPL-08)
//!     groups: count varuint,                            // offsets strictly decreasing
//!       [ baseline: varuint (0 = full state, else T − b in 1..ring_ticks),
//!         entities: count varuint,
//!           [ index: varuint (first: the index; then index − previous − 1),
//!             generation: 10 bits,
//!             len: varuint (bits of the body that follows),
//!             body ] ],
//!     despawn_hints: count varuint (0 until REPL-06), [ NetEntity 32 bits ] }
//!   full body:  exact bool, count varuint, [ id-gap varuint (first: the id; then
//!               id − previous − 1), encode(T) ]
//!               exact (REPL-25): `owner_exact` components are `encode_exact(T)`; only ever
//!               set for the entity's owner; a delta is in its baseline's codec
//!   delta body: changed mask (1 bit per component present in the baseline state, id order),
//!               for each set bit: present bool [ encode_delta(T, base) ],
//!               additions bool [ count varuint, [ id-gap varuint, encode(T) ] ]
//!               (`encode_delta_exact` and `encode_exact` for `owner_exact` components when the
//!               baseline is exact)
//! snapshot (Unreliable), client to server:
//!   SnapshotNack { kind 6, tick u64, entities: count varuint (1..=64),
//!                  [ NetEntity 32, increasing ] }
//! ```
//!
//! A full-state entity is authoritative about absence for its snapshot-stream components. A
//! delta reconstructs the whole state: the base, then changes, removals and additions. A
//! NetEntity appears at most once per message.

use euc_asset_db::AssetId;
use euc_transport::{BitError, BitReader, BitWriter};

use crate::agreed::{self, AgreedSetting};
use crate::{ComponentNetId, NetClass, NetEntity, ReplicationError};

/// Replication's wire version, sent first in `Hello` and compared for equality. There is no
/// negotiation, as in transport's MNP: any change to replication's wire format bumps it.
pub const WIRE_VERSION: u16 = 8;

/// Dynamic `NetEntity` indices stay below this; REPL-18's stable ids for level-placed entities
/// sit at or above it. A REPL-03 client refuses a `Spawn` at or above it.
pub(crate) const DYNAMIC_INDEX_LIMIT: u32 = 1 << 21;

pub(crate) const KIND_HELLO: u8 = 0;
/// Version 1's `SnapshotChunk`: retired, never reused, refused.
pub(crate) const KIND_RETIRED_CHUNK: u8 = 1;
pub(crate) const KIND_SPAWN: u8 = 2;
pub(crate) const KIND_DESPAWN: u8 = 3;
pub(crate) const KIND_EVENT_STATE: u8 = 4;
pub(crate) const KIND_SNAPSHOT: u8 = 5;
pub(crate) const KIND_NACK: u8 = 6;
pub(crate) const KIND_OWNERSHIP: u8 = 7;
pub(crate) const KIND_RPC: u8 = 8;
pub(crate) const KIND_SPAWN_BATCH: u8 = 9;

/// Bits before a `Spawn`'s body (its kind and tick): whole bytes, so a batch entry is a `Spawn`
/// message from this point on.
pub(crate) const SPAWN_HEAD_BITS: u64 = 8 + 64;
/// Bits of a `SpawnBatch` before its entries: kind, tick, seq, remaining and count.
pub(crate) const BATCH_HEAD_BITS: u64 = 8 + 64 + 32 + 32 + 16;
/// The fewest bits a batch entry can take: its length, then NetEntity, class, the template and
/// owned flags and an empty component list.
pub(crate) const MIN_BATCH_ENTRY_BITS: u64 = 8 + 32 + 16 + 1 + 1 + 8;

/// Bits of an `Rpc` header: kind, tick and id, then a multicast's entity. Both are whole bytes.
pub(crate) const RPC_HEADER_BITS: u64 = 8 + 64 + 16;
pub(crate) const RPC_ABOUT_BITS: u64 = 32;
// `rpc_set_about` and the replay recorder's argument mapping (REPL-38) address the subject and
// the arguments by byte.
const _: () = assert!(RPC_HEADER_BITS.is_multiple_of(8) && RPC_ABOUT_BITS.is_multiple_of(8));

/// `Hello`'s length since version 2, before the settings of version 8.
pub(crate) const HELLO_BYTES: usize = 31;
/// The server `ring_ticks` a client accepts.
pub(crate) const RING_TICKS: std::ops::RangeInclusive<u16> = 32..=512;
/// The most owner-slot bytes a `SnapshotMsg` carries.
pub(crate) const MAX_OWNER_SLOT: usize = 64;
/// The most entities one `SnapshotNack` names, and a server honours per client per tick.
pub(crate) const MAX_NACK: usize = 64;

/// The fewest bits one listed component can take: a one-group id.
const MIN_COMPONENT_BITS: u64 = 8;
/// The fewest bits a group can take: its baseline and count.
const MIN_GROUP_BITS: u64 = 16;
/// The fewest bits an entity in a `SnapshotMsg` can take: index, generation and length.
const MIN_SNAPSHOT_ENTITY_BITS: u64 = 8 + 10 + 8;
/// Bits a `SnapshotMsg` takes besides its groups, at most, with an empty owner slot and no
/// despawn hints: kind, tick, slot length, group count (up to 127 groups), hint count.
pub(crate) const SNAPSHOT_FIXED_BITS: u64 = 8 + 64 + 8 + 8 + 8;

pub(crate) fn protocol(detail: &'static str) -> ReplicationError {
    ReplicationError::Protocol { detail }
}

/// One component's encoded value: its bits, padded to bytes with zeros. `NetCodec` encodings
/// decode sequentially, so they are prefix-free and equal bytes mean equal values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Enc {
    pub bits: u32,
    pub bytes: Vec<u8>,
}

impl Enc {
    /// Encodes with `write` into a buffer of `max_bits`.
    pub fn new(
        max_bits: u32,
        write: impl FnOnce(&mut BitWriter<'_>) -> Result<bool, ReplicationError>,
    ) -> Result<Option<Enc>, ReplicationError> {
        let mut buf = vec![0u8; (max_bits as usize).div_ceil(8) + 1];
        let mut w = BitWriter::new(&mut buf);
        if !write(&mut w)? {
            return Ok(None);
        }
        let bits = u32::try_from(w.bits_written()).unwrap_or(u32::MAX);
        let used = w.finish();
        buf.truncate(used);
        Ok(Some(Enc { bits, bytes: buf }))
    }

    /// Copies the bits into `w`.
    pub fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        let mut r = BitReader::new(&self.bytes);
        let mut left = self.bits;
        while left > 0 {
            let n = left.min(32);
            w.write_bits(r.read_bits(n)?, n)?;
            left -= n;
        }
        Ok(())
    }
}

/// Bits `write_varuint(v)` takes.
pub(crate) fn varuint_bits(v: u64) -> u64 {
    let significant = 64 - u64::from(v.leading_zeros());
    8 * significant.div_ceil(7).max(1)
}

/// Bits one listed component takes: its id and value.
pub(crate) fn component_bits(id: ComponentNetId, enc: &Enc) -> u64 {
    varuint_bits(u64::from(id.index())) + u64::from(enc.bits)
}

/// Bits one entity takes in a `SnapshotMsg` group, at most: its index (a varuint of up to 22
/// bits), generation, length and body.
pub(crate) fn snapshot_entity_bits(body: u64) -> u64 {
    32 + 10 + varuint_bits(body) + body
}

/// Bits a group header takes, at most.
pub(crate) fn group_bits(offset: u64) -> u64 {
    varuint_bits(offset) + 24
}

/// Copies `bits` bits of `bytes` into `w`.
/// Word-wise: whole 64-bit words, then the rest, masked to `bits` (REPL-21).
pub(crate) fn write_raw(w: &mut BitWriter<'_>, bytes: &[u8], bits: u32) -> Result<(), BitError> {
    let len = (bits as usize).div_ceil(8);
    let Some(bytes) = bytes.get(..len) else {
        return Err(BitError::Overrun);
    };
    let (words, rest) = bytes.as_chunks::<8>();
    let mut left = bits;
    for word in words {
        let n = left.min(64);
        let v = u64::from_le_bytes(*word);
        w.write_bits(if n == 64 { v } else { v & ((1 << n) - 1) }, n)?;
        left -= n;
    }
    if left > 0 {
        let mut tail = [0u8; 8];
        tail[..rest.len()].copy_from_slice(rest);
        w.write_bits(u64::from_le_bytes(tail) & ((1 << left) - 1), left)?;
    }
    Ok(())
}

/// Bits of a message of `total` bytes consumed so far.
pub(crate) fn position(r: &BitReader<'_>, total: usize) -> u64 {
    total as u64 * 8 - r.bits_remaining()
}

/// Skips `bits` bits.
pub(crate) fn skip_bits(r: &mut BitReader<'_>, bits: u64) -> Result<(), BitError> {
    if bits > r.bits_remaining() {
        return Err(BitError::Overrun);
    }
    let mut left = bits;
    while left > 0 {
        let n = left.min(64) as u32;
        r.read_bits(n)?;
        left -= u64::from(n);
    }
    Ok(())
}

/// One entity of a `SnapshotMsg`, as [`read_snapshot`] hands it over.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SnapshotEntity {
    /// 0 for full state, else the baseline's distance back.
    pub offset: u64,
    pub net: NetEntity,
    /// Bits of the body.
    pub len: u64,
}

/// Reads a `SnapshotMsg`'s structure and hands each entity's body to `body` with the message's
/// tick. `body` must consume exactly `len` bits (decoding the body, or skipping it with
/// [`skip_bits`]). Refuses an offset of `ring_ticks` or more or past the tick, groups out of
/// order, indices past 22 bits, a body that does not consume `len` bits, a `len` over the bits
/// left, an owner slot over 64 bytes, counts the bits left cannot hold and set padding. Duplicate
/// entities are the caller's to refuse. Returns the tick; the owner slot goes into `slot`
/// (cleared first).
pub(crate) fn read_snapshot(
    bytes: &[u8],
    ring_ticks: u16,
    slot_out: &mut Vec<u8>,
    mut body: impl FnMut(u64, SnapshotEntity, &mut BitReader<'_>) -> Result<(), ReplicationError>,
) -> Result<u64, ReplicationError> {
    let mut r = BitReader::new(bytes);
    match r.read_bits(8)? as u8 {
        KIND_SNAPSHOT => {}
        KIND_RETIRED_CHUNK => return Err(protocol("a retired `SnapshotChunk` (kind 1)")),
        _ => {
            return Err(protocol(
                "a message on `snapshot` that is not a `SnapshotMsg`",
            ))
        }
    }
    let tick = r.read_bits(64)?;
    let slot = r.read_varuint()?;
    if slot > MAX_OWNER_SLOT as u64 || slot * 8 > r.bits_remaining() {
        return Err(protocol("an owner slot over 64 bytes"));
    }
    slot_out.clear();
    for _ in 0..slot {
        slot_out.push(r.read_bits(8)? as u8);
    }
    let groups = read_count(&mut r, MIN_GROUP_BITS, usize::MAX)?;
    let mut prev_offset: Option<u64> = None;
    for _ in 0..groups {
        let offset = r.read_varuint()?;
        if offset != 0 && (offset >= u64::from(ring_ticks) || offset > tick) {
            return Err(protocol("a baseline outside the ring"));
        }
        if prev_offset.is_some_and(|p| offset >= p) {
            return Err(protocol("groups out of order"));
        }
        prev_offset = Some(offset);
        let n = read_count(&mut r, MIN_SNAPSHOT_ENTITY_BITS, usize::MAX)?;
        let mut prev_index: Option<u64> = None;
        for _ in 0..n {
            let step = r.read_varuint()?;
            let index = match prev_index {
                None => Some(step),
                Some(p) => p.checked_add(step).and_then(|i| i.checked_add(1)),
            };
            let Some(index) = index.filter(|i| i >> NetEntity::INDEX_BITS == 0) else {
                return Err(protocol("an entity index past 22 bits"));
            };
            let generation = r.read_bits(NetEntity::GENERATION_BITS)? as u16;
            let net = NetEntity::new(index as u32, generation)
                .ok_or(protocol("an entity index past 22 bits"))?;
            prev_index = Some(index);
            let len = r.read_varuint()?;
            if len > r.bits_remaining() {
                return Err(protocol("a body longer than the message"));
            }
            let before = position(&r, bytes.len());
            body(tick, SnapshotEntity { offset, net, len }, &mut r)?;
            if position(&r, bytes.len()) - before != len {
                return Err(protocol("a body that does not fill its length"));
            }
        }
    }
    let hints = read_count(&mut r, 32, usize::MAX)?;
    skip_bits(&mut r, hints as u64 * 32)?;
    check_padding(&mut r)?;
    Ok(tick)
}

/// `SnapshotNack`: `entities` increasing, 1 to 64 of them.
pub(crate) fn nack(tick: u64, entities: &[NetEntity]) -> Result<Vec<u8>, BitError> {
    message(8 + 64 + 8 + 32 * entities.len() as u64, |w| {
        w.write_bits(u64::from(KIND_NACK), 8)?;
        w.write_bits(tick, 64)?;
        w.write_varuint(entities.len() as u64)?;
        for net in entities {
            w.write_bits(u64::from(net.to_bits()), 32)?;
        }
        Ok(())
    })
}

/// Reads a `SnapshotNack` into `out` (cleared first): 1 to 64 entities, strictly increasing.
pub(crate) fn read_nack(bytes: &[u8], out: &mut Vec<NetEntity>) -> Result<u64, ReplicationError> {
    out.clear();
    let mut r = BitReader::new(bytes);
    if r.read_bits(8)? as u8 != KIND_NACK {
        return Err(protocol(
            "a client message on `snapshot` that is not a `SnapshotNack`",
        ));
    }
    let tick = r.read_bits(64)?;
    let n = read_count(&mut r, 32, MAX_NACK)?;
    if n == 0 {
        return Err(protocol("an empty `SnapshotNack`"));
    }
    let mut prev = None;
    for _ in 0..n {
        let net = read_net_entity(&mut r, prev)?;
        out.push(net);
        prev = Some(net);
    }
    check_padding(&mut r)?;
    Ok(tick)
}

/// Writes a message of at most `bits` bits with `write`; returns its bytes.
pub(crate) fn message(
    bits: u64,
    write: impl FnOnce(&mut BitWriter<'_>) -> Result<(), BitError>,
) -> Result<Vec<u8>, BitError> {
    let mut buf = vec![0u8; usize::try_from(bits.div_ceil(8)).unwrap_or(usize::MAX) + 8];
    let mut w = BitWriter::new(&mut buf);
    write(&mut w)?;
    let used = w.finish();
    buf.truncate(used);
    Ok(buf)
}

pub(crate) fn write_components(
    w: &mut BitWriter<'_>,
    components: &[(ComponentNetId, &Enc)],
) -> Result<(), BitError> {
    w.write_varuint(components.len() as u64)?;
    for (id, enc) in components {
        w.write_varuint(u64::from(id.index()))?;
        enc.write(w)?;
    }
    Ok(())
}

/// Bits a `Spawn` takes.
pub(crate) fn spawn_bits(template: Option<AssetId>, components: &[(ComponentNetId, &Enc)]) -> u64 {
    let template = if template.is_some() { 1 + 128 } else { 1 };
    let body: u64 = components
        .iter()
        .map(|(id, e)| component_bits(*id, e))
        .sum();
    SPAWN_HEAD_BITS + 32 + 16 + template + 1 + varuint_bits(components.len() as u64) + body
}

/// A `Spawn` from its NetEntity on: what a `Spawn` message and a `SpawnBatch` entry both carry.
/// REPL-19's change to a `Spawn` changes both here.
fn write_spawn_body(
    w: &mut BitWriter<'_>,
    net: NetEntity,
    class: NetClass,
    template: Option<AssetId>,
    owned: bool,
    components: &[(ComponentNetId, &Enc)],
) -> Result<(), BitError> {
    w.write_bits(u64::from(net.to_bits()), 32)?;
    w.write_bits(u64::from(class.index()), 16)?;
    w.write_bool(template.is_some())?;
    if let Some(AssetId(id)) = template {
        w.write_bits(id as u64, 64)?;
        w.write_bits((id >> 64) as u64, 64)?;
    }
    w.write_bool(owned)?;
    write_components(w, components)
}

pub(crate) fn spawn(
    tick: u64,
    net: NetEntity,
    class: NetClass,
    template: Option<AssetId>,
    owned: bool,
    components: &[(ComponentNetId, &Enc)],
) -> Result<Vec<u8>, BitError> {
    message(spawn_bits(template, components), |w| {
        w.write_bits(u64::from(KIND_SPAWN), 8)?;
        w.write_bits(tick, 64)?;
        write_spawn_body(w, net, class, template, owned, components)
    })
}

/// Bits a batch entry takes for a `Spawn` body of `body` bits: its length, then the body.
pub(crate) fn batch_entry_bits(body: u64) -> u64 {
    varuint_bits(body) + body
}

/// Writes a `SpawnBatch`'s head.
pub(crate) fn write_batch_head(
    w: &mut BitWriter<'_>,
    tick: u64,
    seq: u32,
    remaining: u32,
    count: u16,
) -> Result<(), BitError> {
    w.write_bits(u64::from(KIND_SPAWN_BATCH), 8)?;
    w.write_bits(tick, 64)?;
    w.write_bits(u64::from(seq), 32)?;
    w.write_bits(u64::from(remaining), 32)?;
    w.write_bits(u64::from(count), 16)
}

/// Writes one batch entry from an encoded `Spawn` message (`spawn`, of `body` bits after its
/// kind and tick): the body is the message's own bytes, so the two cannot differ.
pub(crate) fn write_batch_entry(
    w: &mut BitWriter<'_>,
    spawn: &[u8],
    body: u32,
) -> Result<(), BitError> {
    let from = (SPAWN_HEAD_BITS / 8) as usize;
    let Some(bytes) = spawn.get(from..) else {
        return Err(BitError::Overrun);
    };
    w.write_varuint(u64::from(body))?;
    write_raw(w, bytes, body)
}

/// A `SpawnBatch`'s head, after its kind: tick, seq, remaining and count. The count is refused
/// when the bits left cannot hold it, so nothing is sized from it.
pub(crate) fn read_batch_head(
    r: &mut BitReader<'_>,
) -> Result<(u64, u32, u32, u16), ReplicationError> {
    let tick = r.read_bits(64)?;
    let seq = r.read_bits(32)? as u32;
    let remaining = r.read_bits(32)? as u32;
    let count = r.read_bits(16)?;
    if count > r.bits_remaining() / MIN_BATCH_ENTRY_BITS {
        return Err(protocol("a count larger than the message can hold"));
    }
    Ok((tick, seq, remaining, count as u16))
}

/// `Ownership`: `owned` from `at_tick` (at or after `tick`).
pub(crate) fn ownership(
    tick: u64,
    net: NetEntity,
    owned: bool,
    at_tick: u64,
) -> Result<Vec<u8>, BitError> {
    message(8 + 64 + 32 + 1 + 64, |w| {
        w.write_bits(u64::from(KIND_OWNERSHIP), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)?;
        w.write_bool(owned)?;
        w.write_bits(at_tick, 64)
    })
}

pub(crate) fn despawn(tick: u64, net: NetEntity) -> Result<Vec<u8>, BitError> {
    message(8 + 64 + 32, |w| {
        w.write_bits(u64::from(KIND_DESPAWN), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)
    })
}

/// Bits an `EventState` takes.
pub(crate) fn event_state_bits(id: ComponentNetId, value: Option<&Enc>) -> u64 {
    8 + 64 + 32 + varuint_bits(u64::from(id.index())) + 1 + value.map_or(0, |e| u64::from(e.bits))
}

pub(crate) fn event_state(
    tick: u64,
    net: NetEntity,
    id: ComponentNetId,
    value: Option<&Enc>,
) -> Result<Vec<u8>, BitError> {
    message(event_state_bits(id, value), |w| {
        w.write_bits(u64::from(KIND_EVENT_STATE), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)?;
        w.write_varuint(u64::from(id.index()))?;
        w.write_bool(value.is_some())?;
        match value {
            Some(enc) => enc.write(w),
            None => Ok(()),
        }
    })
}

/// Renames the entity an `Rpc` message from [`rpc`] is about, in place: its 32 bits after the
/// kind, tick and id, byte-aligned (bits are packed least significant first). `false` when the
/// message is too short to hold one (REPL-38's recorder ids).
pub(crate) fn rpc_set_about(bytes: &mut [u8], net: NetEntity) -> bool {
    const AT: usize = (RPC_HEADER_BITS / 8) as usize;
    match bytes.get_mut(AT..AT + 4) {
        Some(b) => {
            b.copy_from_slice(&net.to_bits().to_le_bytes());
            true
        }
        None => false,
    }
}

/// An `Rpc` message: the header, then the payload `write` writes. `Ok(None)` when the payload
/// takes more than [`crate::MAX_RPC_BYTES`].
pub(crate) fn rpc(
    tick: u64,
    id: u16,
    about: Option<NetEntity>,
    write: impl FnOnce(&mut BitWriter<'_>) -> Result<(), BitError>,
) -> Result<Option<Vec<u8>>, BitError> {
    let header = RPC_HEADER_BITS + if about.is_some() { RPC_ABOUT_BITS } else { 0 };
    let limit = crate::MAX_RPC_BYTES as u64 * 8;
    // Slack past the limit: the writer flushes whole words, and the bit count below decides.
    let mut buf = vec![0u8; (header / 8) as usize + crate::MAX_RPC_BYTES + 8];
    let mut w = BitWriter::new(&mut buf);
    w.write_bits(u64::from(KIND_RPC), 8)?;
    w.write_bits(tick, 64)?;
    w.write_bits(u64::from(id), 16)?;
    if let Some(net) = about {
        w.write_bits(u64::from(net.to_bits()), 32)?;
    }
    match write(&mut w) {
        Ok(()) => {}
        Err(BitError::Overrun) => return Ok(None),
        Err(e) => return Err(e),
    }
    if w.bits_written() - header > limit {
        return Ok(None);
    }
    let used = w.finish();
    // Copied at its exact length, so a queued message does not keep the encode buffer's
    // capacity (about 1 KB each, up to `MAX_QUEUED_RPCS` per client).
    Ok(Some(buf[..used].to_vec()))
}

/// An `Rpc` header's tick and id, after its kind.
pub(crate) fn read_rpc_header(r: &mut BitReader<'_>) -> Result<(u64, u16), BitError> {
    if r.read_bits(8)? as u8 != KIND_RPC {
        return Err(BitError::Overrun);
    }
    let tick = r.read_bits(64)?;
    let id = r.read_bits(16)? as u16;
    Ok((tick, id))
}

/// The version a `Hello` carries for `version`: itself, except under REPL-10's pin proof
/// (`faults::burst_join`), where this build's version goes as 4.
fn hello_version(version: u16) -> u16 {
    #[cfg(feature = "test-faults")]
    if version == WIRE_VERSION && crate::faults::burst_join() {
        return 4;
    }
    version
}

/// The handshake message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hello {
    pub version: u16,
    pub schema_hash: u64,
    pub class_table_hash: u64,
    pub tick_rate: u16,
    pub server_tick: u64,
    /// The server's `repl.ring_ticks`; 0 from a client.
    pub ring_ticks: u16,
    /// What both ends must have the same, by name; none from a replay's header.
    pub settings: Vec<AgreedSetting>,
}

impl Hello {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HELLO_BYTES);
        out.push(KIND_HELLO);
        out.extend_from_slice(&hello_version(self.version).to_le_bytes());
        out.extend_from_slice(&self.schema_hash.to_le_bytes());
        out.extend_from_slice(&self.class_table_hash.to_le_bytes());
        out.extend_from_slice(&self.tick_rate.to_le_bytes());
        out.extend_from_slice(&self.server_tick.to_le_bytes());
        out.extend_from_slice(&self.ring_ticks.to_le_bytes());
        agreed::encode(&self.settings, &mut out);
        out
    }

    /// Checks, in order: kind 0; the version (its position never changes, so a later version's
    /// `Hello` is refused as `ProtocolVersion`, not as a length error); the length up to
    /// the settings; the settings.
    pub fn decode(bytes: &[u8]) -> Result<Hello, ReplicationError> {
        if bytes.first() != Some(&KIND_HELLO) {
            return Err(protocol("the first `events` message is not a `Hello`"));
        }
        let u16_at = |at: usize| {
            bytes
                .get(at..at + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
        };
        let u64_at = |at: usize| {
            bytes
                .get(at..at + 8)
                .and_then(|b| b.try_into().ok())
                .map(u64::from_le_bytes)
        };
        let version = u16_at(1).ok_or(protocol("a `Hello` shorter than its version"))?;
        if version != hello_version(WIRE_VERSION) {
            return Err(ReplicationError::ProtocolVersion {
                local: hello_version(WIRE_VERSION),
                remote: version,
            });
        }
        let (_, settings) = bytes
            .split_at_checked(HELLO_BYTES)
            .ok_or(protocol("a `Hello` of the wrong length"))?;
        let missing = || protocol("a `Hello` of the wrong length");
        Ok(Hello {
            version,
            schema_hash: u64_at(3).ok_or_else(missing)?,
            class_table_hash: u64_at(11).ok_or_else(missing)?,
            tick_rate: u16_at(19).ok_or_else(missing)?,
            server_tick: u64_at(21).ok_or_else(missing)?,
            ring_ticks: u16_at(29).ok_or_else(missing)?,
            settings: agreed::decode(settings)?,
        })
    }
}

/// Refuses more than 7 trailing bits, or a set padding bit.
pub(crate) fn check_padding(r: &mut BitReader<'_>) -> Result<(), ReplicationError> {
    let left = r.bits_remaining();
    if left >= 8 {
        return Err(protocol("bytes after the end of a message"));
    }
    if left > 0 && r.read_bits(left as u32)? != 0 {
        return Err(protocol("a set padding bit"));
    }
    Ok(())
}

/// Reads an entity or component count, refusing one the bits left could not hold.
pub(crate) fn read_count(
    r: &mut BitReader<'_>,
    min_bits_each: u64,
    most: usize,
) -> Result<usize, ReplicationError> {
    let n = r.read_varuint()?;
    if n > r.bits_remaining() / min_bits_each || n > most as u64 {
        return Err(protocol("a count larger than the message can hold"));
    }
    Ok(n as usize)
}

pub(crate) fn read_component_count(
    r: &mut BitReader<'_>,
    registered: usize,
) -> Result<usize, ReplicationError> {
    read_count(r, MIN_COMPONENT_BITS, registered)
}

/// A component id below `registered`, and above `prev` when there is one.
pub(crate) fn read_component_id(
    r: &mut BitReader<'_>,
    registered: usize,
    prev: Option<ComponentNetId>,
) -> Result<ComponentNetId, ReplicationError> {
    let id = r.read_varuint()?;
    if id >= registered as u64 {
        return Err(protocol("an unknown component id"));
    }
    let id = ComponentNetId::new(id as u16);
    if prev.is_some_and(|p| p >= id) {
        return Err(protocol("component ids out of order"));
    }
    Ok(id)
}

pub(crate) fn read_net_entity(
    r: &mut BitReader<'_>,
    prev: Option<NetEntity>,
) -> Result<NetEntity, ReplicationError> {
    let net = NetEntity::from_bits(r.read_bits(32)? as u32);
    if prev.is_some_and(|p| p >= net) {
        return Err(protocol("entities out of order"));
    }
    Ok(net)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REPL-38: renaming an `Rpc` message's entity in place writes what encoding it with the
    /// new entity writes.
    #[test]
    fn an_rpc_renamed_in_place_is_the_rpc_about_the_new_entity() {
        let body = |w: &mut BitWriter<'_>| w.write_bits(0x2a5, 11);
        let a = NetEntity::new(7, 3).unwrap();
        let b = NetEntity::new(70_001, 9).unwrap();
        let mut renamed = rpc(1234, 5, Some(a), body).unwrap().unwrap();
        assert!(rpc_set_about(&mut renamed, b));
        assert_eq!(renamed, rpc(1234, 5, Some(b), body).unwrap().unwrap());
        assert!(!rpc_set_about(&mut [0u8; 12], b));
    }

    /// The word-wise copy writes what a 32-bit-at-a-time copy writes, at every alignment, and
    /// refuses bytes shorter than `bits`.
    #[test]
    fn write_raw_matches_a_bitwise_copy() {
        let src: Vec<u8> = (0..40u32).map(|i| (i * 37 + 11) as u8).collect();
        for lead in 0..9u32 {
            for bits in [0u32, 1, 7, 8, 31, 32, 33, 63, 64, 65, 127, 128, 200, 320] {
                let mut a = vec![0u8; 64];
                let mut b = vec![0u8; 64];
                let mut wa = BitWriter::new(&mut a);
                let mut wb = BitWriter::new(&mut b);
                wa.write_bits(0, lead).unwrap();
                wb.write_bits(0, lead).unwrap();
                write_raw(&mut wa, &src, bits).unwrap();
                let mut r = BitReader::new(&src);
                let mut left = bits;
                while left > 0 {
                    let n = left.min(32);
                    wb.write_bits(r.read_bits(n).unwrap(), n).unwrap();
                    left -= n;
                }
                assert_eq!(wa.finish(), wb.finish());
                assert_eq!(a, b, "lead {lead}, bits {bits}");
            }
        }
        let mut buf = vec![0u8; 16];
        let mut w = BitWriter::new(&mut buf);
        assert_eq!(write_raw(&mut w, &[0xff], 9), Err(BitError::Overrun));
    }

    #[test]
    fn varuint_bits_match_the_writer() {
        for v in [
            0u64,
            1,
            127,
            128,
            16_383,
            16_384,
            u64::from(u32::MAX),
            u64::MAX,
        ] {
            let mut buf = [0u8; 16];
            let mut w = BitWriter::new(&mut buf);
            w.write_varuint(v).unwrap();
            assert_eq!(w.bits_written(), varuint_bits(v), "{v}");
        }
    }

    #[test]
    fn hello_round_trips_and_checks_in_order() {
        let hello = Hello {
            version: WIRE_VERSION,
            schema_hash: 0x0102_0304_0506_0708,
            class_table_hash: 9,
            tick_rate: 60,
            server_tick: 77,
            ring_ticks: 128,
            settings: vec![AgreedSetting {
                name: "a".into(),
                value: "1".into(),
            }],
        };
        let bytes = hello.encode();
        assert_eq!(bytes.len(), HELLO_BYTES + 5);
        assert_eq!(Hello::decode(&bytes).unwrap(), hello);
        // A version 3 `Hello` (the same length) and a version 9 one.
        let mut v3 = bytes.clone();
        v3[1] = 3;
        assert!(matches!(
            Hello::decode(&v3),
            Err(ReplicationError::ProtocolVersion {
                local: 8,
                remote: 3
            })
        ));
        let mut v9 = bytes.clone();
        v9[1] = 9;
        v9.push(0);
        assert!(matches!(
            Hello::decode(&v9),
            Err(ReplicationError::ProtocolVersion {
                local: 8,
                remote: 9
            })
        ));
        assert!(matches!(
            Hello::decode(&bytes[..20]),
            Err(ReplicationError::Protocol { .. })
        ));
        let mut wrong = bytes;
        wrong[0] = KIND_SPAWN;
        assert!(matches!(
            Hello::decode(&wrong),
            Err(ReplicationError::Protocol { .. })
        ));
    }
}
