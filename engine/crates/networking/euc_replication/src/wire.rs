//! Replication's wire format, version 1 (REPL-03): the full-state oracle's messages.
//!
//! Every message starts with a `u8` kind. Fields use `BitWriter`; the writer pads to a byte with
//! zeros, and a reader refuses more than 7 trailing bits or any set padding bit. `NetEntity` is
//! 32 bits, `ComponentNetId` a varuint below the registry's count, ticks `u64`. Lists are
//! strictly increasing by NetEntity, and within an entity by ComponentNetId. Kinds 5 to 255 are
//! reserved.
//!
//! ```text
//! snapshot (Sequenced):
//!   SnapshotChunk { kind = 1, tick u64,
//!                   entities: count varuint, [ NetEntity, components: count varuint,
//!                                              [ ComponentNetId, encode(T) ] ] }
//! events (Reliable ordered):
//!   Hello      { kind = 0, version u16, schema_hash u64, class_table_hash u64,
//!                tick_rate u16, server_tick u64 (0 from a client) }          // 29 bytes
//!   Spawn      { kind = 2, tick u64, NetEntity, NetClass u16, template: bool [+ AssetId u128],
//!                components: count varuint, [ ComponentNetId, encode(T) ] }  // full, filtered
//!   Despawn    { kind = 3, tick u64, NetEntity }
//!   EventState { kind = 4, tick u64, NetEntity, ComponentNetId, present: bool [+ encode(T)] }
//! ```

use euc_asset_db::AssetId;
use euc_transport::{BitError, BitReader, BitWriter};

use crate::{ComponentNetId, NetClass, NetEntity, ReplicationError};

/// Replication's wire version, sent first in `Hello` and compared for equality. There is no
/// negotiation, as in transport's MNP: any change to replication's wire format bumps it.
pub const WIRE_VERSION: u16 = 1;

/// Dynamic `NetEntity` indices stay below this; REPL-18's stable ids for level-placed entities
/// sit at or above it. A REPL-03 client refuses a `Spawn` at or above it.
pub(crate) const DYNAMIC_INDEX_LIMIT: u32 = 1 << 21;

pub(crate) const KIND_HELLO: u8 = 0;
pub(crate) const KIND_CHUNK: u8 = 1;
pub(crate) const KIND_SPAWN: u8 = 2;
pub(crate) const KIND_DESPAWN: u8 = 3;
pub(crate) const KIND_EVENT_STATE: u8 = 4;

/// `Hello`'s length in version 1.
pub(crate) const HELLO_BYTES: usize = 29;

/// Bits a chunk's header takes before its entity count.
const CHUNK_HEADER_BITS: u64 = 8 + 64;
/// The fewest bits one listed entity can take: its id and a one-group count.
const MIN_ENTITY_BITS: u64 = 32 + 8;
/// The fewest bits one listed component can take: a one-group id.
const MIN_COMPONENT_BITS: u64 = 8;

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

/// Bits one listed entity takes in a chunk.
pub(crate) fn entity_bits<'a>(components: impl Iterator<Item = (ComponentNetId, &'a Enc)>) -> u64 {
    let mut count = 0u64;
    let mut bits = 32;
    for (id, enc) in components {
        count += 1;
        bits += component_bits(id, enc);
    }
    bits + varuint_bits(count)
}

/// Bits a chunk takes around entities of `body` bits.
pub(crate) fn chunk_bits(entities: usize, body: u64) -> u64 {
    CHUNK_HEADER_BITS + varuint_bits(entities as u64) + body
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

/// `SnapshotChunk`.
pub(crate) fn chunk(
    tick: u64,
    entities: &[(NetEntity, Vec<(ComponentNetId, &Enc)>)],
    bits: u64,
) -> Result<Vec<u8>, BitError> {
    message(bits, |w| {
        w.write_bits(u64::from(KIND_CHUNK), 8)?;
        w.write_bits(tick, 64)?;
        w.write_varuint(entities.len() as u64)?;
        for (net, components) in entities {
            w.write_bits(u64::from(net.to_bits()), 32)?;
            write_components(w, components)?;
        }
        Ok(())
    })
}

/// Bits a `Spawn` takes.
pub(crate) fn spawn_bits(template: Option<AssetId>, components: &[(ComponentNetId, &Enc)]) -> u64 {
    let template = if template.is_some() { 1 + 128 } else { 1 };
    let body: u64 = components
        .iter()
        .map(|(id, e)| component_bits(*id, e))
        .sum();
    8 + 64 + 32 + 16 + template + varuint_bits(components.len() as u64) + body
}

pub(crate) fn spawn(
    tick: u64,
    net: NetEntity,
    class: NetClass,
    template: Option<AssetId>,
    components: &[(ComponentNetId, &Enc)],
) -> Result<Vec<u8>, BitError> {
    message(spawn_bits(template, components), |w| {
        w.write_bits(u64::from(KIND_SPAWN), 8)?;
        w.write_bits(tick, 64)?;
        w.write_bits(u64::from(net.to_bits()), 32)?;
        w.write_bits(u64::from(class.index()), 16)?;
        w.write_bool(template.is_some())?;
        if let Some(AssetId(id)) = template {
            w.write_bits(id as u64, 64)?;
            w.write_bits((id >> 64) as u64, 64)?;
        }
        write_components(w, components)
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

/// The handshake message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hello {
    pub version: u16,
    pub schema_hash: u64,
    pub class_table_hash: u64,
    pub tick_rate: u16,
    pub server_tick: u64,
}

impl Hello {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HELLO_BYTES);
        out.push(KIND_HELLO);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.schema_hash.to_le_bytes());
        out.extend_from_slice(&self.class_table_hash.to_le_bytes());
        out.extend_from_slice(&self.tick_rate.to_le_bytes());
        out.extend_from_slice(&self.server_tick.to_le_bytes());
        out
    }

    /// Checks, in order: kind 0; the version (its position never changes, so a later version's
    /// `Hello` is refused as `ProtocolVersion`, not as a length error); the v1 length.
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
        if version != WIRE_VERSION {
            return Err(ReplicationError::ProtocolVersion {
                local: WIRE_VERSION,
                remote: version,
            });
        }
        if bytes.len() != HELLO_BYTES {
            return Err(protocol("a `Hello` of the wrong length"));
        }
        let missing = || protocol("a `Hello` of the wrong length");
        Ok(Hello {
            version,
            schema_hash: u64_at(3).ok_or_else(missing)?,
            class_table_hash: u64_at(11).ok_or_else(missing)?,
            tick_rate: u16_at(19).ok_or_else(missing)?,
            server_tick: u64_at(21).ok_or_else(missing)?,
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

pub(crate) fn read_entity_count(r: &mut BitReader<'_>) -> Result<usize, ReplicationError> {
    read_count(r, MIN_ENTITY_BITS, usize::MAX)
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
        };
        let bytes = hello.encode();
        assert_eq!(bytes.len(), HELLO_BYTES);
        assert_eq!(Hello::decode(&bytes).unwrap(), hello);
        let mut v2 = bytes.clone();
        v2[1] = 2;
        v2.push(0);
        assert!(matches!(
            Hello::decode(&v2),
            Err(ReplicationError::ProtocolVersion {
                local: 1,
                remote: 2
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
