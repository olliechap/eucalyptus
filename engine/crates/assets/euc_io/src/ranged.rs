//! A package read over HTTP range requests (IO-17). A browser cannot hold a 3D game's package
//! whole before play, so it fetches the package's tables first (`0..data_off`, which the header
//! names) and then whole range chunks as reads need them (APIPE-38's layout). [`RangedBytes`]
//! holds the tables and the chunks fetched so far; a read whose chunks are not in asks its
//! [`RangeFetcher`] for them and fails with [`IoError::Pending`], which the IO service parks
//! until [`crate::Io::pump`] finds the chunks in.
//!
//! The chunks held are bounded (IO-21): past [`RangedLimits::budget_bytes`] the chunks no
//! waiting read needs are dropped, least recently used first, and fetched again when read; and
//! at most [`RangedLimits::max_fetches`] fetches are outstanding at once.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_asset_db::AssetId;

use crate::package::{PackageDigest, PackageHeader, HEADER_SIZE};
use crate::IoError;

/// Starts fetches of a package's bytes. A fetch completes later, on any thread or on a later
/// frame, by [`RangedBytes::deliver`] with the bytes or why they could not be fetched.
pub trait RangeFetcher: Send + Sync {
    /// Starts fetching the file bytes `range` (one range chunk, clipped to the file).
    fn fetch(&self, range: Range<u64>);
}

impl<T: RangeFetcher + ?Sized> RangeFetcher for Arc<T> {
    fn fetch(&self, range: Range<u64>) {
        (**self).fetch(range);
    }
}

/// How much of a package read over HTTP is held and fetched at once (IO-21), from
/// `io.web_chunk_budget_mb` and `io.web_fetches_in_flight`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RangedLimits {
    /// Bytes of chunks held before the least recently used ones no waiting read needs are
    /// dropped. Chunks a waiting read needs are kept even past it. 0 holds every chunk.
    pub budget_bytes: u64,
    /// Fetches outstanding at once, at least 1.
    pub max_fetches: usize,
}

impl Default for RangedLimits {
    /// The settings' defaults: 768 MiB held, 8 fetches at once.
    fn default() -> Self {
        Self {
            budget_bytes: 768 * 1024 * 1024,
            max_fetches: 8,
        }
    }
}

/// Frames a read that waited for chunks keeps them from being dropped without asking again: a
/// parked read asks again each [`crate::Io::pump`], so only a cancelled read's hold runs out.
pub const WAIT_HOLD_FRAMES: u64 = 300;

#[derive(Default)]
struct Chunks {
    /// Chunks in, by index, with when each was last used.
    have: BTreeMap<u64, (Arc<[u8]>, u64)>,
    /// Chunks in by when they were last used, oldest first.
    lru: BTreeMap<u64, u64>,
    /// The use clock.
    clock: u64,
    /// Ranges reads are waiting for, with the frame each last asked: their chunks are kept.
    waiting: BTreeMap<(u64, u64), u64>,
    /// How many waiting ranges keep each chunk.
    held: BTreeMap<u64, u32>,
    frame: u64,
    evictions: u64,
    /// Chunks asked for and not in yet.
    asked: BTreeSet<u64>,
    /// Chunks whose fetch failed, with why. A later read asks again.
    failed: BTreeMap<u64, String>,
    in_flight_bytes: u64,
    fetched_bytes: u64,
    fetches: u64,
}

/// A package's tables and the range chunks fetched so far.
pub struct RangedBytes {
    name: String,
    len: u64,
    /// The end of the last block, from the tables: what the package's data claims.
    data_end: u64,
    header: PackageHeader,
    chunk: u64,
    tables: Arc<[u8]>,
    fetcher: Box<dyn RangeFetcher>,
    limits: RangedLimits,
    /// The digest the page pins for this package (IO-24), checked by every reader opened on it.
    pin: Option<PackageDigest>,
    chunks: Mutex<Chunks>,
}

impl std::fmt::Debug for RangedBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RangedBytes")
            .field("name", &self.name)
            .field("len", &self.len)
            .field("chunk", &self.chunk)
            .finish()
    }
}

