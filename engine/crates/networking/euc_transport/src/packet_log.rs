//! The packet log: a per-connection ring of the last two seconds of packets, its binary dump
//! (`MNPL`) and a text dissector that prints each packet by channel and message.
//!
//! Only packets sealed with the connection's traffic keys are logged, after they are sealed or
//! opened: `Connected`, payloads, keep-alives and disconnects. Handshake packets, which carry
//! connect tokens and challenge cookies, never reach the log, and no key does. An entry keeps
//! the header fields, the ack header, a message count per channel and, for payloads only, the
//! first [`PACKET_LOG_BYTES`] plaintext bytes of the message blocks.

use std::collections::VecDeque;
use std::fmt::Write as _;

use crate::wire::{self, PacketType, ACK_HEADER_BYTES, BLOCK_FRAGMENT, FLAG_ACK_VALID, FLAG_PROBE};
use crate::{Channel, ChannelId, ChannelLayout, ConnectionId, NetInstant, MAX_CHANNELS};

/// The dump's first four bytes.
pub const PACKET_LOG_MAGIC: [u8; 4] = *b"MNPL";
/// The dump format version this build writes and reads.
pub const PACKET_LOG_VERSION: u16 = 1;
/// How far back the ring keeps packets.
pub const PACKET_LOG_WINDOW_US: u64 = 2_000_000;
/// Payload bytes kept per packet.
pub const PACKET_LOG_BYTES: usize = 64;
/// The most entries one ring holds, whatever the packet rate: 4,096 × 120 bytes, about 480 KiB.
pub const PACKET_LOG_MAX_ENTRIES: usize = 4096;
/// Dumps of closed connections an endpoint keeps.
pub const CLOSED_LOGS_KEPT: usize = 8;

/// Bytes one entry takes in a dump before its payload bytes.
const ENTRY_FIXED_BYTES: usize = 8 + 1 + 8 + 2 + 1 + 1 + 2 + 4 + MAX_CHANNELS + 1;
/// Bytes of the dump header: magic, version, connection id, layout hash, entry count.
const DUMP_HEADER_BYTES: usize = 4 + 2 + 4 + 8 + 4;

/// `net.packet_log`: which endpoints keep the ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PacketLogMode {
    Off,
    /// Servers only (the default).
    #[default]
    Server,
    /// Servers and clients.
    All,
}

impl PacketLogMode {
    /// The setting's value for this mode.
    pub fn name(self) -> &'static str {
        match self {
            PacketLogMode::Off => "off",
            PacketLogMode::Server => "server",
            PacketLogMode::All => "all",
        }
    }

    /// The mode a setting value names.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "off" => PacketLogMode::Off,
            "server" => PacketLogMode::Server,
            "all" => PacketLogMode::All,
            _ => return None,
        })
    }

    /// Whether an endpoint of this kind keeps the ring.
    pub fn logs(self, server: bool) -> bool {
        match self {
            PacketLogMode::Off => false,
            PacketLogMode::Server => server,
            PacketLogMode::All => true,
        }
    }
}

/// Which way a logged packet went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PacketDir {
    Sent,
    Received,
}

/// One logged packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketLogEntry {
    /// When it was sealed or opened, in the endpoint's microseconds.
    pub t_us: u64,
    pub dir: PacketDir,
    /// The full 64-bit sequence.
    pub seq: u64,
    /// The datagram's size in bytes.
    pub size: u16,
    pub kind: PacketType,
    pub flags: u8,
    /// The ack header's newest acked sequence (low 16 bits) and the 32 before it, when the
    /// packet carries one.
    pub acks: Option<(u16, u32)>,
    /// Message blocks per channel, saturating at 255.
    pub channels: [u8; MAX_CHANNELS],
    len: u8,
    bytes: [u8; PACKET_LOG_BYTES],
}

impl PacketLogEntry {
    /// The first plaintext bytes of a payload's message blocks; empty for other packets.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// How many message blocks the packet carried.
    pub fn messages(&self) -> u32 {
        self.channels.iter().map(|&c| u32::from(c)).sum()
    }

