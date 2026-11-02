//! The MNP v1 wire format: header, sequence reconstruction and message blocks.
//!
//! ```text
//! plaintext (8 B, authenticated):  0b10 | type(4) | flags(2) | connection id (24) | sequence low 32
//! encrypted header (10 B):         ack (16) | ack bits (32) | send time (16) | ack delay (16)
//! message blocks:                  channel(4) | block flags(4) | len varint | id u16? | frag? | payload
//! tag (16 B)
//! ```
//!
//! Handshake packets keep the 8-byte header and carry their own bodies.
//!
//! Every MNP datagram's first byte is in `0x80`–`0xBF` ([`is_mnp_first_byte`]). QUIC long and
//! short headers set the fixed bit (`0x40`), and STUN starts with two zero bits (RFC 9443), so a
//! later protocol can share the socket: the endpoint classifies the first byte before it parses
//! anything. The associated data of tokens, cookies and packets binds the game's protocol id and
//! the engine's [`WIRE_REVISION`] ([`binding`]), so builds on different wire revisions fail
//! authentication instead of misparsing each other.

/// Bytes of the plaintext header.
pub const HEADER_BYTES: usize = 8;
/// Bytes of the encrypted ack header.
pub const ACK_HEADER_BYTES: usize = 10;
/// Fixed overhead of a payload packet: header, ack header and tag (34 bytes).
pub const PACKET_OVERHEAD: usize = HEADER_BYTES + ACK_HEADER_BYTES + crate::crypto::TAG_BYTES;
/// The most bytes a block header takes: flags, a 3-byte length, an id and fragment info.
pub const MAX_BLOCK_HEADER: usize = 1 + 3 + 2 + 2;
/// Connection requests are padded to this size so no reply can amplify them.
pub const REQUEST_BYTES: usize = 1200;
/// The largest datagram any endpoint reads.
pub const MAX_DATAGRAM: usize = 1500;

/// The engine's MNP wire revision. It goes up whenever the wire format changes, so builds that
/// disagree fail authentication. It is the engine's, not the game's: the game's protocol id sits
/// next to it.
pub const WIRE_REVISION: u16 = 1;
/// Bytes [`binding`] adds to associated data.
pub const BINDING_BYTES: usize = 10;

/// The protocol id and wire revision as they enter every associated data.
pub fn binding(protocol_id: u64, wire_revision: u16) -> [u8; BINDING_BYTES] {
    let mut b = [0u8; BINDING_BYTES];
    b[..8].copy_from_slice(&protocol_id.to_le_bytes());
    b[8..].copy_from_slice(&wire_revision.to_le_bytes());
    b
}

/// The two high bits of every MNP first byte.
const FIRST_BYTE_TAG: u8 = 0b1000_0000;
const FIRST_BYTE_TAG_MASK: u8 = 0b1100_0000;
/// The flag bits of the first byte.
const FLAG_MASK: u8 = 0b11;

/// True if `b` can start an MNP datagram: `0x80`–`0xBF`, which QUIC (fixed bit set) and STUN
/// (two zero bits) never use. Anything else is a foreign datagram.
pub fn is_mnp_first_byte(b: u8) -> bool {
    b & FIRST_BYTE_TAG_MASK == FIRST_BYTE_TAG
}

/// Header flag: the ack fields are valid (the sender has received a packet).
pub const FLAG_ACK_VALID: u8 = 1;
/// Header flag: a path MTU probe. Only on a `KeepAlive`, whose body after the ack header is then
/// zero padding to the size under test; on any other type the packet is malformed.
pub const FLAG_PROBE: u8 = 2;
/// Block flag: the block is one fragment of a reliable message.
pub const BLOCK_FRAGMENT: u8 = 0x10;

/// Packet types (4 bits: room for 16; 8 to 15 are reserved for Noise IK and relay packets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketType {
    ConnectionRequest = 0,
    Challenge = 1,
    ChallengeResponse = 2,
    Connected = 3,
    Denied = 4,
    Payload = 5,
    KeepAlive = 6,
    Disconnect = 7,
}

impl PacketType {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::ConnectionRequest,
            1 => Self::Challenge,
            2 => Self::ChallengeResponse,
            3 => Self::Connected,
            4 => Self::Denied,
            5 => Self::Payload,
            6 => Self::KeepAlive,
            7 => Self::Disconnect,
            _ => return None,
        })
    }
}

/// The plaintext header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: PacketType,
    /// Two bits: [`FLAG_ACK_VALID`] and [`FLAG_PROBE`].
    pub flags: u8,
    /// 24 significant bits.
    pub connection: u32,
    pub seq_low: u32,
}

