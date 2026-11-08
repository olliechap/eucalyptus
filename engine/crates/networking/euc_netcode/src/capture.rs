//! Net debug captures (`.mnetcap`, NETC-08): the last `netcode.capture_seconds` of one client's
//! netcode, for bug reports and agent repro bundles.
//!
//! The client keeps a [`NetCapture`], a ring of fixed slots allocated when it is made or resized,
//! and records each predicted tick into the next slot: the tick, the clock-sync sample, the input
//! frame as the wire encodes it, the last [`ReconcileReport`](crate::ReconcileReport)'s counts,
//! the client's predicted components at that tick and the newest server states the reconciler
//! holds for them, both as replication's codec writes them. Recording never allocates; a tick
//! whose states do not fit its slot keeps what fits and is marked truncated.
//!
//! A capture holds nothing else: no connect token, session or derived key, user, account or
//! machine id, address, port, transport connection id or packet header. The engine never sends a
//! capture anywhere; uploading one, and asking the player first, is the game's bug-report flow.
//!
//! The file is [`CAPTURE_MAGIC`], the format version (little-endian `u16`), then one zstd frame
//! (through `euc_compress`, level 3) of the body: a header (tick rate, input schema hash, build
//! version, component name table, tick range) and the records, oldest first. [`read_capture`]
//! decodes a file back to [`CaptureFile`]; [`CaptureFile::body`] is the decoded record stream a
//! golden compares, so a zstd update does not change it.

use euc_math::bits::{BitError, BitWriter};

/// A capture file's first eight bytes.
pub const CAPTURE_MAGIC: [u8; 8] = *b"MNETCAP\0";
/// The `.mnetcap` format version this build writes and reads.
pub const CAPTURE_VERSION: u16 = 1;
/// One recorded tick's slot. A tick's states past it are left out and the tick is marked
/// truncated.
pub const CAPTURE_TICK_BYTES: usize = 4096;
/// `netcode.capture_seconds`' default and ceiling.
pub const DEFAULT_CAPTURE_SECONDS: u16 = 10;
pub const MAX_CAPTURE_SECONDS: u16 = 30;
/// The largest body a reader decompresses: every slot of a 30 s capture at 240 Hz, plus room for
/// the header.
const MAX_BODY_BYTES: u64 =
    (MAX_CAPTURE_SECONDS as u64) * 240 * (CAPTURE_TICK_BYTES as u64 + 4) + (1 << 20);
const ZSTD_LEVEL: u8 = 3;
/// The net id written for an entity without one (a local predicted spawn).
pub const NO_NET_ID: u32 = u32::MAX;

/// A record's flags.
pub const RECORD_TRUNCATED: u8 = 1;
/// The reconcile before this tick corrected something by more than the snap distance.
pub const RECORD_SNAP: u8 = 2;

/// What went wrong reading or writing a capture.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CaptureError {
    #[error("not a .mnetcap file")]
    NotACapture,
    #[error(".mnetcap version {0}; this build reads {CAPTURE_VERSION}")]
    Version(u16),
    #[error("the capture is malformed: {0}")]
    Malformed(&'static str),
    #[error("compression: {0}")]
    Compress(String),
}

/// A stable 32-bit hash of a component name (FNV-1a), the key states are recorded under.
pub fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// Counts since the recorder was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureStats {
    /// Ticks recorded.
    pub recorded: u64,
    /// Ticks whose states did not all fit their slot.
    pub truncated: u64,
    /// Ticks recorded after a reconcile that snapped (moved something past the snap distance).
    pub snaps: u64,
    /// Times the ring was reallocated for a new length.
    pub resizes: u64,
}

/// Writes one tick's record into its slot. Every write checks the room left: one that does not
/// fit is dropped, marks the record truncated, and leaves the record parseable.
pub struct RecordWriter<'a> {
    buf: &'a mut [u8],
    len: usize,
    truncated: bool,
}

impl<'a> RecordWriter<'a> {
    pub(crate) fn new(buf: &'a mut [u8]) -> Self {
        Self {
            buf,
            len: 0,
            truncated: false,
        }
    }

    fn put(&mut self, bytes: &[u8]) -> bool {
        match self.buf.get_mut(self.len..self.len + bytes.len()) {
            Some(dst) if !self.truncated => {
                dst.copy_from_slice(bytes);
                self.len += bytes.len();
                true
            }
            _ => {
                self.truncated = true;
                false
            }
        }
    }

