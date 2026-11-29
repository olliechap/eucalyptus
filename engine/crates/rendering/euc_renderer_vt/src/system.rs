//! The virtual texture system: feedback in, page requests out, arrivals into atlas slots.
//!
//! [`VirtualTextureSystem::update`] runs once a frame on the CPU and never waits. It reads the
//! feedback that has landed, touches every resident page asked for and its ancestors, ranks the
//! missing pages, asks a [`PageSource`] for them, and places what has arrived in atlas slots,
//! evicting the least recently used. Its result, a [`VtFrame`], is the page bytes to write into
//! the atlas and the page table rows to write into the indirection textures. For a fixed
//! feedback stream and a fixed arrival stream every decision is the same, whatever order the
//! source hands arrivals over in.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use euc_io::IoPriority;
use euc_reflect::settings::SettingValue;

use crate::cache::PageCache;
use crate::feedback::analyse_feedback;
use crate::format::{VtHeader, VtPageFormat};
use crate::layout::{PageKey, VirtualTextureId, VtLayout, VT_BORDER};
use crate::table::{DirtyRect, PageTable};
use crate::VtError;

pub const FEEDBACK_SCALE: &str = "r.vt.feedback_scale";
pub const ATLAS_SIZE: &str = "r.vt.atlas_size";
pub const PAGE_SIZE: &str = "r.vt.page_size";
pub const MAX_UPLOADS_PER_FRAME: &str = "r.vt.max_uploads_per_frame";
pub const MAX_REQUESTS_IN_FLIGHT: &str = "r.vt.max_requests_in_flight";

/// Mips 0 and 1 are "near": their requests are `Visible` and due in 2 frames, and the page
/// latency budget row is measured on them.
pub const NEAR_MIPS: u8 = 2;
/// Frames a near page's read is given.
pub const NEAR_DEADLINE_FRAMES: u32 = 2;
/// Frames any other page's read is given.
pub const FAR_DEADLINE_FRAMES: u32 = 8;
/// A request no feedback has asked for in this many frames is cancelled.
pub const STALE_FRAMES: u64 = 30;
/// Frames before a page whose read failed is asked for again.
pub const RETRY_FRAMES: u64 = 60;
/// Latency histogram buckets, in frames; the last holds everything longer.
pub const LATENCY_BUCKETS: usize = 32;

/// Virtual texturing settings (`r.vt.*`). Missing or malformed values keep the defaults.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VtSettings {
    /// `r.vt.feedback_scale`: the feedback target is the view divided by this.
    pub feedback_scale: u32,
    /// `r.vt.atlas_size`: texels a side of each physical atlas.
    pub atlas_size: u32,
    /// `r.vt.page_size`: texels a page side before its border. Textures cooked with another
    /// page size are refused.
    pub page_size: u32,
    /// `r.vt.max_uploads_per_frame`.
    pub max_uploads_per_frame: u32,
    /// `r.vt.max_requests_in_flight`.
    pub max_requests_in_flight: u32,
}

impl Default for VtSettings {
    fn default() -> Self {
        Self {
            feedback_scale: 16,
            atlas_size: 8192,
            page_size: 128,
            max_uploads_per_frame: 32,
            max_requests_in_flight: 64,
        }
    }
}

impl VtSettings {
    /// Reads every key through `lookup`.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let int = |key: &str, min: f64, max: f64| {
            lookup(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max) as u32)
        };
        if let Some(v) = int(FEEDBACK_SCALE, 4.0, 64.0) {
            s.feedback_scale = v;
        }
        if let Some(v) = int(ATLAS_SIZE, 2048.0, 16384.0) {
            s.atlas_size = v;
        }
        if let Some(v) = int(PAGE_SIZE, 64.0, 256.0) {
            // A power of two: the layout needs one.
            s.page_size = 1 << (31 - v.leading_zeros());
        }
        if let Some(v) = int(MAX_UPLOADS_PER_FRAME, 1.0, 256.0) {
            s.max_uploads_per_frame = v;
        }
        if let Some(v) = int(MAX_REQUESTS_IN_FLIGHT, 1.0, 1024.0) {
            s.max_requests_in_flight = v;
        }
        s
    }

    /// Texels a slot takes: a page and its border.
    pub fn slot_texels(&self) -> u32 {
        self.page_size + 2 * VT_BORDER
    }

    /// Slots along a side of the atlas.
    pub fn slots_per_side(&self) -> u32 {
        (self.atlas_size / self.slot_texels()).min(256)
    }

    pub fn slots(&self) -> u32 {
        self.slots_per_side() * self.slots_per_side()
    }
}