impl Header {
    pub fn write(&self, out: &mut [u8]) -> Option<()> {
        debug_assert_eq!(self.flags & !FLAG_MASK, 0, "a header flag does not fit");
        let h = out.get_mut(..HEADER_BYTES)?;
        h[0] = FIRST_BYTE_TAG | ((self.kind as u8) << 2) | (self.flags & FLAG_MASK);
        h[1..4].copy_from_slice(&self.connection.to_le_bytes()[..3]);
        h[4..8].copy_from_slice(&self.seq_low.to_le_bytes());
        Some(())
    }

    pub fn read(data: &[u8]) -> Option<Self> {
        let h = data.get(..HEADER_BYTES)?;
        if !is_mnp_first_byte(h[0]) {
            return None;
        }
        Some(Self {
            kind: PacketType::from_u8((h[0] >> 2) & 0xf)?,
            flags: h[0] & FLAG_MASK,
            connection: u32::from_le_bytes([h[1], h[2], h[3], 0]),
            seq_low: u32::from_le_bytes([h[4], h[5], h[6], h[7]]),
        })
    }
}

/// The full sequence whose low 32 bits are `low`, nearest to `highest` (window +-2^31).
pub fn reconstruct_seq(low: u32, highest: u64) -> u64 {
    let base = highest & !0xffff_ffff;
    let candidate = base | u64::from(low);
    let half = 1u64 << 31;
    if candidate > highest.saturating_add(half) && candidate >= 1 << 32 {
        candidate - (1 << 32)
    } else if candidate.saturating_add(half) < highest {
        candidate.saturating_add(1 << 32)
    } else {
        candidate
    }
}

/// The full sequence of an ack's low 16 bits, at or below `highest_sent`.
pub fn reconstruct_ack(low: u16, highest_sent: u64) -> Option<u64> {
    let candidate = (highest_sent & !0xffff) | u64::from(low);
    if candidate <= highest_sent {
        Some(candidate)
    } else {
        candidate.checked_sub(0x1_0000)
    }
}