    pub fn u8(&mut self, v: u8) -> bool {
        self.put(&[v])
    }

    pub fn u16(&mut self, v: u16) -> bool {
        self.put(&v.to_le_bytes())
    }

    pub fn u32(&mut self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }

    pub fn u64(&mut self, v: u64) -> bool {
        self.put(&v.to_le_bytes())
    }

    pub fn f32(&mut self, v: f32) -> bool {
        self.put(&v.to_le_bytes())
    }

    pub fn f64(&mut self, v: f64) -> bool {
        self.put(&v.to_le_bytes())
    }

    /// Bytes written.
    pub(crate) fn written(&self) -> usize {
        self.len
    }

    /// Copies a section another writer built, whole or not at all.
    pub(crate) fn raw(&mut self, bytes: &[u8]) -> bool {
        self.put(bytes)
    }

    /// Whether everything written so far fit.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Bits written by `encode`, as a `u16` byte length and the bytes. Nothing is kept when they
    /// do not fit.
    pub fn encoded(
        &mut self,
        encode: impl FnOnce(&mut BitWriter<'_>) -> Result<(), BitError>,
    ) -> bool {
        if self.truncated {
            return false;
        }
        let start = self.len;
        let Some(room) = self.buf.get_mut(start + 2..) else {
            self.truncated = true;
            return false;
        };
        let cap = room.len().min(usize::from(u16::MAX));
        let room = &mut room[..cap];
        let mut w = BitWriter::new(room);
        let ok = encode(&mut w).is_ok() && w.align_to_byte().is_ok();
        let n = w.finish();
        if !ok {
            self.truncated = true;
            return false;
        }
        self.buf[start..start + 2].copy_from_slice(&(n as u16).to_le_bytes());
        self.len = start + 2 + n;
        true
    }

    /// A list: a `u16` count, then each entry `write` adds. An entry that does not fit is taken
    /// back whole, and the rest are dropped.
    pub fn list(&mut self, write: impl FnOnce(&mut ListWriter<'_, 'a>)) {
        let at = self.len;
        if !self.u16(0) {
            return;
        }
        let mut list = ListWriter {
            rec: self,
            count: 0,
        };
        write(&mut list);
        let count = list.count;
        self.buf[at..at + 2].copy_from_slice(&count.to_le_bytes());
    }
}

/// Adds entries to a [`RecordWriter::list`].
pub struct ListWriter<'w, 'a> {
    rec: &'w mut RecordWriter<'a>,
    count: u16,
}

impl<'a> ListWriter<'_, 'a> {
    /// One entry: kept when all of it fits.
    pub fn entry(&mut self, write: impl FnOnce(&mut RecordWriter<'a>)) -> bool {
        if self.rec.truncated || self.count == u16::MAX {
            self.rec.truncated = true;
            return false;
        }
        let at = self.rec.len;
        write(self.rec);
        if self.rec.truncated {
            self.rec.len = at;
            return false;
        }
        self.count += 1;
        true
    }
}

/// A client's capture ring.
pub struct NetCapture {
    tick_hz: u32,
    seconds: u16,
    buf: Vec<u8>,
    /// Each slot's record length; 0 is empty.
    lens: Vec<u16>,
    next: usize,
    stats: CaptureStats,
    schema_hash: u64,
    components: Vec<&'static str>,
    snap_seen: bool,
}

impl std::fmt::Debug for NetCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetCapture")
            .field("seconds", &self.seconds)
            .field("tick_hz", &self.tick_hz)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl NetCapture {
    /// A ring of `seconds` (clamped to [`MAX_CAPTURE_SECONDS`]) at `tick_hz`, allocated now.
    /// `components` are the predicted components' names, for the file's name table.
    pub fn new(
        seconds: u16,
        tick_hz: u32,
        schema_hash: u64,
        components: Vec<&'static str>,
    ) -> Self {
        let mut c = Self {
            tick_hz,
            seconds: 0,
            buf: Vec::new(),
            lens: Vec::new(),
            next: 0,
            stats: CaptureStats::default(),
            schema_hash,
            components,
            snap_seen: false,
        };
        c.allocate(seconds);
        c
    }

    fn allocate(&mut self, seconds: u16) {
        let seconds = seconds.min(MAX_CAPTURE_SECONDS);
        let slots = usize::from(seconds) * self.tick_hz as usize;
        self.seconds = seconds;
        self.buf = vec![0; slots * CAPTURE_TICK_BYTES];
        self.lens = vec![0; slots];
        self.next = 0;
    }

    /// Changes the length: the ring is reallocated once, here, and what it held goes. The same
    /// length changes nothing. Returns whether it reallocated.
    pub fn set_seconds(&mut self, seconds: u16) -> bool {
        let seconds = seconds.min(MAX_CAPTURE_SECONDS);
        if seconds == self.seconds {
            return false;
        }
        self.allocate(seconds);
        self.stats.resizes += 1;
        true
    }

    pub fn seconds(&self) -> u16 {
        self.seconds
    }

    pub fn stats(&self) -> CaptureStats {
        self.stats
    }

    /// Whether any recorded tick followed a reconcile that snapped: a game's bug-report flow
    /// reads it to offer a capture. Cleared by [`Self::clear_snap_seen`].
    pub fn snap_seen(&self) -> bool {
        self.snap_seen
    }

    pub fn clear_snap_seen(&mut self) {
        self.snap_seen = false;
    }

    /// Ticks held now.
    pub fn len(&self) -> usize {
        self.lens.iter().filter(|l| **l > 0).count()
    }

    pub fn is_empty(&self) -> bool {
        self.lens.iter().all(|l| *l == 0)
    }

    /// Records `tick` into the next slot: its header, then what `write` adds. `snap` marks a
    /// reconcile that snapped. Does nothing with a zero length. Never allocates.
    pub fn record(&mut self, tick: u64, snap: bool, write: impl FnOnce(&mut RecordWriter<'_>)) {
        if self.lens.is_empty() {
            return;
        }
        let k = self.next;
        self.next = (k + 1) % self.lens.len();
        let slot = &mut self.buf[k * CAPTURE_TICK_BYTES..(k + 1) * CAPTURE_TICK_BYTES];
        let mut w = RecordWriter::new(slot);
        w.u64(tick);
        w.u8(0);
        write(&mut w);
        let flags = (u8::from(w.truncated) * RECORD_TRUNCATED) | (u8::from(snap) * RECORD_SNAP);
        let (len, truncated) = (w.len, w.truncated);
        w.buf[8] = flags;
        self.lens[k] = len as u16;
        self.stats.recorded += 1;
        if truncated {
            self.stats.truncated += 1;
        }
        if snap {
            self.stats.snaps += 1;
            self.snap_seen = true;
        }
    }

    /// The last `seconds` (all of the ring when `None`) as an `.mnetcap` file. `build` is the
    /// build's version string, never a machine or user id.
    pub fn write(&self, seconds: Option<f64>, build: &str) -> Result<Vec<u8>, CaptureError> {
        let body = self.body(seconds, build);
        let mut out = Vec::with_capacity(body.len() / 4 + 16);
        out.extend_from_slice(&CAPTURE_MAGIC);
        out.extend_from_slice(&CAPTURE_VERSION.to_le_bytes());
        euc_compress::compress_zstd(&body, ZSTD_LEVEL, None, &mut out)
            .map_err(|e| CaptureError::Compress(e.to_string()))?;
        Ok(out)
    }

    /// The decoded body of [`Self::write`]'s file.
    pub fn body(&self, seconds: Option<f64>, build: &str) -> Vec<u8> {
        let n = self.lens.len();
        // Oldest first: from the next slot round to the one before it.
        let order = (0..n)
            .map(|i| (self.next + i) % n)
            .filter(|k| self.lens[*k] > 0);
        let mut slots: Vec<usize> = order.collect();
        if let Some(s) = seconds {
            let keep = ((s.max(0.0) * f64::from(self.tick_hz)).ceil() as usize).min(slots.len());
            slots.drain(..slots.len() - keep);
        }
        let tick_of = |k: usize| {
            let at = k * CAPTURE_TICK_BYTES;
            u64::from_le_bytes(self.buf[at..at + 8].try_into().unwrap_or_default())
        };
        let mut body = Vec::new();
        body.extend_from_slice(&self.tick_hz.to_le_bytes());
        body.extend_from_slice(&self.schema_hash.to_le_bytes());
        let build = &build.as_bytes()[..build.len().min(64)];
        body.extend_from_slice(&(build.len() as u16).to_le_bytes());
        body.extend_from_slice(build);
        body.extend_from_slice(&(self.components.len() as u16).to_le_bytes());
        for name in &self.components {
            body.extend_from_slice(&name_hash(name).to_le_bytes());
            body.extend_from_slice(&(name.len() as u16).to_le_bytes());
            body.extend_from_slice(name.as_bytes());
        }
        body.extend_from_slice(&slots.first().map_or(0, |k| tick_of(*k)).to_le_bytes());
        body.extend_from_slice(&slots.last().map_or(0, |k| tick_of(*k)).to_le_bytes());
        body.extend_from_slice(&(slots.len() as u32).to_le_bytes());
        for k in slots {
            let len = usize::from(self.lens[k]);
            let at = k * CAPTURE_TICK_BYTES;
            body.extend_from_slice(&(len as u16).to_le_bytes());
            body.extend_from_slice(&self.buf[at..at + len]);
        }
        body
    }
}

/// One predicted or server state in a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedState {
    /// The entity's net id, or [`NO_NET_ID`].
    pub net_id: u32,
    pub component: u32,
    /// The server tick of a server state; the record's tick for a predicted one.
    pub tick: u64,
    /// The component as replication's codec writes it.
    pub bytes: Vec<u8>,
}

/// One recorded tick.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureRecord {
    pub tick: u64,
    pub flags: u8,
    pub lead_ms: f32,
    pub lead_target_ms: f32,
    pub time_dilation: f32,
    pub server_tick_estimate: f64,
    /// The input frame as the wire encodes it, against no previous frame.
    pub input: Vec<u8>,
    /// The last reconcile's compared, rollbacks, ticks resimulated, too old, ahead and late
    /// ownership counts.
    pub reconcile: [u32; 6],
    pub max_position_error_m: f32,
    pub predicted: Vec<CapturedState>,
    pub server: Vec<CapturedState>,
}