/// What a [`RangedBytes`] has fetched, for the IO overlay and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RangedStats {
    /// Bytes asked for and not in yet.
    pub bytes_in_flight: u64,
    /// Bytes of the chunks that are in.
    pub bytes_fetched: u64,
    /// Chunks in.
    pub chunks_in: u64,
    /// Fetches started.
    pub fetches: u64,
    /// The budget for the chunks held (IO-21); 0 for none.
    pub bytes_budget: u64,
    /// Chunks dropped to stay within the budget.
    pub evictions: u64,
}

impl RangedBytes {
    /// A package of `len` bytes whose first bytes, at least up to the end of its tables, are
    /// `tables`; later bytes come through `fetcher`. The package must be laid out in range
    /// chunks ([`crate::package::FLAG_RANGE_CHUNKS`]).
    pub fn new(
        name: &str,
        len: u64,
        tables: Arc<[u8]>,
        fetcher: Box<dyn RangeFetcher>,
    ) -> Result<Self, IoError> {
        let bad = |what: String| IoError::Package(format!("{name}: {what}"));
        if (tables.len() as u64) < HEADER_SIZE {
            return Err(bad(format!(
                "{} bytes given; the header alone is {HEADER_SIZE}",
                tables.len()
            )));
        }
        let header = PackageHeader::read(&tables[..HEADER_SIZE as usize])?;
        let Some(chunk) = header.range_chunks() else {
            return Err(bad(
                "the package has no range chunks: fetch it whole, or cook it for web-client".into(),
            ));
        };
        if header.table_len() > len || (tables.len() as u64) < header.table_len() {
            return Err(bad(format!(
                "its tables end at {} of {len} bytes, and {} are given",
                header.table_len(),
                tables.len()
            )));
        }
        // The length comes from the server, so it is bounded by what the tables claim: the
        // last block's end, the file's end but for the last chunk's padding at most. A length
        // a broken or hostile server makes up would otherwise ask for chunks without end.
        let data_end = Self::last_block_end(&header, &tables)
            .ok_or_else(|| bad("its block table does not fit in its tables".into()))?;
        let chunk = u64::from(chunk);
        let padded = (data_end - header.data_off)
            .div_ceil(chunk)
            .saturating_mul(chunk)
            .saturating_add(header.data_off);
        if len < data_end || len > padded {
            return Err(bad(format!(
                "the server gives its length as {len} bytes, but its blocks end at {data_end}"
            )));
        }
        Ok(Self {
            name: name.to_string(),
            len,
            data_end,
            header,
            chunk,
            tables,
            fetcher,
            limits: RangedLimits::default(),
            pin: None,
            chunks: Mutex::new(Chunks::default()),
        })
    }

    /// The same package held and fetched within `limits` (IO-21).
    pub fn with_limits(mut self, limits: RangedLimits) -> Self {
        self.limits = RangedLimits {
            max_fetches: limits.max_fetches.max(1),
            ..limits
        };
        self
    }

    pub fn limits(&self) -> RangedLimits {
        self.limits
    }

    /// The same package pinned to `digest` (IO-24): [`crate::PackageReader::from_ranged`] checks
    /// it from the tables held here, before it returns and before any chunk past them is
    /// fetched, so every reader made from these bytes is of the pinned package or fails with
    /// [`IoError::WrongPackage`].
    pub fn with_pin(mut self, digest: PackageDigest) -> Self {
        self.pin = Some(digest);
        self
    }

    /// The digest these bytes are pinned to, if any.
    pub fn pin(&self) -> Option<PackageDigest> {
        self.pin
    }

    /// The end of the last block, as the tables say: `data_off..data_end()` is every block.
    pub fn data_end(&self) -> u64 {
        self.data_end
    }

