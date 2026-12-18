//! The virtual texture system: feedback in, page requests out, arrivals into atlas slots.
//!
//! [`VirtualTextureSystem::update`] runs once a frame on the CPU and never waits. It reads the
//! feedback that has landed, touches every resident page asked for and its ancestors, ranks the
//! missing pages, asks a [`PageSource`] for them, and places what has arrived in atlas slots,
//! evicting the least recently used. Its result, a [`VtFrame`], is the page bytes to write into
//! the atlas and the page table rows to write into the indirection textures. For a fixed
//! feedback stream and a fixed arrival stream every decision is the same, whatever order the
//! source hands arrivals over in.
//!
//! REND-42 adds three things. Gameplay hints ([`VirtualTextureSystem::prefetch`]) ask for a
//! region's pages before any feedback does, ranked behind feedback. Per-texture priority
//! weights ([`VirtualTextureSystem::set_weight`]) rank a texture's pages as if they were
//! coarser or finer. And the atlas's size follows a budget and memory pressure
//! ([`crate::VtBudget`]): it shrinks by evicting the least recently used pages and moving the
//! rest into a smaller square, and grows back when the pressure has eased.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use euc_io::IoPriority;
use euc_memory::PressureLevel;
use euc_reflect::settings::SettingValue;
use euc_renderer::RenderGraph;

use crate::budget::VtBudget;
use crate::cache::{Moved, PageCache};
use crate::feedback::analyse_feedback;
use crate::format::{VtHeader, VtPageFormat};
use crate::layout::{PageKey, VirtualTextureId, VtLayout, VT_BORDER};
use crate::prefetch::{PrefetchId, PrefetchStatus, VtPrefetch, VtRegion};
use crate::runtime::{
    VirtualTextureDesc, VtCompose, VtComposeContext, VtPageProducer, VtPageRequest, VtStamp,
    VtWorldArea, DEFAULT_MAX_COMPOSED_PER_FRAME,
};
use crate::table::{DirtyRect, PageTable};
use crate::VtError;

pub const FEEDBACK_SCALE: &str = "r.vt.feedback_scale";
pub const ATLAS_SIZE: &str = "r.vt.atlas_size";
pub const PAGE_SIZE: &str = "r.vt.page_size";
pub const MAX_UPLOADS_PER_FRAME: &str = "r.vt.max_uploads_per_frame";
pub const MAX_REQUESTS_IN_FLIGHT: &str = "r.vt.max_requests_in_flight";
pub const PREFETCH_MAX_IN_FLIGHT: &str = "r.vt.prefetch_max_in_flight";
pub const PREFETCH_HOLD_FRAMES: &str = "r.vt.prefetch_hold_frames";
pub const TEXTURE_BUDGET_PCT: &str = "r.vt.texture_budget_pct";
pub const PRESSURE_SOFT_PCT: &str = "r.vt.pressure_soft_pct";
pub const PRESSURE_HARD_PCT: &str = "r.vt.pressure_hard_pct";
pub const PRESSURE_CRITICAL_PCT: &str = "r.vt.pressure_critical_pct";
pub const PRESSURE_RECOVER_FRAMES: &str = "r.vt.pressure_recover_frames";
pub const ANISOTROPY: &str = "r.vt.anisotropy";
pub const MAX_COMPOSED_PER_FRAME: &str = "r.vt.max_composed_per_frame";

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
/// A prefetched page never takes the slot of a page feedback asked for in this many frames.
pub const PREFETCH_PROTECT_FRAMES: u64 = 8;
/// Hints hold at most this share of the atlas's slots (one in this many), so feedback always
/// has the rest.
pub const PREFETCH_ATLAS_DIVISOR: u32 = 2;
/// The most a priority weight moves a texture's pages, in mips either way.
pub const MAX_WEIGHT_MIPS: i32 = 4;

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
    /// `r.vt.prefetch_max_in_flight`: reads for hints, on top of the feedback reads.
    pub prefetch_max_in_flight: u32,
    /// `r.vt.prefetch_hold_frames`: frames past its due frame a hint keeps its pages.
    pub prefetch_hold_frames: u32,
    /// `r.vt.texture_budget_pct`: the share of `ResidencyManager`'s texture budget the atlas
    /// may take, when the feature charges one.
    pub texture_budget_pct: u32,
    /// `r.vt.pressure_soft_pct`: the share of its budget the atlas keeps under soft pressure.
    pub pressure_soft_pct: u32,
    /// `r.vt.pressure_hard_pct`.
    pub pressure_hard_pct: u32,
    /// `r.vt.pressure_critical_pct`.
    pub pressure_critical_pct: u32,
    /// `r.vt.pressure_recover_frames`: frames pressure must stay lower before the atlas grows.
    pub pressure_recover_frames: u32,
    /// `r.vt.anisotropy`: the most taps a sample takes along its footprint's major axis
    /// (REND-41); 1 is trilinear.
    pub anisotropy: u32,
    /// `r.vt.max_composed_per_frame`: the most pages one runtime texture's producer is asked
    /// to compose in a frame (REND-44).
    pub max_composed_per_frame: u32,
}