/// Where pages come from: the IO service ([`crate::IoPageSource`]), or a model in tests.
pub trait PageSource {
    /// Starts reading a page. `deadline_frames` is how soon it is wanted.
    fn request(&mut self, key: PageKey, priority: IoPriority, deadline_frames: u32);
    /// Stops reading a page that is no longer wanted. A page that arrives anyway is used.
    fn cancel(&mut self, key: PageKey);
    /// Hands over the pages that have arrived since the last call, in any order. Never waits.
    fn poll(&mut self, out: &mut Vec<PageArrival>);
}

/// A page read that finished.
#[derive(Clone, Debug)]
pub struct PageArrival {
    pub key: PageKey,
    pub bytes: Result<Vec<u8>, VtError>,
}

/// A page to write into the atlas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageUpload {
    pub key: PageKey,
    pub slot: u16,
    /// The page with its border: `slot_texels²` RGBA8 texels, rows in order.
    pub bytes: Vec<u8>,
}

/// Page table entries to write into a texture's indirection texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableUpload {
    pub vt: VirtualTextureId,
    pub rect: DirtyRect,
    pub words: Vec<u32>,
}

/// What one [`VirtualTextureSystem::update`] decided.
#[derive(Clone, Debug, Default)]
pub struct VtFrame {
    pub frame: u64,
    pub uploads: Vec<PageUpload>,
    pub tables: Vec<TableUpload>,
    pub evicted: Vec<PageKey>,
    /// Pages asked of the source this frame, in the order asked.
    pub requested: Vec<PageKey>,
    pub cancelled: Vec<PageKey>,
}

/// Counters. Totals run from the system's creation; the rest describe the last update.
#[derive(Clone, Debug, Default)]
pub struct VtStats {
    pub frames: u64,
    pub feedback_frames: u64,
    /// Frames between the feedback last read and the frame that read it.
    pub feedback_age: u64,
    /// Distinct pages the last feedback asked for.
    pub pages_asked: usize,
    pub resident: usize,
    pub in_flight: usize,
    /// Arrived pages waiting for an upload slot in a later frame.
    pub waiting: usize,
    pub requested_total: u64,
    pub uploaded_total: u64,
    pub evicted_total: u64,
    pub cancelled_total: u64,
    pub failed_total: u64,
    /// Feedback words naming no texture or page this system has.
    pub dropped_total: u64,
    /// Arrivals that found every slot in use this frame.
    pub atlas_full_total: u64,
    /// Request-to-resident frames of near pages ([`NEAR_MIPS`]): `vt.page_latency_frames`.
    pub near_latency: [u64; LATENCY_BUCKETS],
    /// The same for every other page.
    pub far_latency: [u64; LATENCY_BUCKETS],
    /// How many mips coarser than asked the last feedback's pixels sample, by pixel count;
    /// a texture with nothing resident counts as all its mips.
    pub fallback: [u64; 16],
    /// Frames whose feedback had a pixel sampling more than 2 mips coarser than it asked:
    /// `vt.fallback_frames`.
    pub fallback_frames: u64,
}

impl VtStats {
    /// The `p`th percentile (0 to 1) of a latency histogram, in frames.
    pub fn percentile(histogram: &[u64; LATENCY_BUCKETS], p: f64) -> Option<u32> {
        let total: u64 = histogram.iter().sum();
        if total == 0 {
            return None;
        }
        let rank = ((total as f64) * p).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (frames, count) in histogram.iter().enumerate() {
            seen += count;
            if seen >= rank {
                return Some(frames as u32);
            }
        }
        Some(LATENCY_BUCKETS as u32 - 1)
    }

    /// The coarsest fallback in the last feedback, in mips.
    pub fn worst_fallback(&self) -> u8 {
        self.fallback
            .iter()
            .rposition(|&n| n > 0)
            .map_or(0, |m| m as u8)
    }
}

/// Request order: a top-mip page first, then coarser mips, then more pixels, then key. Coarse
/// first closes the gap between what is shown and what is asked for fastest, a mip at a time
/// over the widest area; a page's ancestors are few, so its own read follows soon after.
type Rank = (Reverse<bool>, Reverse<u8>, Reverse<u32>, PageKey);

#[derive(Clone, Copy, Debug)]
struct InFlight {
    asked: u64,
    wanted: u64,
    rank: Rank,
    critical: bool,
}