    /// Blocks follow each other in the file, so the last block table entry ends the data.
    fn last_block_end(header: &PackageHeader, tables: &[u8]) -> Option<u64> {
        const BLOCK_ENTRY: u64 = 24;
        let Some(last) = header.block_count.checked_sub(1) else {
            return Some(header.data_off);
        };
        let at = header
            .block_off
            .checked_add(u64::from(last).checked_mul(BLOCK_ENTRY)?)?;
        let entry = tables.get(usize::try_from(at).ok()?..usize::try_from(at + 12).ok()?)?;
        let offset = u64::from_le_bytes(entry[..8].try_into().ok()?);
        let csize = u32::from_le_bytes(entry[8..12].try_into().ok()?);
        offset
            .checked_add(u64::from(csize))
            .filter(|end| *end >= header.data_off)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn header(&self) -> &PackageHeader {
        &self.header
    }

    fn lock(&self) -> MutexGuard<'_, Chunks> {
        self.chunks.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The bytes of a fetch that finished: `start` is the range's start as
    /// [`RangeFetcher::fetch`] was given it. Bytes for a chunk not asked for, or of the wrong
    /// length, are dropped as a failed fetch.
    pub fn deliver(&self, start: u64, result: Result<Vec<u8>, String>) {
        let Some(index) = start
            .checked_sub(self.header.data_off)
            .filter(|offset| offset % self.chunk == 0)
            .map(|offset| offset / self.chunk)
        else {
            return;
        };
        let expected = self
            .header
            .chunk_range(index, self.len)
            .map_or(0, |range| range.end - range.start);
        let mut chunks = self.lock();
        if !chunks.asked.remove(&index) {
            return;
        }
        chunks.in_flight_bytes = chunks.in_flight_bytes.saturating_sub(expected);
        match result {
            Ok(bytes) if bytes.len() as u64 == expected => {
                chunks.fetched_bytes += expected;
                chunks.failed.remove(&index);
                let stamp = chunks.tick();
                chunks.have.insert(index, (Arc::from(bytes), stamp));
                chunks.lru.insert(stamp, index);
                self.evict(&mut chunks);
            }
            Ok(bytes) => {
                chunks.failed.insert(
                    index,
                    format!(
                        "chunk {index} came back {} bytes, not {expected}",
                        bytes.len()
                    ),
                );
            }
            Err(why) => {
                chunks.failed.insert(index, why);
            }
        }
    }

    /// Asks for every chunk of the file bytes `offset..offset + len` that is not in or asked
    /// for, at most [`RangedLimits::max_fetches`] outstanding. True when all of them are in. It
    /// keeps nothing from being dropped: a caller that waits for the bytes uses [`Self::ready`].
    pub fn want(&self, offset: u64, len: u64) -> bool {
        self.want_and_wait(offset, len, false)
    }

    /// [`Self::want`]; and when not all are in and `wait` is set, the range is kept from being
    /// dropped (a waiting read's hold), registered under the same lock before any fetch starts,
    /// so no delivery can drop a chunk of it first.
    fn want_and_wait(&self, offset: u64, len: u64, wait: bool) -> bool {
        let Some(range) = self.header.chunks_for(offset, len) else {
            return true;
        };
        let mut start = Vec::new();
        let all_in = {
            let mut chunks = self.lock();
            let mut all_in = true;
            for index in range {
                if chunks.have.contains_key(&index) {
                    chunks.touch(index);
                    continue;
                }
                all_in = false;
                if chunks.asked.contains(&index) || chunks.asked.len() >= self.limits.max_fetches {
                    // Asked for already, or asked for by a later call once fetches finish.
                    continue;
                }
                let Some(bytes) = self.header.chunk_range(index, self.len) else {
                    continue;
                };
                chunks.asked.insert(index);
                chunks.in_flight_bytes += bytes.end - bytes.start;
                chunks.fetches += 1;
                start.push(bytes);
            }
            if wait && !all_in {
                self.hold(&mut chunks, offset, len);
            }
            all_in
        };
        // Outside the lock: a fetcher may deliver at once.
        for bytes in start {
            self.fetcher.fetch(bytes);
        }
        all_in
    }

    /// Takes the reason the last fetch of a chunk of `offset..offset + len` failed, if one did:
    /// the next ask fetches it again.
    fn take_failure(&self, offset: u64, len: u64) -> Option<String> {
        let range = self.header.chunks_for(offset, len)?;
        let mut chunks = self.lock();
        let mut why = None;
        for index in range {
            if let Some(failed) = chunks.failed.remove(&index) {
                why.get_or_insert(failed);
            }
        }
        if why.is_some() {
            // The read fails, so it stops keeping its chunks (IO-21 review F3).
            self.release(&mut chunks, offset, len);
        }
        why
    }

    /// Whether the bytes `offset..offset + len` can be read now. A chunk whose last fetch failed
    /// fails this read with why, and the next read asks for it again; a chunk not in is asked
    /// for, the read keeps the range's chunks from being dropped until it reads them, and is
    /// [`IoError::Pending`].
    pub fn ready(&self, offset: u64, len: u64) -> Result<(), IoError> {
        if let Some(why) = self.take_failure(offset, len) {
            return Err(IoError::Read {
                path: self.name.clone(),
                message: why,
            });
        }
        if self.want_and_wait(offset, len, true) {
            Ok(())
        } else {
            Err(IoError::Pending {
                package: self.name.clone(),
                bytes: len,
            })
        }
    }

    /// Asks for the bytes `offset..offset + len` as [`Self::want`] does, keeping nothing from
    /// being dropped, but fails with why when a chunk's last fetch failed. True when all are
    /// in. A start set is brought in with it (`Content::fetch_start`).
    pub fn prefetch(&self, offset: u64, len: u64) -> Result<bool, IoError> {
        if let Some(why) = self.take_failure(offset, len) {
            return Err(IoError::Read {
                path: self.name.clone(),
                message: why,
            });
        }
        Ok(self.want(offset, len))
    }

    /// Keeps the chunks of `offset..offset + len` from being dropped, as of this frame.
    fn hold(&self, chunks: &mut Chunks, offset: u64, len: u64) {
        let frame = chunks.frame;
        if chunks.waiting.insert((offset, len), frame).is_none() {
            for index in self.header.chunks_for(offset, len).into_iter().flatten() {
                *chunks.held.entry(index).or_insert(0) += 1;
            }
        }
    }

    /// Stops keeping the chunks of a range a read waited for.
    fn release(&self, chunks: &mut Chunks, offset: u64, len: u64) {
        if chunks.waiting.remove(&(offset, len)).is_some() {
            self.unhold(chunks, offset, len);
        }
    }

    fn unhold(&self, chunks: &mut Chunks, offset: u64, len: u64) {
        for index in self.header.chunks_for(offset, len).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Occupied(mut count) =
                chunks.held.entry(index)
            {
                *count.get_mut() -= 1;
                if *count.get() == 0 {
                    count.remove();
                }
            }
        }
    }