/// A decoded `.mnetcap`.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureFile {
    pub tick_hz: u32,
    pub schema_hash: u64,
    pub build: String,
    /// `(name hash, name)` of each predicted component.
    pub components: Vec<(u32, String)>,
    pub first_tick: u64,
    pub last_tick: u64,
    pub records: Vec<CaptureRecord>,
    /// The decoded body, byte for byte.
    pub body: Vec<u8>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], CaptureError> {
        let out = self
            .b
            .get(self.at..self.at + n)
            .ok_or(CaptureError::Malformed("ends early"))?;
        self.at += n;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], CaptureError> {
        self.take(N)?
            .try_into()
            .map_err(|_| CaptureError::Malformed("ends early"))
    }

    fn u8(&mut self) -> Result<u8, CaptureError> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, CaptureError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, CaptureError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, CaptureError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, CaptureError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Result<f64, CaptureError> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    fn bytes(&mut self) -> Result<Vec<u8>, CaptureError> {
        let n = usize::from(self.u16()?);
        Ok(self.take(n)?.to_vec())
    }

    fn states(&mut self, server: bool, tick: u64) -> Result<Vec<CapturedState>, CaptureError> {
        let n = self.u16()?;
        (0..n)
            .map(|_| {
                let net_id = self.u32()?;
                let component = self.u32()?;
                let tick = if server { self.u64()? } else { tick };
                Ok(CapturedState {
                    net_id,
                    component,
                    tick,
                    bytes: self.bytes()?,
                })
            })
            .collect()
    }
}