impl Default for VtSettings {
    fn default() -> Self {
        Self {
            feedback_scale: 16,
            atlas_size: 8192,
            page_size: 128,
            max_uploads_per_frame: 32,
            max_requests_in_flight: 64,
            prefetch_max_in_flight: 16,
            prefetch_hold_frames: 120,
            texture_budget_pct: 50,
            pressure_soft_pct: 75,
            pressure_hard_pct: 50,
            pressure_critical_pct: 25,
            pressure_recover_frames: 120,
            anisotropy: 8,
            max_composed_per_frame: DEFAULT_MAX_COMPOSED_PER_FRAME,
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
            // Whole 4 × 4 blocks, so a block atlas of this side can exist (REND-40).
            s.atlas_size = v & !3;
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
        if let Some(v) = int(PREFETCH_MAX_IN_FLIGHT, 0.0, 1024.0) {
            s.prefetch_max_in_flight = v;
        }
        if let Some(v) = int(PREFETCH_HOLD_FRAMES, 0.0, 3600.0) {
            s.prefetch_hold_frames = v;
        }
        if let Some(v) = int(TEXTURE_BUDGET_PCT, 1.0, 100.0) {
            s.texture_budget_pct = v;
        }
        if let Some(v) = int(PRESSURE_SOFT_PCT, 1.0, 100.0) {
            s.pressure_soft_pct = v;
        }
        if let Some(v) = int(PRESSURE_HARD_PCT, 1.0, 100.0) {
            s.pressure_hard_pct = v;
        }
        if let Some(v) = int(PRESSURE_CRITICAL_PCT, 1.0, 100.0) {
            s.pressure_critical_pct = v;
        }
        if let Some(v) = int(PRESSURE_RECOVER_FRAMES, 0.0, 3600.0) {
            s.pressure_recover_frames = v;
        }
        if let Some(v) = int(ANISOTROPY, 1.0, 16.0) {
            s.anisotropy = v;
        }
        if let Some(v) = int(MAX_COMPOSED_PER_FRAME, 1.0, 256.0) {
            s.max_composed_per_frame = v;
        }
        s
    }

    /// Bytes a slot takes in an RGBA8 atlas.
    pub fn slot_bytes(&self) -> u64 {
        self.slot_bytes_for(VtPageFormat::Rgba8Unorm)
    }

    /// Bytes a slot takes in an atlas holding `format` (REND-40): a quarter of RGBA8's for
    /// the block formats, twice for RGBA16F.
    pub fn slot_bytes_for(&self, format: VtPageFormat) -> u64 {
        format.page_bytes(self.slot_texels()) as u64
    }

    /// Texels a side of an atlas of `slots_per_side` slots a side: `r.vt.atlas_size` at the
    /// largest, so a full atlas is the one REND-04 made, and exactly the slots otherwise.
    pub fn atlas_side(&self, slots_per_side: u32) -> u32 {
        if slots_per_side >= self.slots_per_side() {
            self.atlas_size
        } else {
            slots_per_side * self.slot_texels()
        }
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

/// The atlas changed size this frame (REND-42). Before this frame's uploads, the GPU makes a
/// new atlas of `side` texels and copies every page in `moves` from its old slot in the old
/// atlas to its new slot in the new one; pages not listed were evicted. Every texture's
/// `VtParams` takes the new `slots_per_side` and `side`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtlasResize {
    pub slots_per_side: u32,
    pub side: u32,
    /// `(from, to)` slot of every page resident after the resize, in key order.
    pub moves: Vec<(u16, u16)>,
}

/// What one [`VirtualTextureSystem::update`] decided.
#[derive(Clone, Debug, Default)]
pub struct VtFrame {
    pub frame: u64,
    /// Applied before `uploads`.
    pub resize: Option<AtlasResize>,
    pub uploads: Vec<PageUpload>,
    pub tables: Vec<TableUpload>,
    pub evicted: Vec<PageKey>,
    /// Pages asked of the source this frame, in the order asked.
    pub requested: Vec<PageKey>,
    pub cancelled: Vec<PageKey>,
    /// Runtime textures' pages handed to their producers this frame, each texture's in the
    /// order its producer gets them (REND-44). Their table rows are in `tables`.
    pub composed: Vec<VtPageRequest>,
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
    /// Live hints.
    pub prefetch_hints: usize,
    /// Pages the live hints want that are not resident (hints cover at most half the atlas).
    pub prefetch_pages: usize,
    pub prefetch_in_flight: usize,
    pub prefetch_requested_total: u64,
    pub prefetch_uploaded_total: u64,
    /// Hints whose pages were not all resident at their due frame.
    pub prefetch_late_total: u64,
    /// Slots the atlas has now, and the most it can have.
    pub slots: u32,
    pub max_slots: u32,
    /// Bytes of the atlas now.
    pub atlas_bytes: u64,
    pub resizes_total: u64,
    /// Pages evicted to shrink the atlas.
    pub shrink_evicted_total: u64,
    /// Runtime textures (REND-44).
    pub runtime_textures: usize,
    /// Missing runtime pages composed.
    pub composed_total: u64,
    /// Stale runtime pages composed again in their slots.
    pub recomposed_total: u64,
    /// Resident runtime pages waiting to be composed again.
    pub stale: usize,
    /// Runtime pages wanted in the last update that the per-producer cap left for later.
    pub compose_deferred: usize,
    /// Pages a frame was not drawn for after the system handed them out: missing ones left the
    /// atlas again and stale ones stayed stale.
    pub compose_dropped_total: u64,
    /// Stamps queued.
    pub stamps_total: u64,
    /// Hand-overs of a stamp to a texture whose producer took it: a stamp over two textures
    /// counts twice, and one that no texture took not at all.
    pub stamps_taken_total: u64,
}

impl VtStats {
    /// Adds another system's statistics to these: a feature with an atlas per page format
    /// reports them together (REND-40). Counts, totals, histograms and the atlas's slots and
    /// bytes add up; frame counts, the feedback's age and the frames past 2 mips take the
    /// larger (every system sees the same frames and feedback).
    pub fn merge(&mut self, o: &VtStats) {
        self.frames = self.frames.max(o.frames);
        self.feedback_frames = self.feedback_frames.max(o.feedback_frames);
        self.feedback_age = self.feedback_age.max(o.feedback_age);
        self.pages_asked += o.pages_asked;
        self.resident += o.resident;
        self.in_flight += o.in_flight;
        self.waiting += o.waiting;
        self.requested_total += o.requested_total;
        self.uploaded_total += o.uploaded_total;
        self.evicted_total += o.evicted_total;
        self.cancelled_total += o.cancelled_total;
        self.failed_total += o.failed_total;
        self.dropped_total += o.dropped_total;
        self.atlas_full_total += o.atlas_full_total;
        for (a, b) in self.near_latency.iter_mut().zip(&o.near_latency) {
            *a += b;
        }
        for (a, b) in self.far_latency.iter_mut().zip(&o.far_latency) {
            *a += b;
        }
        for (a, b) in self.fallback.iter_mut().zip(&o.fallback) {
            *a += b;
        }
        self.fallback_frames = self.fallback_frames.max(o.fallback_frames);
        self.prefetch_hints += o.prefetch_hints;
        self.prefetch_pages += o.prefetch_pages;
        self.prefetch_in_flight += o.prefetch_in_flight;
        self.prefetch_requested_total += o.prefetch_requested_total;
        self.prefetch_uploaded_total += o.prefetch_uploaded_total;
        self.prefetch_late_total += o.prefetch_late_total;
        self.slots += o.slots;
        self.max_slots += o.max_slots;
        self.atlas_bytes += o.atlas_bytes;
        self.resizes_total += o.resizes_total;
        self.shrink_evicted_total += o.shrink_evicted_total;
        self.runtime_textures += o.runtime_textures;
        self.composed_total += o.composed_total;
        self.recomposed_total += o.recomposed_total;
        self.stale += o.stale;
        self.compose_deferred += o.compose_deferred;
        self.compose_dropped_total += o.compose_dropped_total;
        // Every system is handed every stamp.
        self.stamps_total = self.stamps_total.max(o.stamps_total);
        self.stamps_taken_total += o.stamps_taken_total;
    }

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

/// Request order: a top-mip page first, then every page feedback asks for, then hints'
/// pages. Feedback pages go coarser mips first, then more pixels, then key. Coarse first
/// closes the gap between what is shown and what is asked for fastest, a mip at a time over
/// the widest area; a page's ancestors are few, so its own read follows soon after. A weight
/// moves a texture's pages by sixteenths of a mip in `coarse`. Hints' pages go by due frame,
/// then coarse first, then key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Rank {
    top: Reverse<bool>,
    /// 0 for feedback, 1 for hints.
    tier: u8,
    due: u64,
    coarse: Reverse<i32>,
    count: Reverse<u32>,
    key: PageKey,
}

impl Rank {
    fn prefetch(&self) -> bool {
        self.tier == 1
    }
}

#[derive(Clone, Copy, Debug)]
struct InFlight {
    asked: u64,
    wanted: u64,
    rank: Rank,
    critical: bool,
}

#[derive(Clone, Copy, Debug)]
struct Hint {
    hint: VtPrefetch,
    /// The hint's pages were all resident at its due frame, or it was counted late.
    judged: bool,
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
    /// The priority weight as sixteenths of a mip: positive ranks the texture's pages as if
    /// coarser (sooner asked, later evicted).
    bias: i32,
}

impl Texture {
    fn coarse(&self, mip: u8) -> i32 {
        i32::from(mip) * 16 + self.bias
    }
}

/// A runtime texture's producer and what is queued for it (REND-44).
struct Runtime {
    producer: Box<dyn VtPageProducer>,
    area: Option<VtWorldArea>,
    /// [`VirtualTextureDesc::max_composed_per_frame`].
    cap: Option<u32>,
    /// Resident pages to compose again.
    stale: BTreeSet<PageKey>,
    /// Handed out by the last update and not yet given to the producer.
    pending: Vec<VtPageRequest>,
}

/// Every virtual texture's page table, the shared page cache and the request queue.
pub struct VirtualTextureSystem {
    settings: VtSettings,
    format: VtPageFormat,
    /// What the atlas's slots hold: `format`, or its uncompressed format on a device without
    /// BC (REND-40). The atlas's bytes and budget follow it.
    atlas_format: VtPageFormat,
    cache: PageCache,
    textures: BTreeMap<VirtualTextureId, Texture>,
    next_id: u32,
    feedback: Vec<(u64, Vec<u32>)>,
    in_flight: BTreeMap<PageKey, InFlight>,
    waiting: BTreeMap<Rank, Waiting>,
    retry_after: BTreeMap<PageKey, u64>,
    to_cancel: BTreeSet<PageKey>,
    hints: BTreeMap<PrefetchId, Hint>,
    next_hint: u64,
    budget: VtBudget,
    slots_per_side: u32,
    frame: VtFrame,
    stats: VtStats,
    scratch_words: Vec<u64>,
    scratch_asked: Vec<(PageKey, u32)>,
    arrivals: Vec<PageArrival>,
    runtime: BTreeMap<VirtualTextureId, Runtime>,
    stamps: Vec<VtStamp>,
}

impl VirtualTextureSystem {
    /// A system over one atlas of `format` pages. A renderer keeps one per page format.
    pub fn new(settings: VtSettings, format: VtPageFormat) -> Self {
        Self {
            cache: PageCache::new(settings.slots()),
            settings,
            format,
            atlas_format: format,
            textures: BTreeMap::new(),
            next_id: 0,
            feedback: Vec::new(),
            in_flight: BTreeMap::new(),
            waiting: BTreeMap::new(),
            retry_after: BTreeMap::new(),
            to_cancel: BTreeSet::new(),
            hints: BTreeMap::new(),
            next_hint: 0,
            budget: VtBudget::default(),
            slots_per_side: settings.slots_per_side(),
            frame: VtFrame::default(),
            stats: VtStats::default(),
            scratch_words: Vec::new(),
            scratch_asked: Vec::new(),
            arrivals: Vec::new(),
            runtime: BTreeMap::new(),
            stamps: Vec::new(),
        }
    }

    pub fn settings(&self) -> &VtSettings {
        &self.settings
    }

    pub fn format(&self) -> VtPageFormat {
        self.format
    }

    /// What the atlas holds: the page format, or what a device without BC transcodes it to
    /// (REND-40; [`crate::VtGpu::atlas_page_format`]). Only `format` and
    /// `format.uncompressed()` are taken; anything else is ignored.
    pub fn set_atlas_format(&mut self, format: VtPageFormat) {
        if format == self.format || format == self.format.uncompressed() {
            self.atlas_format = format;
        }
    }

    pub fn atlas_format(&self) -> VtPageFormat {
        self.atlas_format
    }

    /// Adds a cooked texture. Its top mip is asked for at once, as `Critical`, and stays
    /// resident. Refused when its pages are not the atlas's page size or format.
    pub fn add(&mut self, header: &VtHeader) -> Result<VirtualTextureId, VtError> {
        let id = VirtualTextureId(self.next_id);
        self.add_as(id, header)?;
        Ok(id)
    }

    /// [`Self::add`] under an id the caller chose: a feature with an atlas per format gives
    /// ids across all of them, so a feedback word names a texture in one system only
    /// (REND-40). Refused when the id is taken.
    pub fn add_as(&mut self, id: VirtualTextureId, header: &VtHeader) -> Result<(), VtError> {
        if self.textures.contains_key(&id) {
            return Err(VtError::Layout(format!(
                "virtual texture id {} is taken",
                id.0
            )));
        }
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
        if px * py * 2 > self.settings.slots() {
            return Err(VtError::Layout(format!(
                "a top mip of {} pages needs more of the atlas's {} slots",
                px * py,
                self.settings.slots()
            )));
        }
        self.next_id = self.next_id.max(id.0 + 1);
        self.textures.insert(
            id,
            Texture {
                header: *header,
                table: PageTable::new(layout),
                bias: 0,
            },
        );
        Ok(())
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
        self.waiting.retain(|rank, _| rank.key.vt != id);
        self.retry_after.retain(|k, _| k.vt != id);
        self.hints.retain(|_, h| h.hint.vt != id);
        self.runtime.remove(&id);
    }

    /// Adds a runtime texture (REND-44): its pages are composed on the GPU by `producer`
    /// instead of read from a page source. Its top mip is composed in the first update and
    /// stays resident; any other page is composed in the frame it is first wanted, at most
    /// `r.vt.max_composed_per_frame` a frame. Refused when the format is a block format or
    /// not this atlas's, or the layout does not fit the atlas.
    pub fn create_runtime(
        &mut self,
        desc: &VirtualTextureDesc,
        producer: Box<dyn VtPageProducer>,
    ) -> Result<VirtualTextureId, VtError> {
        let id = VirtualTextureId(self.next_id);
        self.create_runtime_as(id, desc, producer)?;
        Ok(id)
    }

    /// [`Self::create_runtime`] under an id the caller chose, as [`Self::add_as`].
    pub fn create_runtime_as(
        &mut self,
        id: VirtualTextureId,
        desc: &VirtualTextureDesc,
        producer: Box<dyn VtPageProducer>,
    ) -> Result<(), VtError> {
        let header = desc.header(self.settings.page_size)?;
        self.add_as(id, &header)?;
        self.runtime.insert(
            id,
            Runtime {
                producer,
                area: desc.area,
                cap: desc.max_composed_per_frame,
                stale: BTreeSet::new(),
                pending: Vec::new(),
            },
        );
        Ok(())
    }

    /// True for a texture made by [`Self::create_runtime`].
    pub fn is_runtime(&self, id: VirtualTextureId) -> bool {
        self.runtime.contains_key(&id)
    }

    /// Marks a runtime texture's region stale: every resident page of every mip that touches
    /// it is composed again in its own slot, from the next update, after the texture's missing
    /// pages. What is shown meanwhile is the old content, never a gap. Does nothing for a
    /// cooked texture or an empty region.
    pub fn invalidate(&mut self, id: VirtualTextureId, region: VtRegion) {
        let (Some(t), Some(rt)) = (self.textures.get(&id), self.runtime.get_mut(&id)) else {
            return;
        };
        let layout = t.header.layout;
        for mip in 0..layout.mips() {
            let Some((x0, y0, x1, y1)) = region.pages(&layout, mip) else {
                return;
            };
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let key = PageKey::new(id, mip, x, y);
                    if self.cache.slot(key).is_some() {
                        rt.stale.insert(key);
                    }
                }
            }
        }
    }