    /// An entry for a sealed or opened packet. `body` is the decrypted body: for payloads and
    /// keep-alives it starts with the ack header.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        t: NetInstant,
        dir: PacketDir,
        kind: PacketType,
        flags: u8,
        seq: u64,
        size: usize,
        body: &[u8],
        layout: &ChannelLayout,
    ) -> Self {
        let mut entry = Self {
            t_us: t.as_micros(),
            dir,
            seq,
            size: size.min(usize::from(u16::MAX)) as u16,
            kind,
            flags,
            acks: None,
            channels: [0; MAX_CHANNELS],
            len: 0,
            bytes: [0; PACKET_LOG_BYTES],
        };
        if !matches!(kind, PacketType::Payload | PacketType::KeepAlive) {
            return entry;
        }
        let Some(ack) = body.get(..ACK_HEADER_BYTES) else {
            return entry;
        };
        entry.acks = Some((
            u16::from_le_bytes([ack[0], ack[1]]),
            u32::from_le_bytes([ack[2], ack[3], ack[4], ack[5]]),
        ));
        if flags & FLAG_PROBE != 0 {
            return entry;
        }
        let blocks = &body[ACK_HEADER_BYTES..];
        let has_id = |c: u8| {
            layout
                .get(ChannelId(c))
                .map(|d| d.kind != Channel::Unreliable)
        };
        let mut at = 0;
        while at < blocks.len() {
            let Some(b) = wire::get_block(blocks, &mut at, has_id) else {
                break;
            };
            let count = &mut entry.channels[usize::from(b.channel)];
            *count = count.saturating_add(1);
        }
        if kind == PacketType::Payload {
            let keep = blocks.len().min(PACKET_LOG_BYTES);
            entry.bytes[..keep].copy_from_slice(&blocks[..keep]);
            entry.len = keep as u8;
        }
        entry
    }
}

/// The ring of one connection's packets over the last [`PACKET_LOG_WINDOW_US`].
#[derive(Clone, Debug, Default)]
pub struct PacketLog {
    entries: VecDeque<PacketLogEntry>,
}

impl PacketLog {
    pub(crate) fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(256),
        }
    }

    pub(crate) fn push(&mut self, entry: PacketLogEntry) {
        let oldest = entry.t_us.saturating_sub(PACKET_LOG_WINDOW_US);
        while self
            .entries
            .front()
            .is_some_and(|e| e.t_us < oldest || self.entries.len() >= PACKET_LOG_MAX_ENTRIES)
        {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    /// The entries, oldest first.
    pub fn entries(&self) -> impl Iterator<Item = &PacketLogEntry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries of the last `window_us` before the newest one, as a dump.
    pub fn dump(
        &self,
        connection: ConnectionId,
        layout_hash: u64,
        window_us: u64,
    ) -> PacketLogDump {
        let newest = self.entries.back().map_or(0, |e| e.t_us);
        let from = newest.saturating_sub(window_us);
        PacketLogDump {
            connection,
            layout_hash,
            entries: self
                .entries
                .iter()
                .filter(|e| e.t_us >= from)
                .copied()
                .collect(),
        }
    }
}

/// Why a dump was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PacketLogError {
    #[error("not a packet log: the magic is not MNPL")]
    Magic,
    #[error("packet log version {0} is newer than this build's {PACKET_LOG_VERSION}")]
    Newer(u16),
    #[error("the packet log ends early, at byte {0}")]
    Truncated(usize),
    #[error("entry {0} is invalid: {1}")]
    Entry(usize, &'static str),
    #[error("{0} bytes follow the last entry")]
    Trailing(usize),
}

/// A connection's packet log, as `xtask net-dump` and the agent surface read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PacketLogDump {
    pub connection: ConnectionId,
    /// The connection's [`ChannelLayout::layout_hash`], so a dissector can check its layout.
    pub layout_hash: u64,
    pub entries: Vec<PacketLogEntry>,
}