/// Reads one record (the bytes [`NetCapture::record`] wrote). A truncated record ends after its
/// last whole section.
fn read_record(b: &[u8]) -> Result<CaptureRecord, CaptureError> {
    let mut r = Reader { b, at: 0 };
    let tick = r.u64()?;
    let flags = r.u8()?;
    let mut rec = CaptureRecord {
        tick,
        flags,
        lead_ms: 0.0,
        lead_target_ms: 0.0,
        time_dilation: 0.0,
        server_tick_estimate: 0.0,
        input: Vec::new(),
        reconcile: [0; 6],
        max_position_error_m: 0.0,
        predicted: Vec::new(),
        server: Vec::new(),
    };
    let mut fill = |r: &mut Reader<'_>| -> Result<(), CaptureError> {
        rec.lead_ms = r.f32()?;
        rec.lead_target_ms = r.f32()?;
        rec.time_dilation = r.f32()?;
        rec.server_tick_estimate = r.f64()?;
        rec.input = r.bytes()?;
        for v in &mut rec.reconcile {
            *v = r.u32()?;
        }
        rec.max_position_error_m = r.f32()?;
        rec.predicted = r.states(false, tick)?;
        rec.server = r.states(true, tick)?;
        Ok(())
    };
    let res = fill(&mut r);
    if flags & RECORD_TRUNCATED == 0 {
        res?;
        if r.at != b.len() {
            return Err(CaptureError::Malformed("a record has bytes past its end"));
        }
    }
    Ok(rec)
}