    /// Ends a frame: a read that has not asked for its range for [`WAIT_HOLD_FRAMES`] frames (a
    /// cancelled one) stops keeping its chunks, and the chunks held are brought within the
    /// budget. [`crate::Io::pump`] calls it.
    pub fn end_frame(&self) {
        let mut chunks = self.lock();
        chunks.frame += 1;
        let frame = chunks.frame;
        let expired: Vec<(u64, u64)> = chunks
            .waiting
            .iter()
            .filter(|(_, asked)| frame - **asked > WAIT_HOLD_FRAMES)
            .map(|(range, _)| *range)
            .collect();
        for (offset, len) in expired {
            self.release(&mut chunks, offset, len);
        }
        self.evict(&mut chunks);
    }

    /// Drops chunks, least recently used first, until those held fit the budget; chunks a
    /// waiting read needs are kept, past the budget if they must be. It walks the oldest
    /// chunks only as far as it must.
    fn evict(&self, chunks: &mut Chunks) {
        let budget = self.limits.budget_bytes;
        if budget == 0 || chunks.fetched_bytes <= budget {
            return;
        }
        let mut over = chunks.fetched_bytes - budget;
        let mut victims = Vec::new();
        for (&stamp, &index) in &chunks.lru {
            if over == 0 {
                break;
            }
            if chunks.held.contains_key(&index) {
                continue;
            }
            let bytes = chunks.have.get(&index).map_or(0, |(b, _)| b.len() as u64);
            over = over.saturating_sub(bytes);
            victims.push((stamp, index));
        }
        for (stamp, index) in victims {
            chunks.lru.remove(&stamp);
            if let Some((bytes, _)) = chunks.have.remove(&index) {
                chunks.fetched_bytes = chunks.fetched_bytes.saturating_sub(bytes.len() as u64);
                chunks.evictions += 1;
            }
        }
    }