    /// Queues a persistent mark. The next update hands it to every runtime texture whose area
    /// its footprint touches and whose producer takes it ([`VtPageProducer::accept_stamps`]),
    /// in texture order, with the other stamps of the frame in the order they were queued;
    /// the pages under the footprint of every stamp a producer took go stale.
    pub fn stamp(&mut self, stamp: VtStamp) {
        self.stamps.push(stamp);
        self.stats.stamps_total += 1;
    }

    /// Hands each runtime texture's pages of the last update to its producer, which adds the
    /// passes that draw them to `graph`. Call it once a frame, after [`Self::update`], in the
    /// graph whose passes run before any material samples the atlas. Returns the pages handed
    /// over. Pages not handed over by the next update are taken back: a missing page leaves
    /// its slot and a stale one stays stale.
    pub fn compose(&mut self, graph: &mut RenderGraph, ctx: &VtComposeContext<'_>) -> usize {
        let mut n = 0;
        for rt in self.runtime.values_mut() {
            if rt.pending.is_empty() {
                continue;
            }
            rt.producer.compose_pages(&rt.pending, graph, ctx);
            n += rt.pending.len();
            rt.pending.clear();
        }
        n
    }

    /// Counts the pages the last update handed out as drawn, without a graph: for tools and
    /// tests that run the system with no device. A renderer calls [`Self::compose`].
    pub fn mark_composed(&mut self) {
        for rt in self.runtime.values_mut() {
            rt.pending.clear();
        }
    }