/// Decodes a decompressed body.
pub fn read_body(body: &[u8]) -> Result<CaptureFile, CaptureError> {
    let mut r = Reader { b: body, at: 0 };
    let tick_hz = r.u32()?;
    let schema_hash = r.u64()?;
    let build = String::from_utf8(r.bytes()?).map_err(|_| CaptureError::Malformed("build"))?;
    let n = r.u16()?;
    let mut components = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let hash = r.u32()?;
        let name = String::from_utf8(r.bytes()?).map_err(|_| CaptureError::Malformed("a name"))?;
        components.push((hash, name));
    }
    let first_tick = r.u64()?;
    let last_tick = r.u64()?;
    let count = r.u32()?;
    let mut records = Vec::with_capacity(count.min(1 << 16) as usize);
    for _ in 0..count {
        let len = usize::from(r.u16()?);
        records.push(read_record(r.take(len)?)?);
    }
    if r.at != body.len() {
        return Err(CaptureError::Malformed("bytes past the last record"));
    }
    Ok(CaptureFile {
        tick_hz,
        schema_hash,
        build,
        components,
        first_tick,
        last_tick,
        records,
        body: body.to_vec(),
    })
}

/// Decodes an `.mnetcap` file.
pub fn read_capture(file: &[u8]) -> Result<CaptureFile, CaptureError> {
    if file.len() < 10 || file[..8] != CAPTURE_MAGIC {
        return Err(CaptureError::NotACapture);
    }
    let version = u16::from_le_bytes([file[8], file[9]]);
    if version != CAPTURE_VERSION {
        return Err(CaptureError::Version(version));
    }
    let frame = &file[10..];
    let size = euc_compress::zstd_frame_content_size(frame)
        .map_err(|e| CaptureError::Compress(e.to_string()))?;
    if size > MAX_BODY_BYTES {
        return Err(CaptureError::Malformed(
            "the body is larger than any capture",
        ));
    }
    let mut body = vec![0u8; size as usize];
    euc_compress::BlockDecoder::new()
        .and_then(|mut d| d.decompress_zstd(frame, &mut body, None))
        .map_err(|e| CaptureError::Compress(e.to_string()))?;
    read_body(&body)
}