impl PacketLogDump {
    /// The binary dump: `MNPL`, version, connection id, layout hash, entry count, then each
    /// entry's fields little-endian with its payload bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            DUMP_HEADER_BYTES
                + self
                    .entries
                    .iter()
                    .map(|e| ENTRY_FIXED_BYTES + e.bytes().len())
                    .sum::<usize>(),
        );
        out.extend_from_slice(&PACKET_LOG_MAGIC);
        out.extend_from_slice(&PACKET_LOG_VERSION.to_le_bytes());
        out.extend_from_slice(&self.connection.0.to_le_bytes());
        out.extend_from_slice(&self.layout_hash.to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for e in &self.entries {
            out.extend_from_slice(&e.t_us.to_le_bytes());
            out.push(match e.dir {
                PacketDir::Sent => 0,
                PacketDir::Received => 1,
            });
            out.extend_from_slice(&e.seq.to_le_bytes());
            out.extend_from_slice(&e.size.to_le_bytes());
            out.push(e.kind as u8);
            out.push(e.flags);
            let (ack, bits) = e.acks.unwrap_or((0, 0));
            out.extend_from_slice(&ack.to_le_bytes());
            out.extend_from_slice(&bits.to_le_bytes());
            out.extend_from_slice(&e.channels);
            out.push(e.len);
            out.extend_from_slice(e.bytes());
        }
        out
    }

    /// Reads a dump. Never panics: anything malformed is an error.
    pub fn from_bytes(data: &[u8]) -> Result<Self, PacketLogError> {
        let mut r = Reader { data, at: 0 };
        if r.take(4)? != PACKET_LOG_MAGIC {
            return Err(PacketLogError::Magic);
        }
        let version = r.u16()?;
        if version > PACKET_LOG_VERSION {
            return Err(PacketLogError::Newer(version));
        }
        let connection = ConnectionId(r.u32()?);
        let layout_hash = r.u64()?;
        let count = r.u32()? as usize;
        // Every entry takes at least ENTRY_FIXED_BYTES, so a count the data cannot hold is
        // refused before anything is allocated for it.
        if count > (data.len() - r.at) / ENTRY_FIXED_BYTES {
            return Err(PacketLogError::Truncated(data.len()));
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let t_us = r.u64()?;
            let dir = match r.u8()? {
                0 => PacketDir::Sent,
                1 => PacketDir::Received,
                _ => return Err(PacketLogError::Entry(i, "unknown direction")),
            };
            let seq = r.u64()?;
            let size = r.u16()?;
            let kind = PacketType::from_u8(r.u8()?)
                .ok_or(PacketLogError::Entry(i, "unknown packet type"))?;
            let flags = r.u8()?;
            let ack = r.u16()?;
            let bits = r.u32()?;
            let mut channels = [0u8; MAX_CHANNELS];
            channels.copy_from_slice(r.take(MAX_CHANNELS)?);
            let len = r.u8()?;
            if usize::from(len) > PACKET_LOG_BYTES {
                return Err(PacketLogError::Entry(i, "more than 64 payload bytes"));
            }
            let mut bytes = [0u8; PACKET_LOG_BYTES];
            bytes[..usize::from(len)].copy_from_slice(r.take(usize::from(len))?);
            let has_acks = matches!(kind, PacketType::Payload | PacketType::KeepAlive);
            if !has_acks && (ack != 0 || bits != 0 || len != 0 || channels.iter().any(|&c| c != 0))
            {
                return Err(PacketLogError::Entry(
                    i,
                    "acks or messages on a control packet",
                ));
            }
            entries.push(PacketLogEntry {
                t_us,
                dir,
                seq,
                size,
                kind,
                flags,
                acks: has_acks.then_some((ack, bits)),
                channels,
                len,
                bytes,
            });
        }
        if r.at != data.len() {
            return Err(PacketLogError::Trailing(data.len() - r.at));
        }
        Ok(Self {
            connection,
            layout_hash,
            entries,
        })
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], PacketLogError> {
        let s = self
            .data
            .get(self.at..self.at.saturating_add(n))
            .ok_or(PacketLogError::Truncated(self.at))?;
        self.at += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, PacketLogError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PacketLogError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, PacketLogError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, PacketLogError> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }
}

/// One message block read from a logged payload's first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoggedMessage {
    pub channel: ChannelId,
    pub id: Option<u16>,
    /// `(index, count)` for a fragment.
    pub fragment: Option<(u8, u16)>,
    /// The message's length on the wire.
    pub len: u32,
    /// How many of its bytes the log kept.
    pub kept: usize,
}