    /// Whether every chunk of `offset..offset + len` is in, without asking for any.
    pub fn has(&self, offset: u64, len: u64) -> bool {
        let Some(range) = self.header.chunks_for(offset, len) else {
            return true;
        };
        let chunks = self.lock();
        range
            .into_iter()
            .all(|index| chunks.have.contains_key(&index))
    }

    /// Drops the chunks holding `offset..offset + len`, so the next read fetches them again: a
    /// block in them failed its hash check. The read had copied its span before checking it, and
    /// so had already stopped keeping its chunks.
    pub fn forget(&self, offset: u64, len: u64) {
        let Some(range) = self.header.chunks_for(offset, len) else {
            return;
        };
        let mut chunks = self.lock();
        for index in range {
            if let Some((bytes, stamp)) = chunks.have.remove(&index) {
                chunks.lru.remove(&stamp);
                chunks.fetched_bytes = chunks.fetched_bytes.saturating_sub(bytes.len() as u64);
            }
        }
    }

    pub fn stats(&self) -> RangedStats {
        let chunks = self.lock();
        RangedStats {
            bytes_in_flight: chunks.in_flight_bytes,
            bytes_fetched: chunks.fetched_bytes,
            chunks_in: chunks.have.len() as u64,
            fetches: chunks.fetches,
            bytes_budget: self.limits.budget_bytes,
            evictions: chunks.evictions,
        }
    }

    /// The bytes `offset..offset + len`: from the tables, or from chunks that are in. A range
    /// with a chunk not in asks for it and fails with [`IoError::Pending`]; one whose last
    /// fetch failed fails with that reason (and asks again).
    pub(crate) fn bytes_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, IoError> {
        let end = offset
            .checked_add(len)
            .filter(|end| *end <= self.len)
            .ok_or_else(|| IoError::Package(format!("{}: read past the end", self.name)))?;
        if end <= self.tables.len() as u64 {
            return Ok(self.tables[offset as usize..end as usize].to_vec());
        }
        if offset < self.header.data_off {
            return Err(IoError::Package(format!(
                "{}: a read across the tables' end",
                self.name
            )));
        }
        // Copied under one lock when every chunk is in, so none is dropped between the check
        // and the copy; otherwise asked for (or failed) as `ready` says, and copied once in.
        if let Some(out) = self.copy_in(offset, end) {
            return Ok(out);
        }
        self.ready(offset, len)?;
        // Dropped since `ready` (evicted, or a block in it failed its hash on another thread).
        self.copy_in(offset, end).ok_or_else(|| IoError::Pending {
            package: self.name.clone(),
            bytes: len,
        })
    }

    /// The data bytes `offset..end` when every chunk of them is in, marking them used; and a
    /// read that waited for them stops keeping them (dropped at the next arrival or frame end).
    fn copy_in(&self, offset: u64, end: u64) -> Option<Vec<u8>> {
        let mut chunks = self.lock();
        let first = (offset - self.header.data_off) / self.chunk;
        let last = (end - 1 - self.header.data_off) / self.chunk;
        if !(first..=last).all(|index| chunks.have.contains_key(&index)) {
            return None;
        }
        let mut out = Vec::with_capacity((end - offset) as usize);
        let mut at = offset;
        while at < end {
            let index = (at - self.header.data_off) / self.chunk;
            let chunk_start = self.header.data_off + index * self.chunk;
            chunks.touch(index);
            let bytes = &chunks.have.get(&index)?.0;
            let from = (at - chunk_start) as usize;
            let to = ((end - chunk_start) as usize).min(bytes.len());
            if to <= from {
                return None;
            }
            out.extend_from_slice(&bytes[from..to]);
            at = chunk_start + to as u64;
        }
        self.release(&mut chunks, offset, end - offset);
        Some(out)
    }
}