impl CaptureFile {
    /// A line per record, for reading a capture and for diffs: the tick, flags, clock sample,
    /// reconcile counts and each state as `net/component@tick:hex`.
    pub fn dump(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        let _ = writeln!(
            s,
            "mnetcap v{CAPTURE_VERSION} {} Hz schema {:#018x} build {} ticks {}..={} records {}",
            self.tick_hz,
            self.schema_hash,
            self.build,
            self.first_tick,
            self.last_tick,
            self.records.len()
        );
        for (hash, name) in &self.components {
            let _ = writeln!(s, "component {hash:08x} {name}");
        }
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        for r in &self.records {
            let _ = write!(
                s,
                "{} f{} lead {:.3}/{:.3} dil {:.4} est {:.3} in {} rc {:?} err {:.4}",
                r.tick,
                r.flags,
                r.lead_ms,
                r.lead_target_ms,
                r.time_dilation,
                r.server_tick_estimate,
                hex(&r.input),
                r.reconcile,
                r.max_position_error_m
            );
            for p in &r.predicted {
                let _ = write!(s, " p {:x}/{:08x}:{}", p.net_id, p.component, hex(&p.bytes));
            }
            for p in &r.server {
                let _ = write!(
                    s,
                    " s {:x}/{:08x}@{}:{}",
                    p.net_id,
                    p.component,
                    p.tick,
                    hex(&p.bytes)
                );
            }
            s.push('\n');
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(c: &mut NetCapture, tick: u64, states: usize) {
        c.record(tick, tick == 3, |w| {
            w.f32(1.5);
            w.f32(2.0);
            w.f32(0.0);
            w.f64(tick as f64 - 4.25);
            w.encoded(|b| b.write_bits(tick, 16));
            for v in [1u32, 0, 0, 0, 0, 0] {
                w.u32(v);
            }
            w.f32(0.01);
            w.list(|l| {
                for i in 0..states {
                    l.entry(|w| {
                        w.u32(i as u32);
                        w.u32(name_hash("Pawn"));
                        w.encoded(|b| b.write_bytes(&[i as u8; 40]));
                    });
                }
            });
            w.list(|l| {
                l.entry(|w| {
                    w.u32(7);
                    w.u32(name_hash("Pawn"));
                    w.u64(tick.saturating_sub(2));
                    w.encoded(|b| b.write_bits(5, 8));
                });
            });
        });
    }

    #[test]
    fn a_capture_round_trips_oldest_first_and_keeps_the_last_seconds() {
        let mut c = NetCapture::new(1, 4, 0xABCD, vec!["Pawn"]);
        for t in 1..=6 {
            record(&mut c, t, 2);
        }
        assert_eq!(c.len(), 4, "a 4-slot ring");
        assert!(c.snap_seen());
        let file = read_capture(&c.write(None, "test").unwrap()).unwrap();
        assert_eq!(
            file.records.iter().map(|r| r.tick).collect::<Vec<_>>(),
            [3, 4, 5, 6]
        );
        assert_eq!((file.first_tick, file.last_tick), (3, 6));
        assert_eq!(file.components, [(name_hash("Pawn"), "Pawn".to_string())]);
        let r = &file.records[1];
        assert_eq!(r.predicted.len(), 2);
        assert_eq!(r.predicted[1].bytes, [1u8; 40]);
        assert_eq!(r.server[0].tick, 2);
        assert_eq!(file.records[0].flags, RECORD_SNAP);
        let half = read_capture(&c.write(Some(0.5), "test").unwrap()).unwrap();
        assert_eq!(
            half.records.iter().map(|r| r.tick).collect::<Vec<_>>(),
            [5, 6]
        );
        assert_eq!(file.body, c.body(None, "test"));
    }

    #[test]
    fn a_tick_past_its_slot_keeps_whole_entries_and_is_marked() {
        let mut c = NetCapture::new(1, 2, 0, vec!["Pawn"]);
        // 100 entries of 50 bytes: about 5 KB, past a 4 KiB slot.
        record(&mut c, 9, 100);
        assert_eq!(c.stats().truncated, 1);
        let file = read_capture(&c.write(None, "").unwrap()).unwrap();
        let r = &file.records[0];
        assert_eq!(r.flags & RECORD_TRUNCATED, RECORD_TRUNCATED);
        assert!(r.predicted.len() > 50 && r.predicted.len() < 100);
        assert!(r.predicted.iter().all(|p| p.bytes.len() == 40));
    }

    #[test]
    fn a_resize_reallocates_once_and_zero_records_nothing() {
        let mut c = NetCapture::new(2, 4, 0, vec![]);
        assert!(!c.set_seconds(2));
        assert!(c.set_seconds(0));
        record(&mut c, 1, 1);
        assert!(c.is_empty());
        assert_eq!(c.stats().resizes, 1);
        assert!(c.set_seconds(40));
        assert_eq!(c.seconds(), MAX_CAPTURE_SECONDS);
    }

    #[test]
    fn bad_files_are_refused() {
        assert_eq!(read_capture(b"nope"), Err(CaptureError::NotACapture));
        let mut f = CAPTURE_MAGIC.to_vec();
        f.extend_from_slice(&2u16.to_le_bytes());
        assert_eq!(read_capture(&f), Err(CaptureError::Version(2)));
        let mut c = NetCapture::new(1, 2, 0, vec![]);
        record(&mut c, 1, 1);
        let mut body = c.body(None, "");
        body.push(0);
        assert!(read_body(&body).is_err());
    }
}