    /// Pages the last update handed out that [`Self::compose`] has not passed on yet.
    pub fn pending_compose(&self) -> usize {
        self.runtime.values().map(|rt| rt.pending.len()).sum()
    }

    /// Takes back what the last update handed out and no producer was given.
    fn take_back_pending(&mut self) {
        for rt in self.runtime.values_mut() {
            for request in rt.pending.drain(..) {
                let key = request.key;
                self.stats.compose_dropped_total += 1;
                match request.why {
                    VtCompose::Stale => {
                        rt.stale.insert(key);
                    }
                    VtCompose::Missing => {
                        if self.cache.remove(key).is_some()
                            && let Some(t) = self.textures.get_mut(&key.vt)
                        {
                            t.table.set(key.mip, key.x.into(), key.y.into(), None);
                        }
                    }
                }
            }
        }
    }

    /// Hands the queued stamps to the runtime textures they land on, and invalidates the pages
    /// under each stamp a producer took.
    fn route_stamps(&mut self) {
        if self.stamps.is_empty() {
            return;
        }
        let stamps = std::mem::take(&mut self.stamps);
        let ids: Vec<VirtualTextureId> = self.runtime.keys().copied().collect();
        for id in ids {
            let rt = self.runtime.get_mut(&id).expect("listed");
            let Some(area) = rt.area else {
                continue;
            };
            let mut landed = Vec::new();
            let mut regions = Vec::new();
            for stamp in &stamps {
                if let Some(region) = area.stamp_region(stamp) {
                    landed.push(*stamp);
                    regions.push(region);
                }
            }
            if landed.is_empty() || !rt.producer.accept_stamps(&landed) {
                continue;
            }
            self.stats.stamps_taken_total += landed.len() as u64;
            for region in regions {
                self.invalidate(id, region);
            }
        }
    }