#[derive(Clone, Debug)]
struct Waiting {
    asked: u64,
    bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
struct Texture {
    header: VtHeader,
    table: PageTable,
}

/// Every virtual texture's page table, the shared page cache and the request queue.
pub struct VirtualTextureSystem {
    settings: VtSettings,
    format: VtPageFormat,
    cache: PageCache,
    textures: BTreeMap<VirtualTextureId, Texture>,
    next_id: u32,
    feedback: Vec<(u64, Vec<u32>)>,
    in_flight: BTreeMap<PageKey, InFlight>,
    waiting: BTreeMap<Rank, Waiting>,
    retry_after: BTreeMap<PageKey, u64>,
    to_cancel: BTreeSet<PageKey>,
    frame: VtFrame,
    stats: VtStats,
    scratch_words: Vec<u64>,
    scratch_asked: Vec<(PageKey, u32)>,
    arrivals: Vec<PageArrival>,
}

impl VirtualTextureSystem {
    /// A system over one atlas of `format` pages. A renderer keeps one per page format.
    pub fn new(settings: VtSettings, format: VtPageFormat) -> Self {
        Self {
            cache: PageCache::new(settings.slots()),
            settings,
            format,
            textures: BTreeMap::new(),
            next_id: 0,
            feedback: Vec::new(),
            in_flight: BTreeMap::new(),
            waiting: BTreeMap::new(),
            retry_after: BTreeMap::new(),
            to_cancel: BTreeSet::new(),
            frame: VtFrame::default(),
            stats: VtStats::default(),
            scratch_words: Vec::new(),
            scratch_asked: Vec::new(),
            arrivals: Vec::new(),
        }
    }

    pub fn settings(&self) -> &VtSettings {
        &self.settings
    }

    pub fn format(&self) -> VtPageFormat {
        self.format
    }

    /// Adds a cooked texture. Its top mip is asked for at once, as `Critical`, and stays
    /// resident. Refused when its pages are not the atlas's page size or format.
    pub fn add(&mut self, header: &VtHeader) -> Result<VirtualTextureId, VtError> {
        if header.format != self.format {
            return Err(VtError::Layout(format!(
                "a {:?} texture in the {:?} atlas",
                header.format, self.format
            )));
        }
        let layout = header.layout;
        if layout.page_texels != self.settings.page_size || layout.border != VT_BORDER {
            return Err(VtError::Layout(format!(
                "pages of {} with a border of {}; this atlas holds {} with {}",
                layout.page_texels, layout.border, self.settings.page_size, VT_BORDER
            )));
        }
        let (px, py) = layout.pages(layout.top_mip());
        if px * py * 2 > self.cache.capacity() {
            return Err(VtError::Layout(format!(
                "a top mip of {} pages needs more of the atlas's {} slots",
                px * py,
                self.cache.capacity()
            )));
        }
        let id = VirtualTextureId(self.next_id);
        self.next_id += 1;
        self.textures.insert(
            id,
            Texture {
                header: *header,
                table: PageTable::new(layout),
            },
        );
        Ok(id)
    }

    /// Removes a texture: its pages leave the atlas and its reads are cancelled next update.
    pub fn remove(&mut self, id: VirtualTextureId) {
        if self.textures.remove(&id).is_none() {
            return;
        }
        self.cache.remove_texture(id);
        let keys: Vec<PageKey> = self
            .in_flight
            .keys()
            .filter(|k| k.vt == id)
            .copied()
            .collect();
        for key in keys {
            self.in_flight.remove(&key);
            self.to_cancel.insert(key);
        }
        self.waiting.retain(|rank, _| rank.3.vt != id);
        self.retry_after.retain(|k, _| k.vt != id);
    }

    pub fn header(&self, id: VirtualTextureId) -> Option<&VtHeader> {
        self.textures.get(&id).map(|t| &t.header)
    }

    pub fn table(&self, id: VirtualTextureId) -> Option<&PageTable> {
        self.textures.get(&id).map(|t| &t.table)
    }

    pub fn textures(&self) -> impl Iterator<Item = VirtualTextureId> + '_ {
        self.textures.keys().copied()
    }

    /// Hands over a frame of feedback words as read back. Several may be queued between
    /// updates; the next update reads them all.
    pub fn submit_feedback(&mut self, frame: u64, words: &[u32]) {
        self.feedback.push((frame, words.to_vec()));
    }

    pub fn stats(&self) -> &VtStats {
        &self.stats
    }