impl Chunks {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Marks chunk `index`, which is in, as just used.
    fn touch(&mut self, index: u64) {
        let stamp = self.tick();
        if let Some((_, used)) = self.have.get_mut(&index) {
            let old = std::mem::replace(used, stamp);
            self.lru.remove(&old);
            self.lru.insert(stamp, index);
        }
    }
}

/// The package path of the dependency index a package with range chunks carries (IO-17).
pub const DEPENDENCY_INDEX: &str = "euc/dependencies";
/// The dependency index's asset type.
pub const DEPENDENCY_INDEX_TYPE: &str = "euc.dependencies";

/// For each content path in a package with range chunks, every asset the path needs: its own
/// asset and sub-assets and those of its hard dependencies, as the cook recorded them. A browser
/// fetches a start set with it (`Content::fetch_start`) so a named asset never arrives without what it needs (IO-17).
///
/// It also carries the cook's start set (IO-20): every asset the closure of the cook's start
/// content (`cook.start_content`) cooked to, which a browser fetches first when the game names no
/// start content of its own.
///
/// Encoded little-endian: a `u32` count of paths, then per path a `u32` length, its UTF-8
/// bytes, a `u32` count of ids and 16 bytes per id. Paths and ids are sorted. When the start set
/// is not empty, a trailer follows: a `u32` count of ids and 16 bytes per id, sorted. An index
/// without a start set has no trailer, so its bytes are as before IO-20; a reader from before
/// IO-20 refuses an index with one (a client ships with its package).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DependencyIndex {
    pub assets: BTreeMap<String, Vec<AssetId>>,
    /// The cook's start set, sorted; empty when the cook named no start content.
    pub start: Vec<AssetId>,
}

impl DependencyIndex {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(self.assets.len() as u32).to_le_bytes());
        for (path, ids) in &self.assets {
            out.extend_from_slice(&(path.len() as u32).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(&(ids.len() as u32).to_le_bytes());
            for id in ids {
                out.extend_from_slice(&id.to_bytes());
            }
        }
        if !self.start.is_empty() {
            out.extend_from_slice(&(self.start.len() as u32).to_le_bytes());
            for id in &self.start {
                out.extend_from_slice(&id.to_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, IoError> {
        struct Reader<'a>(&'a [u8]);
        impl<'a> Reader<'a> {
            fn take(&mut self, n: usize) -> Option<&'a [u8]> {
                (n <= self.0.len()).then(|| {
                    let (head, rest) = self.0.split_at(n);
                    self.0 = rest;
                    head
                })
            }
            fn u32(&mut self) -> Option<usize> {
                self.take(4)
                    .map(|b| u32::from_le_bytes(b.try_into().expect("4")) as usize)
            }
        }
        let parse = || -> Option<Self> {
            let mut reader = Reader(bytes);
            let ids = |reader: &mut Reader| -> Option<Vec<AssetId>> {
                let count = reader.u32()?;
                let ids = reader.take(count.checked_mul(16)?)?;
                Some(
                    ids.as_chunks::<16>()
                        .0
                        .iter()
                        .map(|id| AssetId::from_bytes(*id))
                        .collect(),
                )
            };
            let mut assets = BTreeMap::new();
            for _ in 0..reader.u32()? {
                let len = reader.u32()?;
                let path = std::str::from_utf8(reader.take(len)?).ok()?.to_owned();
                assets.insert(path, ids(&mut reader)?);
            }
            // The start set's trailer, when there is one (IO-20): exactly one, never empty.
            let start = if reader.0.is_empty() {
                Vec::new()
            } else {
                let start = ids(&mut reader)?;
                if start.is_empty() {
                    return None;
                }
                start
            };
            reader.0.is_empty().then_some(Self { assets, start })
        };
        parse().ok_or_else(|| {
            IoError::Package(format!("{DEPENDENCY_INDEX}: malformed dependency index"))
        })
    }
}