    /// Composes runtime textures' pages: the missing ones `wanted` names (by rank) get a slot,
    /// then stale ones are drawn again in theirs, at most `r.vt.max_composed_per_frame` a
    /// texture, or the texture's own cap when it is lower.
    fn compose_runtime(
        &mut self,
        frame: u64,
        wanted: BTreeMap<VirtualTextureId, Vec<Rank>>,
        seen: &BTreeSet<PageKey>,
    ) {
        let renderer_cap = self.settings.max_composed_per_frame as usize;
        let mut deferred = 0;
        let ids: Vec<VirtualTextureId> = self.runtime.keys().copied().collect();
        for id in ids {
            let cap = self.runtime[&id]
                .cap
                .map_or(renderer_cap, |own| renderer_cap.min(own as usize));
            let Some(layout) = self.textures.get(&id).map(|t| t.header.layout) else {
                continue;
            };
            let mut missing = wanted.get(&id).cloned().unwrap_or_default();
            missing.sort_unstable();
            let mut out = Vec::new();
            let mut full = false;
            for rank in &missing {
                if out.len() == cap || full {
                    deferred += 1;
                    continue;
                }
                let key = rank.key;
                let evict_before = if rank.prefetch() {
                    frame.saturating_sub(PREFETCH_PROTECT_FRAMES)
                } else {
                    frame
                };
                let Some(spot) =
                    self.cache
                        .insert_with(key, frame, rank.top.0, rank.coarse.0, evict_before)
                else {
                    if !rank.prefetch() {
                        self.stats.atlas_full_total += 1;
                    }
                    full = true;
                    deferred += 1;
                    continue;
                };
                if let Some(victim) = spot.evicted {
                    if let Some(t) = self.textures.get_mut(&victim.vt) {
                        t.table
                            .set(victim.mip, victim.x.into(), victim.y.into(), None);
                    }
                    self.frame.evicted.push(victim);
                    self.stats.evicted_total += 1;
                    if let Some(rt) = self.runtime.get_mut(&victim.vt) {
                        rt.stale.remove(&victim);
                    }
                }
                let t = self.textures.get_mut(&id).expect("listed");
                t.table
                    .set(key.mip, key.x.into(), key.y.into(), Some(spot.slot));
                out.push(VtPageRequest::new(
                    key,
                    VtCompose::Missing,
                    spot.slot,
                    &layout,
                    self.slots_per_side,
                ));
                self.stats.composed_total += 1;
                if rank.prefetch() {
                    self.stats.prefetch_uploaded_total += 1;
                }
            }
            let rt = self.runtime.get_mut(&id).expect("listed");
            rt.stale.retain(|k| self.cache.slot(*k).is_some());
            // Stale pages: those a view samples now first, then coarse first, then key.
            let mut stale: Vec<(bool, Reverse<u8>, PageKey)> = rt
                .stale
                .iter()
                .map(|k| (!seen.contains(k), Reverse(k.mip), *k))
                .collect();
            stale.sort_unstable();
            for (_, _, key) in stale {
                if out.len() == cap {
                    deferred += 1;
                    continue;
                }
                let Some(slot) = self.cache.slot(key) else {
                    continue;
                };
                rt.stale.remove(&key);
                out.push(VtPageRequest::new(
                    key,
                    VtCompose::Stale,
                    slot,
                    &layout,
                    self.slots_per_side,
                ));
                self.stats.recomposed_total += 1;
            }
            self.frame.composed.extend_from_slice(&out);
            rt.pending = out;
        }
        self.stats.compose_deferred = deferred;
    }

    /// Sets a texture's priority weight (1 by default): its pages rank as if `log2(weight)`
    /// mips coarser, at most [`MAX_WEIGHT_MIPS`] either way, in sixteenths of a mip. A
    /// heavier texture's pages are asked for and placed sooner and evicted later than a
    /// lighter one's at the same mip, so when the atlas is short the heavier keeps finer mips.
    /// Weights never put a page ahead of a top mip, nor a hint's page ahead of feedback.
    pub fn set_weight(&mut self, id: VirtualTextureId, weight: f32) {
        let bias = weight_bias(weight);
        let Some(texture) = self.textures.get_mut(&id) else {
            return;
        };
        if texture.bias == bias {
            return;
        }
        texture.bias = bias;
        self.cache.reorder(id, |k| i32::from(k.mip) * 16 + bias);
    }

    /// A texture's weight as [`VirtualTextureSystem::set_weight`] keeps it.
    pub fn weight(&self, id: VirtualTextureId) -> Option<f32> {
        self.textures
            .get(&id)
            .map(|t| (t.bias as f32 / 16.0).exp2())
    }