    /// The last update's result.
    pub fn last_frame(&self) -> &VtFrame {
        &self.frame
    }

    /// A hash of what is resident where and what is being read: equal for equal decisions.
    pub fn residency_hash(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: u64| {
            for b in v.to_le_bytes() {
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        let word = |k: PageKey| {
            (u64::from(k.vt.0) << 40)
                | (u64::from(k.mip) << 32)
                | (u64::from(k.y) << 16)
                | u64::from(k.x)
        };
        for (key, slot) in self.cache.iter() {
            mix(word(key));
            mix(u64::from(slot));
        }
        mix(u64::MAX);
        for key in self.in_flight.keys() {
            mix(word(*key));
        }
        hash
    }

    /// One frame: read feedback, ask for missing pages, place arrived ones. Never waits.
    pub fn update(&mut self, frame: u64, source: &mut dyn PageSource) -> &VtFrame {
        self.frame = VtFrame {
            frame,
            ..VtFrame::default()
        };
        self.stats.frames += 1;
        for key in std::mem::take(&mut self.to_cancel) {
            source.cancel(key);
            self.frame.cancelled.push(key);
            self.stats.cancelled_total += 1;
        }

        // 1. Feedback: every page asked for, with its pixel count.
        let mut asked: BTreeMap<PageKey, u32> = BTreeMap::new();
        let feedback = std::mem::take(&mut self.feedback);
        for (fb_frame, words) in &feedback {
            analyse_feedback(words, &mut self.scratch_words, &mut self.scratch_asked);
            for &(key, count) in &self.scratch_asked {
                match self.textures.get(&key.vt) {
                    Some(t) if t.header.layout.contains(key) => {
                        *asked.entry(key).or_insert(0) += count;
                    }
                    _ => self.stats.dropped_total += u64::from(count),
                }
            }
            self.stats.feedback_frames += 1;
            self.stats.feedback_age = frame.saturating_sub(*fb_frame);
        }
        self.stats.pages_asked = asked.len();

        // 2. Touch what is resident along each chain; rank what is missing.
        let mut candidates: BTreeMap<PageKey, (u8, u32)> = BTreeMap::new();
        for (&key, &count) in &asked {
            let table = &self.textures[&key.vt].table;
            let top = table.layout().top_mip();
            let mut k = key;
            loop {
                if !self.cache.touch(k, frame) {
                    let resolved = table.resolved_mip(k.mip, k.x.into(), k.y.into());
                    let error = resolved - k.mip;
                    let c = candidates.entry(k).or_insert((error, 0));
                    c.1 = c.1.saturating_add(count);
                    if let Some(f) = self.in_flight.get_mut(&k) {
                        f.wanted = frame;
                    }
                }
                if k.mip == top {
                    break;
                }
                k = k.parent();
            }
        }
        // The top mip of every texture is always wanted.
        for (&vt, t) in &self.textures {
            let layout = t.header.layout;
            let top = layout.top_mip();
            let (px, py) = layout.pages(top);
            for y in 0..py {
                for x in 0..px {
                    let k = PageKey::new(vt, top, x, y);
                    if !self.cache.touch(k, frame) {
                        candidates.entry(k).or_insert((layout.mips() - top, 0));
                        if let Some(f) = self.in_flight.get_mut(&k) {
                            f.wanted = frame;
                        }
                    }
                }
            }
        }

        // 3. Cancel reads nothing has wanted for a while.
        let stale: Vec<PageKey> = self
            .in_flight
            .iter()
            .filter(|(_, f)| !f.critical && f.wanted + STALE_FRAMES < frame)
            .map(|(k, _)| *k)
            .collect();
        for key in stale {
            self.in_flight.remove(&key);
            source.cancel(key);
            self.frame.cancelled.push(key);
            self.stats.cancelled_total += 1;
        }

        // 4. Ask for the best-ranked missing pages, up to the in-flight cap.
        self.retry_after.retain(|_, after| *after > frame);
        let waiting: BTreeSet<PageKey> = self.waiting.keys().map(|r| r.3).collect();
        let mut ranked: Vec<(Rank, u8)> = candidates
            .iter()
            .filter(|(k, _)| {
                !self.in_flight.contains_key(k)
                    && !self.retry_after.contains_key(k)
                    && !waiting.contains(k)
            })
            .map(|(k, &(error, count))| {
                let top = k.mip == self.textures[&k.vt].header.layout.top_mip();
                ((Reverse(top), Reverse(k.mip), Reverse(count), *k), error)
            })
            .collect();
        ranked.sort_unstable();
        let room =
            (self.settings.max_requests_in_flight as usize).saturating_sub(self.in_flight.len());
        for (rank, error) in ranked.into_iter().take(room) {
            let key = rank.3;
            let critical = rank.0 .0;
            let priority = if critical {
                IoPriority::Critical
            } else if key.mip < NEAR_MIPS || error >= 3 {
                IoPriority::Visible
            } else {
                IoPriority::Near
            };
            let deadline = if key.mip < NEAR_MIPS {
                NEAR_DEADLINE_FRAMES
            } else {
                FAR_DEADLINE_FRAMES
            };
            source.request(key, priority, deadline);
            self.in_flight.insert(
                key,
                InFlight {
                    asked: frame,
                    wanted: frame,
                    rank,
                    critical,
                },
            );
            self.frame.requested.push(key);
            self.stats.requested_total += 1;
        }

        // 5. Take arrivals; they wait in rank order for an upload slot.
        self.arrivals.clear();
        source.poll(&mut self.arrivals);
        for arrival in self.arrivals.drain(..) {
            let key = arrival.key;
            let Some(flight) = self.in_flight.remove(&key) else {
                // Cancelled, or its texture removed: not asked for any more.
                continue;
            };
            let Some(texture) = self.textures.get(&key.vt) else {
                continue;
            };
            let expected = texture.header.layout.page_bytes();
            match arrival.bytes {
                Ok(bytes) if bytes.len() == expected => {
                    self.waiting.insert(
                        flight.rank,
                        Waiting {
                            asked: flight.asked,
                            bytes,
                        },
                    );
                }
                _ => {
                    self.stats.failed_total += 1;
                    self.retry_after.insert(key, frame + RETRY_FRAMES);
                }
            }
        }

        // 6. Place up to the upload cap.
        let mut placed = 0;
        while placed < self.settings.max_uploads_per_frame {
            let Some((&rank, _)) = self.waiting.first_key_value() else {
                break;
            };
            let key = rank.3;
            let Some(spot) = self.cache.insert(key, frame, rank.0 .0) else {
                self.stats.atlas_full_total += 1;
                break;
            };
            let waiting = self.waiting.remove(&rank).expect("first entry");
            if let Some(victim) = spot.evicted {
                if let Some(t) = self.textures.get_mut(&victim.vt) {
                    t.table
                        .set(victim.mip, victim.x.into(), victim.y.into(), None);
                }
                self.frame.evicted.push(victim);
                self.stats.evicted_total += 1;
            }
            let texture = self.textures.get_mut(&key.vt).expect("checked on arrival");
            texture
                .table
                .set(key.mip, key.x.into(), key.y.into(), Some(spot.slot));
            let latency = ((frame - waiting.asked) as usize).min(LATENCY_BUCKETS - 1);
            if key.mip < NEAR_MIPS {
                self.stats.near_latency[latency] += 1;
            } else {
                self.stats.far_latency[latency] += 1;
            }
            self.frame.uploads.push(PageUpload {
                key,
                slot: spot.slot,
                bytes: waiting.bytes,
            });
            self.stats.uploaded_total += 1;
            placed += 1;
        }

        // 7. Table rows that changed.
        for (&vt, texture) in &mut self.textures {
            for rect in texture.table.take_dirty() {
                let words = texture.table.rect_words(&rect);
                self.frame.tables.push(TableUpload { vt, rect, words });
            }
        }

        // 8. What the feedback's pixels sample now.
        if !feedback.is_empty() {
            self.stats.fallback = [0; 16];
            for (&key, &count) in &asked {
                let table = &self.textures[&key.vt].table;
                let gap = table.resolved_mip(key.mip, key.x.into(), key.y.into()) - key.mip;
                self.stats.fallback[usize::from(gap).min(15)] += u64::from(count);
            }
            if self.stats.worst_fallback() > 2 {
                self.stats.fallback_frames += 1;
            }
        }
        self.stats.resident = self.cache.len();
        self.stats.in_flight = self.in_flight.len();
        self.stats.waiting = self.waiting.len();
        &self.frame
    }

    /// The layout of a texture.
    pub fn layout(&self, id: VirtualTextureId) -> Option<VtLayout> {
        self.header(id).map(|h| h.layout)
    }

    /// The slot a page is resident in.
    pub fn slot(&self, key: PageKey) -> Option<u16> {
        self.cache.slot(key)
    }
}