/// The message blocks whose headers fit in a logged payload's bytes. The last one may be cut
/// short (`kept < len`); messages that start past the kept bytes are not listed.
pub fn logged_messages(entry: &PacketLogEntry, layout: &ChannelLayout) -> Vec<LoggedMessage> {
    let data = entry.bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let first = data[at];
        let channel = first & 0xf;
        if first & 0xe0 != 0 {
            break;
        }
        let Some(desc) = layout.get(ChannelId(channel)) else {
            break;
        };
        let mut p = at + 1;
        let Some(len) = wire::get_varint(data, &mut p) else {
            break;
        };
        let id = if desc.kind != Channel::Unreliable {
            let Some(b) = data.get(p..p + 2) else {
                break;
            };
            p += 2;
            Some(u16::from_le_bytes([b[0], b[1]]))
        } else {
            None
        };
        let fragment = if first & BLOCK_FRAGMENT != 0 {
            let Some(b) = data.get(p..p + 2) else {
                break;
            };
            p += 2;
            Some((b[0], u16::from(b[1]) + 1))
        } else {
            None
        };
        let kept = (data.len() - p).min(len as usize);
        out.push(LoggedMessage {
            channel: ChannelId(channel),
            id,
            fragment,
            len,
            kept,
        });
        at = p + kept;
        if kept < len as usize {
            break;
        }
    }
    out
}

fn kind_name(kind: PacketType) -> &'static str {
    match kind {
        PacketType::ConnectionRequest => "request",
        PacketType::Challenge => "challenge",
        PacketType::ChallengeResponse => "response",
        PacketType::Connected => "connected",
        PacketType::Denied => "denied",
        PacketType::Payload => "payload",
        PacketType::KeepAlive => "keepalive",
        PacketType::Disconnect => "disconnect",
    }
}