    /// Asks for a region's pages before feedback does: a gameplay hint.
    ///
    /// The rules:
    /// - Pages go coarse first, from the top mip down to `mip`, over the region.
    /// - **A hint never starves feedback.** Its reads have their own allowance
    ///   (`r.vt.prefetch_max_in_flight`) on top of `r.vt.max_requests_in_flight`, at
    ///   `IoPriority::Prefetch`, below any page feedback asks for; its arrivals are placed after
    ///   every feedback arrival of the frame; it never takes the slot of a page feedback asked
    ///   for in the last [`PREFETCH_PROTECT_FRAMES`]; and hints hold at most half the atlas.
    ///   What a hint does take is room from pages feedback has stopped asking for, which a view
    ///   that turns back to them reads again.
    /// - Ranked among themselves by due frame, then coarse first, then key, so the same hints
    ///   and frames make the same requests.
    /// - The hint's resident pages count as used in the previous frame, every frame, until
    ///   `r.vt.prefetch_hold_frames` after its due frame: the least recently used eviction keeps
    ///   them over pages feedback stopped asking for, but a page feedback asks for may always
    ///   take their slot. Then the hint ends and feedback takes over.
    /// - A page feedback also asks for is feedback's: ranked and placed as visible.
    /// - [`VirtualTextureSystem::cancel_prefetch`] and [`VirtualTextureSystem::replace_prefetch`]
    ///   end or change a hint; its reads that nothing else wants are cancelled at the next update.
    pub fn prefetch(&mut self, hint: VtPrefetch) -> Result<PrefetchId, VtError> {
        let hint = self.check_hint(hint)?;
        let id = PrefetchId(self.next_hint);
        self.next_hint += 1;
        self.hints.insert(
            id,
            Hint {
                hint,
                judged: false,
            },
        );
        Ok(id)
    }

    /// Replaces a live hint's region, mip and due frame, keeping its handle: a camera path
    /// that changed. False when the hint has ended.
    pub fn replace_prefetch(&mut self, id: PrefetchId, hint: VtPrefetch) -> Result<bool, VtError> {
        let hint = self.check_hint(hint)?;
        Ok(match self.hints.get_mut(&id) {
            Some(h) => {
                *h = Hint {
                    hint,
                    judged: false,
                };
                true
            }
            None => false,
        })
    }

    /// Ends a hint. False when it had already ended.
    pub fn cancel_prefetch(&mut self, id: PrefetchId) -> bool {
        self.hints.remove(&id).is_some()
    }

    /// How far a live hint has got; `None` once it has ended.
    pub fn prefetch_status(&self, id: PrefetchId) -> Option<PrefetchStatus> {
        let h = self.hints.get(&id)?;
        let mut status = PrefetchStatus {
            due_frame: h.hint.due_frame,
            ..PrefetchStatus::default()
        };
        self.hint_pages(&h.hint, usize::MAX, |key| {
            status.pages += 1;
            if self.cache.slot(key).is_some() {
                status.resident += 1;
            }
        });
        Some(status)
    }

    fn check_hint(&self, hint: VtPrefetch) -> Result<VtPrefetch, VtError> {
        let Some(t) = self.textures.get(&hint.vt) else {
            return Err(VtError::Layout(format!(
                "no virtual texture {} to prefetch",
                hint.vt.0
            )));
        };
        let layout = t.header.layout;
        if hint.region.pages(&layout, 0).is_none() {
            return Err(VtError::Layout(format!(
                "an empty prefetch region {:?}",
                hint.region
            )));
        }
        Ok(VtPrefetch {
            mip: hint.mip.min(layout.top_mip()),
            ..hint
        })
    }