/// True if `a` is newer than `b` in wrapping 16-bit order.
pub fn seq16_newer(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

/// Appends an unsigned LEB128 varint (at most 3 bytes for block lengths).
pub fn put_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// Reads a varint of at most 3 bytes (values below 2^21).
pub fn get_varint(data: &[u8], at: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for i in 0..3 {
        let b = *data.get(*at)?;
        *at += 1;
        v |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

pub fn varint_len(v: u32) -> usize {
    match v {
        0..=0x7f => 1,
        0x80..=0x3fff => 2,
        _ => 3,
    }
}

/// One message block as parsed from a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block<'a> {
    pub channel: u8,
    pub id: Option<u16>,
    /// `(index, count)` for a fragment.
    pub fragment: Option<(u8, u16)>,
    pub payload: &'a [u8],
}

/// Appends a block. `has_id` must match the channel kind on both ends.
pub fn put_block(
    out: &mut Vec<u8>,
    channel: u8,
    id: Option<u16>,
    fragment: Option<(u8, u16)>,
    payload: &[u8],
) {
    let flags = if fragment.is_some() {
        BLOCK_FRAGMENT
    } else {
        0
    };
    out.push((channel & 0xf) | flags);
    put_varint(out, payload.len() as u32);
    if let Some(id) = id {
        out.extend_from_slice(&id.to_le_bytes());
    }
    if let Some((index, count)) = fragment {
        out.push(index);
        out.push(count.saturating_sub(1) as u8);
    }
    out.extend_from_slice(payload);
}

/// Bytes [`put_block`] writes.
pub fn block_len(has_id: bool, fragment: bool, payload: usize) -> usize {
    1 + varint_len(payload as u32)
        + if has_id { 2 } else { 0 }
        + if fragment { 2 } else { 0 }
        + payload
}

/// Reads the next block. `has_id(channel)` says whether that channel's blocks carry an id; it
/// returns `None` for an undeclared channel, which makes the packet malformed.
pub fn get_block<'a>(
    data: &'a [u8],
    at: &mut usize,
    has_id: impl Fn(u8) -> Option<bool>,
) -> Option<Block<'a>> {
    let first = *data.get(*at)?;
    *at += 1;
    let channel = first & 0xf;
    let is_fragment = first & BLOCK_FRAGMENT != 0;
    if first & 0xe0 != 0 {
        return None;
    }
    let len = get_varint(data, at)? as usize;
    let id = if has_id(channel)? {
        let b = data.get(*at..*at + 2)?;
        *at += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    } else {
        None
    };
    let fragment = if is_fragment {
        let b = data.get(*at..*at + 2)?;
        *at += 2;
        if b[0] as u16 > b[1] as u16 {
            return None;
        }
        Some((b[0], u16::from(b[1]) + 1))
    } else {
        None
    };
    let end = at.checked_add(len)?;
    let payload = data.get(*at..end)?;
    *at = end;
    Some(Block {
        channel,
        id,
        fragment,
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_round_trip_and_overhead_is_34_bytes() {
        let h = Header {
            kind: PacketType::Payload,
            flags: FLAG_ACK_VALID,
            connection: 0xabcdef,
            seq_low: 0xdead_beef,
        };
        let mut buf = [0u8; 8];
        h.write(&mut buf).unwrap();
        assert_eq!(Header::read(&buf), Some(h));
        assert_eq!(Header::read(&buf[..7]), None);
        buf[0] = 0xf0;
        assert_eq!(Header::read(&buf), None);
        // Type 8 is reserved: in range, but not a packet yet.
        buf[0] = 0x80 | (8 << 2);
        assert_eq!(Header::read(&buf), None);
        assert_eq!(PACKET_OVERHEAD, 34);
    }

    #[test]
    fn mnp_first_byte_in_reserved_range() {
        let mut kinds = 0;
        for v in 0..16u8 {
            let Some(kind) = PacketType::from_u8(v) else {
                continue;
            };
            kinds += 1;
            for flags in 0..4u8 {
                let h = Header {
                    kind,
                    flags,
                    connection: 0xff_ffff,
                    seq_low: u32::MAX,
                };
                let mut buf = [0u8; HEADER_BYTES];
                h.write(&mut buf).unwrap();
                assert!(
                    (0x80..=0xbf).contains(&buf[0]),
                    "{kind:?} {flags}: {:#x}",
                    buf[0]
                );
                assert!(is_mnp_first_byte(buf[0]));
                assert_eq!(Header::read(&buf), Some(h));
            }
        }
        assert_eq!(kinds, 8);
        // The flags keep their meaning, and both fit.
        assert_eq!((FLAG_ACK_VALID | FLAG_PROBE) & !FLAG_MASK, 0);
        // The layout has room for 16 types.
        assert_eq!((0x80u8 | (15 << 2) | FLAG_MASK), 0xbf);
        for b in 0..=255u8 {
            assert_eq!(is_mnp_first_byte(b), (0x80..=0xbf).contains(&b), "{b:#x}");
        }
    }

    #[test]
    fn sequences_reconstruct_across_the_32_bit_wrap() {
        assert_eq!(reconstruct_seq(5, 3), 5);
        assert_eq!(reconstruct_seq(0xffff_fff0, 0x1_0000_0005), 0xffff_fff0);
        assert_eq!(reconstruct_seq(3, 0xffff_fff0), 0x1_0000_0003);
        assert_eq!(reconstruct_seq(0, 0), 0);
        assert_eq!(reconstruct_ack(0xfffe, 0x1_0002), Some(0xfffe));
        assert_eq!(reconstruct_ack(2, 0x1_0002), Some(0x1_0002));
        assert_eq!(reconstruct_ack(9, 3), None);
        assert!(seq16_newer(1, 0xffff));
        assert!(!seq16_newer(0xffff, 1));
    }

    #[test]
    fn blocks_round_trip_and_garbage_is_refused() {
        let mut out = Vec::new();
        put_block(&mut out, 2, Some(77), Some((3, 256)), b"abc");
        put_block(&mut out, 0, None, None, &[9; 300]);
        assert_eq!(
            out.len(),
            block_len(true, true, 3) + block_len(false, false, 300)
        );
        let has_id = |c: u8| match c {
            0 => Some(false),
            2 => Some(true),
            _ => None,
        };
        let mut at = 0;
        let a = get_block(&out, &mut at, has_id).unwrap();
        assert_eq!(
            (a.channel, a.id, a.fragment, a.payload),
            (2, Some(77), Some((3, 256)), &b"abc"[..])
        );
        let b = get_block(&out, &mut at, has_id).unwrap();
        assert_eq!(b.payload.len(), 300);
        assert_eq!(at, out.len());
        let mut at = 0;
        assert!(get_block(&[5, 1, 0], &mut at, has_id).is_none());
        let mut at = 0;
        assert!(get_block(&[0, 0x80, 0x80, 0x80], &mut at, has_id).is_none());
    }
}