/// Prints a dump packet by packet: time from the first entry, direction, sequence, size, type,
/// flags and acks, then each message by channel name. `layout` names the channels and parses
/// the logged bytes; a layout whose hash differs from the dump's is noted and used anyway.
pub fn dissect(dump: &PacketLogDump, layout: &ChannelLayout) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "MNPL v{PACKET_LOG_VERSION} connection {:#010x} layout {:#018x}: {} packets",
        dump.connection.0,
        dump.layout_hash,
        dump.entries.len()
    );
    if dump.layout_hash != layout.layout_hash() {
        let _ = writeln!(
            s,
            "warning: the layout given hashes to {:#018x}, not the dump's",
            layout.layout_hash()
        );
    }
    let start = dump.entries.first().map_or(0, |e| e.t_us);
    let name = |c: ChannelId| {
        layout
            .get(c)
            .map_or_else(|| format!("ch{}", c.0), |d| d.name.clone())
    };
    for e in &dump.entries {
        let t = e.t_us.saturating_sub(start);
        let _ = write!(
            s,
            "{:>5}.{:03} ms {} #{:<6} {:>5} B {:<10}",
            t / 1000,
            t % 1000,
            match e.dir {
                PacketDir::Sent => "send",
                PacketDir::Received => "recv",
            },
            e.seq,
            e.size,
            kind_name(e.kind),
        );
        if let Some((ack, bits)) = e.acks {
            if e.flags & FLAG_ACK_VALID != 0 {
                let _ = write!(s, " ack {ack} bits {bits:#010x}");
            } else {
                let _ = write!(s, " no ack");
            }
        }
        if e.flags & FLAG_PROBE != 0 {
            let _ = write!(s, " probe");
        }
        let counts: Vec<String> = e
            .channels
            .iter()
            .enumerate()
            .filter(|&(_, &n)| n > 0)
            .map(|(c, &n)| format!("{} x{n}", name(ChannelId(c as u8))))
            .collect();
        if !counts.is_empty() {
            let _ = write!(s, " | {}", counts.join(", "));
        }
        s.push('\n');
        let messages = logged_messages(e, layout);
        for m in &messages {
            let _ = write!(s, "      {}", name(m.channel));
            if let Some(id) = m.id {
                let _ = write!(s, " id {id}");
            }
            if let Some((index, count)) = m.fragment {
                let _ = write!(s, " frag {}/{count}", u16::from(index) + 1);
            }
            let _ = write!(s, " {} B", m.len);
            if (m.kept as u32) < m.len {
                let _ = write!(s, " ({} kept)", m.kept);
            }
            s.push('\n');
        }
        let rest = e.messages() as usize - messages.len().min(e.messages() as usize);
        if rest > 0 {
            let _ = writeln!(
                s,
                "      +{rest} more past the first {PACKET_LOG_BYTES} bytes"
            );
        }
    }
    // Padding leaves spaces at the end of lines with nothing after the type.
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> ChannelLayout {
        ChannelLayout::builder()
            .channel("input", Channel::Unreliable, 10)
            .channel("events", Channel::Reliable { ordered: true }, 6)
            .build()
            .unwrap()
    }

    fn payload(blocks: &[(u8, Option<u16>, &[u8])]) -> Vec<u8> {
        let mut body = vec![7, 0, 0xff, 0, 0, 0, 1, 0, 2, 0];
        for (c, id, data) in blocks {
            wire::put_block(&mut body, *c, *id, None, data);
        }
        body
    }

    #[test]
    fn a_full_ring_takes_about_480_kib() {
        assert_eq!(
            std::mem::size_of::<PacketLogEntry>() * PACKET_LOG_MAX_ENTRIES,
            491_520,
            "update the figure in PACKET_LOG_MAX_ENTRIES, the spec and the net.packet_log help"
        );
    }

    #[test]
    fn entries_count_messages_and_keep_64_bytes() {
        let layout = layout();
        let body = payload(&[
            (0, None, &[1; 20]),
            (1, Some(3), &[2; 100]),
            (0, None, &[3; 4]),
        ]);
        let e = PacketLogEntry::new(
            NetInstant::from_micros(5),
            PacketDir::Sent,
            PacketType::Payload,
            FLAG_ACK_VALID,
            9,
            200,
            &body,
            &layout,
        );
        assert_eq!(e.channels[0], 2);
        assert_eq!(e.channels[1], 1);
        assert_eq!(e.acks, Some((7, 0xff)));
        assert_eq!(e.bytes().len(), 64);
        let msgs = logged_messages(&e, &layout);
        assert_eq!(msgs.len(), 2, "the third starts past the kept bytes");
        assert_eq!(msgs[1].id, Some(3));
        assert_eq!(msgs[1].len, 100);
        assert!(msgs[1].kept < 100);
    }

    #[test]
    fn control_packets_keep_no_bytes() {
        let e = PacketLogEntry::new(
            NetInstant::ZERO,
            PacketDir::Received,
            PacketType::Connected,
            0,
            0,
            58,
            &[0xaa; 24],
            &layout(),
        );
        assert!(e.bytes().is_empty());
        assert_eq!(e.acks, None);
    }

    #[test]
    fn the_ring_keeps_two_seconds() {
        let layout = layout();
        let mut log = PacketLog::new();
        for t in 0..300u64 {
            log.push(PacketLogEntry::new(
                NetInstant::from_millis(t * 10),
                PacketDir::Sent,
                PacketType::KeepAlive,
                0,
                t,
                34,
                &[0; 10],
                &layout,
            ));
        }
        let first = log.entries().next().unwrap().t_us;
        assert_eq!(first, 2_990_000 - PACKET_LOG_WINDOW_US);
        let dump = log.dump(ConnectionId(1), 0, 500_000);
        assert_eq!(dump.entries.len(), 51);
    }

    #[test]
    fn dumps_round_trip_and_refuse_bad_bytes() {
        let layout = layout();
        let mut log = PacketLog::new();
        log.push(PacketLogEntry::new(
            NetInstant::from_millis(1),
            PacketDir::Sent,
            PacketType::Payload,
            FLAG_ACK_VALID,
            1,
            80,
            &payload(&[(1, Some(0), b"hello")]),
            &layout,
        ));
        log.push(PacketLogEntry::new(
            NetInstant::from_millis(2),
            PacketDir::Received,
            PacketType::Disconnect,
            0,
            2,
            25,
            &[1],
            &layout,
        ));
        let dump = log.dump(ConnectionId(0x10002), layout.layout_hash(), u64::MAX);
        let bytes = dump.to_bytes();
        assert_eq!(PacketLogDump::from_bytes(&bytes).unwrap(), dump);
        for cut in 0..bytes.len() {
            assert!(PacketLogDump::from_bytes(&bytes[..cut]).is_err());
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(
            PacketLogDump::from_bytes(&longer),
            Err(PacketLogError::Trailing(1))
        );
        let mut newer = bytes.clone();
        newer[4] = 2;
        assert_eq!(
            PacketLogDump::from_bytes(&newer),
            Err(PacketLogError::Newer(2))
        );
        let mut huge = bytes.clone();
        huge[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(PacketLogDump::from_bytes(&huge).is_err());
        // Every single-byte change either reads or is refused, never panics.
        for i in 0..bytes.len() {
            for v in [0u8, 1, 0x7f, 0xff] {
                let mut b = bytes.clone();
                b[i] = v;
                let _ = PacketLogDump::from_bytes(&b);
            }
        }
        let text = dissect(&dump, &layout);
        assert!(text.contains("events id 0 5 B"), "{text}");
    }
}