    /// A hint's pages, coarse first, stopping after `cap`.
    fn hint_pages(&self, hint: &VtPrefetch, cap: usize, mut f: impl FnMut(PageKey)) -> usize {
        let Some(t) = self.textures.get(&hint.vt) else {
            return 0;
        };
        let layout = t.header.layout;
        let mut n = 0;
        for mip in (hint.mip..=layout.top_mip()).rev() {
            let Some((x0, y0, x1, y1)) = hint.region.pages(&layout, mip) else {
                return n;
            };
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if n >= cap {
                        return n;
                    }
                    f(PageKey::new(hint.vt, mip, x, y));
                    n += 1;
                }
            }
        }
        n
    }

    /// Sets the atlas's budget in bytes (`None`: only `r.vt.atlas_size` limits it). The atlas
    /// resizes at the next update.
    pub fn set_budget_bytes(&mut self, bytes: Option<u64>) {
        self.budget.set_budget_bytes(bytes);
    }

    pub fn budget_bytes(&self) -> Option<u64> {
        self.budget.budget_bytes()
    }

    /// The memory pressure the atlas is under. A higher level shrinks the atlas at the next
    /// update; a lower one grows it after `r.vt.pressure_recover_frames`.
    pub fn on_memory_pressure(&mut self, level: PressureLevel) {
        self.budget.set_pressure(level);
    }

    /// The pressure level the atlas is sized for now.
    pub fn applied_pressure(&self) -> PressureLevel {
        self.budget.applied()
    }

    /// Slots a side of the atlas now.
    pub fn slots_per_side(&self) -> u32 {
        self.slots_per_side
    }

    /// Texels a side of the atlas now.
    pub fn atlas_side(&self) -> u32 {
        self.settings.atlas_side(self.slots_per_side)
    }

    /// Bytes of the atlas now.
    pub fn atlas_bytes(&self) -> u64 {
        let side = self.atlas_side();
        self.atlas_format.image_bytes(side, side)
    }

    /// Shrinks or grows the atlas to what the budget and the pressure allow.
    fn follow_budget(&mut self, frame: u64) {
        self.budget
            .step(frame, u64::from(self.settings.pressure_recover_frames));
        let side = self.budget.slots_per_side_for(
            &self.settings,
            self.settings.slot_bytes_for(self.atlas_format),
            self.cache.pinned_len() as u32,
        );
        if side == self.slots_per_side {
            return;
        }
        let capacity = side * side;
        while self.cache.len() > capacity as usize {
            let Some(victim) = self.cache.evict_lru() else {
                break;
            };
            if let Some(t) = self.textures.get_mut(&victim.vt) {
                t.table
                    .set(victim.mip, victim.x.into(), victim.y.into(), None);
            }
            self.frame.evicted.push(victim);
            self.stats.evicted_total += 1;
            self.stats.shrink_evicted_total += 1;
        }
        let moved: BTreeMap<PageKey, Moved> = self
            .cache
            .resize(capacity)
            .into_iter()
            .map(|m| (m.key, m))
            .collect();
        for m in moved.values() {
            if let Some(t) = self.textures.get_mut(&m.key.vt) {
                t.table
                    .set(m.key.mip, m.key.x.into(), m.key.y.into(), Some(m.to));
            }
        }
        let moves = self
            .cache
            .iter()
            .map(|(key, slot)| (moved.get(&key).map_or(slot, |m| m.from), slot))
            .collect();
        self.slots_per_side = side;
        self.frame.resize = Some(AtlasResize {
            slots_per_side: side,
            side: self.settings.atlas_side(side),
            moves,
        });
        self.stats.resizes_total += 1;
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
        mix(u64::from(self.cache.capacity()));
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

        // 0. The atlas's size under the budget and memory pressure. Runtime pages handed out
        // last frame that no producer drew are taken back first, and stamps land.
        self.take_back_pending();
        self.follow_budget(frame);
        self.route_stamps();

        // 1. Feedback: every page asked for, with its pixel count.
        let mut asked: BTreeMap<PageKey, u32> = BTreeMap::new();
        let feedback = std::mem::take(&mut self.feedback);
        for (fb_frame, words) in &feedback {
            analyse_feedback(words, &mut self.scratch_words, &mut self.scratch_asked);
            for &(key, count) in &self.scratch_asked {
                match self.textures.get(&key.vt) {
                    Some(t) if crate::layout::layout_contains(&t.header.layout, key) => {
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
        // Resident runtime pages a view samples now: their stale pages go first.
        let mut seen: BTreeSet<PageKey> = BTreeSet::new();
        for (&key, &count) in &asked {
            let table = &self.textures[&key.vt].table;
            let top = table.layout().top_mip();
            let runtime = self.runtime.contains_key(&key.vt);
            let mut k = key;
            loop {
                if self.cache.touch(k, frame) {
                    if runtime {
                        seen.insert(k);
                    }
                } else {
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
                    if self.cache.touch(k, frame) {
                        if self.runtime.contains_key(&vt) {
                            seen.insert(k);
                        }
                    } else {
                        candidates.entry(k).or_insert((layout.mips() - top, 0));
                        if let Some(f) = self.in_flight.get_mut(&k) {
                            f.wanted = frame;
                        }
                    }
                }
            }
        }

        // 2b. Hints: their resident pages count as used in the frame before this one, so a page
        // feedback asks for may always take their slots, while a page it stopped asking for goes
        // first and another hint's arrival never does. The missing ones are candidates behind
        // feedback's. A page feedback asks for stays feedback's.
        self.hints.retain(|_, h| {
            frame <= h.hint.due_frame + u64::from(self.settings.prefetch_hold_frames)
        });
        let mut hinted: BTreeMap<PageKey, u64> = BTreeMap::new();
        let mut cap = (self.cache.capacity() / PREFETCH_ATLAS_DIVISOR) as usize;
        let mut hints: Vec<(u64, PrefetchId)> = self
            .hints
            .iter()
            .map(|(id, h)| (h.hint.due_frame, *id))
            .collect();
        hints.sort_unstable();
        for (_, id) in hints {
            let hint = self.hints[&id].hint;
            let mut pages = Vec::new();
            cap -= self.hint_pages(&hint, cap, |key| pages.push(key));
            let mut all = true;
            for key in pages {
                if self.cache.touch(key, frame.saturating_sub(1)) {
                    continue;
                }
                all = false;
                if candidates.contains_key(&key) {
                    continue;
                }
                let due = hinted.entry(key).or_insert(hint.due_frame);
                *due = (*due).min(hint.due_frame);
                if let Some(f) = self.in_flight.get_mut(&key) {
                    f.wanted = frame;
                }
            }
            let h = self.hints.get_mut(&id).expect("listed");
            if !h.judged && frame >= hint.due_frame {
                h.judged = true;
                if !all {
                    self.stats.prefetch_late_total += 1;
                }
            }
        }
        // Runtime textures' pages are composed, not read: they leave the queue here.
        let mut composing: BTreeMap<VirtualTextureId, Vec<Rank>> = BTreeMap::new();
        if !self.runtime.is_empty() {
            let runtime = &self.runtime;
            let textures = &self.textures;
            candidates.retain(|k, &mut (_, count)| {
                if !runtime.contains_key(&k.vt) {
                    return true;
                }
                let t = &textures[&k.vt];
                composing.entry(k.vt).or_default().push(Rank {
                    top: Reverse(k.mip == t.header.layout.top_mip()),
                    tier: 0,
                    due: 0,
                    coarse: Reverse(t.coarse(k.mip)),
                    count: Reverse(count),
                    key: *k,
                });
                false
            });
            hinted.retain(|k, &mut due| {
                if !runtime.contains_key(&k.vt) {
                    return true;
                }
                let t = &textures[&k.vt];
                composing.entry(k.vt).or_default().push(Rank {
                    top: Reverse(false),
                    tier: 1,
                    due,
                    coarse: Reverse(t.coarse(k.mip)),
                    count: Reverse(0),
                    key: *k,
                });
                false
            });
        }

        // A page in flight for a hint that feedback now asks for is placed as feedback's.
        for (key, &(_, count)) in &candidates {
            let Some(f) = self.in_flight.get_mut(key) else {
                continue;
            };
            if f.rank.prefetch() {
                let t = &self.textures[&key.vt];
                f.rank = Rank {
                    top: Reverse(false),
                    tier: 0,
                    due: 0,
                    coarse: Reverse(t.coarse(key.mip)),
                    count: Reverse(count),
                    key: *key,
                };
            }
        }

        let promote: Vec<Rank> = self
            .waiting
            .keys()
            .filter(|r| r.prefetch() && candidates.contains_key(&r.key))
            .copied()
            .collect();
        for old in promote {
            let w = self.waiting.remove(&old).expect("listed");
            let t = &self.textures[&old.key.vt];
            let rank = Rank {
                top: Reverse(false),
                tier: 0,
                due: 0,
                coarse: Reverse(t.coarse(old.key.mip)),
                count: Reverse(candidates[&old.key].1),
                key: old.key,
            };
            self.waiting.insert(rank, w);
        }

        // 3. Cancel reads nothing has wanted for a while, and hints' reads nothing wants now.
        let stale: Vec<PageKey> = self
            .in_flight
            .iter()
            .filter(|(_, f)| {
                !f.critical
                    && (f.wanted + STALE_FRAMES < frame || (f.rank.prefetch() && f.wanted < frame))
            })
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
        let waiting: BTreeSet<PageKey> = self.waiting.keys().map(|r| r.key).collect();
        let open = |k: &PageKey| {
            !self.in_flight.contains_key(k)
                && !self.retry_after.contains_key(k)
                && !waiting.contains(k)
        };
        let mut ranked: Vec<(Rank, u8)> = candidates
            .iter()
            .filter(|(k, _)| open(k))
            .map(|(k, &(error, count))| {
                let t = &self.textures[&k.vt];
                let top = k.mip == t.header.layout.top_mip();
                let rank = Rank {
                    top: Reverse(top),
                    tier: 0,
                    due: 0,
                    coarse: Reverse(t.coarse(k.mip)),
                    count: Reverse(count),
                    key: *k,
                };
                (rank, error)
            })
            .chain(hinted.iter().filter(|(k, _)| open(k)).map(|(k, &due)| {
                let t = &self.textures[&k.vt];
                let rank = Rank {
                    top: Reverse(false),
                    tier: 1,
                    due,
                    coarse: Reverse(t.coarse(k.mip)),
                    count: Reverse(0),
                    key: *k,
                };
                (rank, 0)
            }))
            .collect();
        ranked.sort_unstable();
        let prefetching = self
            .in_flight
            .values()
            .filter(|f| f.rank.prefetch())
            .count();
        let mut room = (self.settings.max_requests_in_flight as usize)
            .saturating_sub(self.in_flight.len() - prefetching);
        let mut prefetch_room =
            (self.settings.prefetch_max_in_flight as usize).saturating_sub(prefetching);
        for (rank, error) in ranked {
            if room == 0 && prefetch_room == 0 {
                break;
            }
            let key = rank.key;
            let critical = rank.top.0;
            let left = if rank.prefetch() {
                &mut prefetch_room
            } else {
                &mut room
            };
            if *left == 0 {
                continue;
            }
            *left -= 1;
            let priority = if rank.prefetch() {
                IoPriority::Prefetch
            } else if critical {
                IoPriority::Critical
            } else if key.mip < NEAR_MIPS || error >= 3 {
                IoPriority::Visible
            } else {
                IoPriority::Near
            };
            let deadline = if rank.prefetch() {
                rank.due.saturating_sub(frame).clamp(1, u64::from(u32::MAX)) as u32
            } else if key.mip < NEAR_MIPS {
                NEAR_DEADLINE_FRAMES
            } else {
                FAR_DEADLINE_FRAMES
            };
            if rank.prefetch() {
                self.stats.prefetch_requested_total += 1;
            }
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
            let expected = texture.header.page_bytes();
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
            let key = rank.key;
            let spot = if rank.prefetch() {
                // Behind every feedback arrival; never in a slot feedback used lately.
                self.cache.insert_with(
                    key,
                    frame,
                    false,
                    rank.coarse.0,
                    frame.saturating_sub(PREFETCH_PROTECT_FRAMES),
                )
            } else {
                self.cache
                    .insert_with(key, frame, rank.top.0, rank.coarse.0, frame)
            };
            let Some(spot) = spot else {
                if !rank.prefetch() {
                    self.stats.atlas_full_total += 1;
                }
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
            if rank.prefetch() {
                self.stats.prefetch_uploaded_total += 1;
            } else if key.mip < NEAR_MIPS {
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

        // 6b. Runtime textures' pages, composed this frame.
        if !self.runtime.is_empty() {
            self.compose_runtime(frame, composing, &seen);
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
        self.stats.prefetch_hints = self.hints.len();
        self.stats.prefetch_pages = hinted.len();
        self.stats.prefetch_in_flight = self
            .in_flight
            .values()
            .filter(|f| f.rank.prefetch())
            .count();
        self.stats.slots = self.cache.capacity();
        self.stats.max_slots = self.settings.slots();
        self.stats.atlas_bytes = self.atlas_bytes();
        self.stats.in_flight = self.in_flight.len();
        self.stats.waiting = self.waiting.len();
        self.stats.runtime_textures = self.runtime.len();
        self.stats.stale = self.runtime.values().map(|rt| rt.stale.len()).sum();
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

/// A weight as sixteenths of a mip: `16 log2(weight)`, rounded, at most [`MAX_WEIGHT_MIPS`]
/// either way. Not finite or not positive counts as 1.
pub fn weight_bias(weight: f32) -> i32 {
    if !weight.is_finite() || weight <= 0.0 {
        return 0;
    }
    let limit = MAX_WEIGHT_MIPS * 16;
    ((weight.log2() * 16.0).round() as i32).clamp(-limit, limit)
}
