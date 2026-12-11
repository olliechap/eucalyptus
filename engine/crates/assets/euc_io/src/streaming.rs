//! Level streaming by distance and screen size (IO-06).
//!
//! An asset stored in several levels (level 0 the coarsest: a texture's mip tail and its
//! larger mips, a mesh's LODs) streams its finer levels in and out as the camera moves. The
//! [`LevelStreamer`] keeps level 0 of every asset it holds resident, and each tick works out
//! how many levels each asset needs from three things:
//!
//! - **Distance and screen size.** Each level has a *detail*: the world-space size of one unit
//!   of it (a texel's width, or a LOD's geometric error), in metres. At distance `d` from the
//!   nearest streaming source, one metre covers `height_px / (2 tan(fov_y / 2) d)` pixels
//!   ([`StreamView`] takes `1 / tan(fov_y / 2)` from the renderer's projection). An
//!   asset needs the coarsest level whose detail covers at most `io.stream_detail_pct` percent
//!   of a pixel, and every level below it.
//! - **Lookahead.** Each source also stands where its velocity takes it in
//!   `io.stream_lookahead_ms`; levels needed only there load as `Prefetch` reads.
//! - **The renderer's feedback.** [`LevelStreamer::report_feedback`] says which level a draw
//!   actually wanted (from a sampler feedback pass, or a LOD pick); it holds for
//!   `io.stream_feedback_frames` ticks and loads at `Visible` priority.
//!
//! Levels load coarse first and are handed over in order ([`LevelEvent::Ready`]): a consumer
//! always holds levels `0..n` of an asset, never a gap. A level is dropped
//! ([`LevelEvent::Dropped`]) when the asset no longer needs it, with `io.stream_hysteresis_pct`
//! of slack so an asset at the edge does not flicker between levels, and when a category's
//! budget is full and a nearer asset needs the room: the farthest asset gives up its finest
//! level first. The [`ResidencyManager`] counts every level read, scores farther assets lower
//! ([`ResidencyManager::set_distance`]) and never evicts an asset's level 0 while the
//! streamer holds it ([`ResidencyManager::set_floor`]).
//!
//! The streamer is owned by one system and runs on its thread: nothing here blocks, and every
//! read goes through [`Io`] at the priorities above.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;

use crate::residency::{ResidencyManager, StreamCategory};
use crate::sched::{Deadline, Io, IoPriority, IoRequest, RequestHandle, RequestStatus};
use crate::IoError;

/// The most levels a streamed asset may have. A package stores up to 256; level counts here
/// are a `u8`, so a streamed asset has at most 255.
pub const MAX_STREAM_LEVELS: usize = 255;

/// The streamer's settings (`io.stream_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamSettings {
    /// `io.stream_detail_pct`: how large, in percent of a pixel, one unit of a level's detail
    /// may appear before the next finer level is needed. 100 is one texel a pixel.
    pub detail_pct: u32,
    /// `io.stream_hysteresis_pct`: a level stays until its detail would be this much smaller
    /// on screen than when it was needed.
    pub hysteresis_pct: u32,
    /// `io.stream_lookahead_ms`: how far ahead along each source's velocity levels prefetch.
    pub lookahead_ms: u32,
    /// `io.stream_feedback_frames`: ticks a renderer's report keeps a level wanted.
    pub feedback_frames: u32,
    /// `io.stream_max_requests`: level reads in flight at once.
    pub max_requests: u32,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            detail_pct: 100,
            hysteresis_pct: 25,
            lookahead_ms: 1000,
            feedback_frames: 30,
            max_requests: 64,
        }
    }
}

/// Where a streaming source (a camera, a player) is and how fast it moves, in world metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamSource {
    pub position: [f64; 3],
    /// Metres a second.
    pub velocity: [f32; 3],
}

impl StreamSource {
    pub fn at(position: [f64; 3]) -> Self {
        Self {
            position,
            velocity: [0.0; 3],
        }
    }
}

/// The view that turns distance into pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamView {
    /// The render target's height in pixels.
    pub height_px: f32,
    /// The projection's vertical scale, `1 / tan(fov_y / 2)`: element `[1][1]` of a
    /// perspective matrix. Taken as the renderer has it, so nothing here calls a platform
    /// transcendental.
    pub proj_y: f32,
}

impl Default for StreamView {
    /// 1080 pixels high with a 60 degree vertical field of view (`1 / tan(30°)` = √3).
    fn default() -> Self {
        Self {
            height_px: 1080.0,
            proj_y: 1.732_050_8,
        }
    }
}

impl StreamView {
    /// Pixels one metre covers `distance` metres away: `height_px * proj_y / (2 distance)`.
    /// A source inside an asset (distance 0) sees it at every level.
    pub fn pixels_per_metre(&self, distance: f32) -> f32 {
        if distance <= 0.0 {
            return f32::INFINITY;
        }
        let scale = if self.proj_y.is_finite() {
            self.proj_y.max(1e-3)
        } else {
            1.0
        };
        self.height_px.max(1.0) * scale / (2.0 * distance)
    }
}

/// An asset to stream: where it is, how big, and the detail of each of its levels.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedAsset {
    pub id: AssetId,
    pub category: StreamCategory,
    /// The centre of its bounds, in world metres.
    pub center: [f64; 3],
    /// The radius of its bounds; distance is measured from this sphere.
    pub radius: f32,
    /// The world-space size of one unit of each level's detail, in metres, level 0 (the
    /// coarsest, the largest) first: a texel's width for a texture ([`texel_sizes`]), the
    /// geometric error for a mesh LOD. One entry per level the asset is stored in.
    pub detail_m: Vec<f32>,
}

/// The width in metres of one texel of each level of a texture laid `world_size_m` across,
/// from each level's larger side in pixels (`euc_asset_format::stream_level_sides`).
pub fn texel_sizes(world_size_m: f32, level_sides_px: &[u32]) -> Vec<f32> {
    level_sides_px
        .iter()
        .map(|side| world_size_m / (*side).max(1) as f32)
        .collect()
}

/// What changed for a consumer since the last [`LevelStreamer::drain_events`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LevelEvent {
    /// `level` of `id` is loaded, and every coarser level was handed over before it: the
    /// consumer now holds levels `0..=level`. The bytes are the level as stored.
    Ready {
        id: AssetId,
        level: u8,
        bytes: Vec<u8>,
    },
    /// `level` of `id` and every finer level are gone: the consumer frees them and keeps
    /// levels `0..level`.
    Dropped { id: AssetId, level: u8 },
    /// A level could not be read. The streamer stops asking for it and anything finer until
    /// the asset is added again.
    Failed {
        id: AssetId,
        level: u8,
        error: IoError,
    },
}

/// One streamed asset's levels, for tools and tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelState {
    /// Levels the asset is stored in.
    pub levels: u8,
    /// Levels `0..resident` are handed over.
    pub resident: u8,
    /// Levels `0..wanted` are needed now.
    pub wanted: u8,
    /// Level reads in flight.
    pub in_flight: u8,
    /// Metres from the nearest source; infinite with no source.
    pub distance: f32,
}

/// Counters since the streamer started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamerStats {
    pub assets: usize,
    /// Levels handed over and still held, over every asset.
    pub resident_levels: usize,
    /// Levels needed now, over every asset.
    pub wanted_levels: usize,
    pub in_flight: usize,
    pub requested: u64,
    pub ready: u64,
    pub dropped: u64,
    /// Levels dropped to make room for a nearer asset's.
    pub displaced: u64,
    pub cancelled: u64,
    pub failed: u64,
}

struct InFlight {
    handle: RequestHandle,
    priority: IoPriority,
}

struct Entry {
    asset: StreamedAsset,
    /// Decoded bytes of each level, from the package's tables.
    sizes: Vec<u64>,
    /// Levels `0..resident` are handed over.
    resident: u8,
    /// Levels read but waiting for a coarser one before they are handed over.
    loaded: BTreeMap<u8, Vec<u8>>,
    in_flight: BTreeMap<u8, InFlight>,
    /// The finest level the renderer wanted, and the tick it said so.
    feedback: Option<(u8, u64)>,
    /// The first level that failed; nothing from it on is asked for again.
    failed: Option<u8>,
    distance: f32,
    /// Levels needed now, by distance; with lookahead; and by feedback.
    want_now: u8,
    want_ahead: u8,
    want_feedback: u8,
}

impl Entry {
    fn levels(&self) -> u8 {
        self.asset.detail_m.len() as u8
    }

    /// Levels needed for any reason, capped below a failed level.
    fn wanted(&self) -> u8 {
        let want = self
            .want_now
            .max(self.want_ahead)
            .max(self.want_feedback)
            .max(1);
        match self.failed {
            Some(level) => want.min(level),
            None => want,
        }
    }

    fn priority(&self, level: u8) -> IoPriority {
        if level < self.want_feedback {
            IoPriority::Visible
        } else if level < self.want_now.max(1) {
            IoPriority::Near
        } else {
            IoPriority::Prefetch
        }
    }
}

/// Streams the finer levels of multi-level assets in and out by distance, screen size and the
/// renderer's feedback. See the module docs.
pub struct LevelStreamer {
    settings: StreamSettings,
    view: StreamView,
    sources: Vec<StreamSource>,
    entries: BTreeMap<AssetId, Entry>,
    events: Vec<LevelEvent>,
    tick: u64,
    stats: StreamerStats,
}

impl LevelStreamer {
    pub fn new(settings: StreamSettings) -> Self {
        Self {
            settings,
            view: StreamView::default(),
            sources: Vec::new(),
            entries: BTreeMap::new(),
            events: Vec::new(),
            tick: 0,
            stats: StreamerStats::default(),
        }
    }

    pub fn settings(&self) -> StreamSettings {
        self.settings
    }

    /// Takes new settings; they apply from the next tick.
    pub fn set_settings(&mut self, settings: StreamSettings) {
        self.settings = settings;
    }

    pub fn set_view(&mut self, view: StreamView) {
        self.view = view;
    }

    /// The streaming sources this tick: cameras, players. With none, every asset keeps only
    /// what the renderer's feedback asks for, and level 0.
    pub fn set_sources(&mut self, sources: &[StreamSource]) {
        self.sources.clear();
        self.sources.extend_from_slice(sources);
    }

    /// Starts streaming `asset`. Its levels must match what the mount that answers for it
    /// stores; level 0 is asked for on the next tick and kept until [`Self::remove`]. Adding
    /// an asset again replaces it and drops what it held.
    pub fn add(&mut self, io: &Io, asset: StreamedAsset) -> Result<(), IoError> {
        let id = asset.id;
        let bad = |why: String| IoError::Package(format!("streamed asset {id}: {why}"));
        let sizes = io
            .vfs()
            .asset_levels(id)
            .ok_or_else(|| bad("no mount knows its levels".into()))?;
        if asset.detail_m.is_empty() || asset.detail_m.len() > MAX_STREAM_LEVELS {
            return Err(bad(format!(
                "{} levels of detail; 1 to {MAX_STREAM_LEVELS} are allowed",
                asset.detail_m.len()
            )));
        }
        if sizes.len() != asset.detail_m.len() {
            return Err(bad(format!(
                "{} levels of detail given, {} stored",
                asset.detail_m.len(),
                sizes.len()
            )));
        }
        if asset
            .detail_m
            .iter()
            .any(|detail| !detail.is_finite() || *detail < 0.0)
            || !asset.radius.is_finite()
            || asset.center.iter().any(|c| !c.is_finite())
        {
            return Err(bad("detail, centre and radius must be finite".into()));
        }
        if self.entries.contains_key(&id) {
            self.remove(io, id);
        }
        // The floor holds before level 0 is admitted, so a full budget never takes it.
        io.residency().set_floor(id, 1);
        self.entries.insert(
            id,
            Entry {
                asset,
                sizes,
                resident: 0,
                loaded: BTreeMap::new(),
                in_flight: BTreeMap::new(),
                feedback: None,
                failed: None,
                distance: f32::INFINITY,
                want_now: 1,
                want_ahead: 1,
                want_feedback: 0,
            },
        );
        Ok(())
    }

    /// Stops streaming `id`: cancels its reads, drops every level it held (a
    /// [`LevelEvent::Dropped`] at level 0 when it held any) and forgets it.
    pub fn remove(&mut self, io: &Io, id: AssetId) -> bool {
        let Some(entry) = self.entries.remove(&id) else {
            return false;
        };
        for flight in entry.in_flight.values() {
            flight.handle.cancel();
            self.stats.cancelled += 1;
        }
        let residency = io.residency();
        residency.set_floor(id, 0);
        residency.set_distance(id, None);
        residency.remove_level(id, 0);
        if entry.resident > 0 {
            self.events.push(LevelEvent::Dropped { id, level: 0 });
            self.stats.dropped += 1;
        }
        true
    }

    /// Moves a streamed asset (a moving object's texture or mesh).
    pub fn move_asset(&mut self, id: AssetId, center: [f64; 3]) {
        if let Some(entry) = self.entries.get_mut(&id)
            && center.iter().all(|c| c.is_finite())
        {
            entry.asset.center = center;
        }
    }

    /// The renderer wanted `level` of `id` (and so every coarser one) this frame: from sampler
    /// feedback, a mip it computed, or the LOD it picked. It holds for
    /// `io.stream_feedback_frames` ticks.
    pub fn report_feedback(&mut self, id: AssetId, level: u8) {
        if let Some(entry) = self.entries.get_mut(&id) {
            let level = level.min(entry.levels() - 1);
            // A report counts for the next tick, and for `feedback_frames` ticks after it.
            let next = self.tick + 1;
            let keep = match entry.feedback {
                Some((old, at)) if at == next => old.max(level),
                _ => level,
            };
            entry.feedback = Some((keep, next));
        }
    }

    /// Takes the events since the last call, in the order they happened.
    pub fn drain_events(&mut self) -> Vec<LevelEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn level_state(&self, id: AssetId) -> Option<LevelState> {
        self.entries.get(&id).map(|entry| LevelState {
            levels: entry.levels(),
            resident: entry.resident,
            wanted: entry.wanted(),
            in_flight: entry.in_flight.len() as u8,
            distance: entry.distance,
        })
    }

    pub fn stats(&self) -> StreamerStats {
        let mut stats = self.stats;
        stats.assets = self.entries.len();
        stats.resident_levels = self
            .entries
            .values()
            .map(|entry| usize::from(entry.resident))
            .sum();
        stats.wanted_levels = self
            .entries
            .values()
            .map(|entry| usize::from(entry.wanted()))
            .sum();
        stats.in_flight = self.entries.values().map(|e| e.in_flight.len()).sum();
        stats
    }

    /// One step: works out what each asset needs, takes finished reads and hands them over in
    /// order, drops what is no longer needed or what the residency manager evicted, and asks
    /// for what is missing while each category's budget has room. Returns how many events it
    /// added. Call it once a frame, after [`Self::set_sources`] and the frame's feedback.
    pub fn tick(&mut self, io: &Io) -> usize {
        let before = self.events.len();
        self.tick += 1;
        let residency = io.residency();
        self.take_evictions(residency);
        self.update_wants(residency);
        self.collect(residency);
        self.drop_unneeded(residency);
        self.request(io);
        // Reads that finished at once (an inline service, a memory mount) hand over now.
        self.collect(residency);
        self.events.len() - before
    }

    /// Levels the residency manager evicted (over budget, or memory pressure): the consumer
    /// frees them.
    fn take_evictions(&mut self, residency: &ResidencyManager) {
        let mine: BTreeSet<AssetId> = self.entries.keys().copied().collect();
        let evictions = residency.take_evictions_of(&mine);
        for eviction in evictions {
            let level = eviction.level.unwrap_or(0);
            if let Some(entry) = self.entries.get_mut(&eviction.id) {
                entry.loaded.retain(|l, _| *l < level);
                if level < entry.resident {
                    entry.resident = level;
                    self.events.push(LevelEvent::Dropped {
                        id: eviction.id,
                        level,
                    });
                    self.stats.dropped += 1;
                }
            }
        }
    }

    fn update_wants(&mut self, residency: &ResidencyManager) {
        let threshold = self.settings.detail_pct.max(1) as f32 / 100.0;
        let ahead_s = self.settings.lookahead_ms as f32 / 1000.0;
        for (id, entry) in &mut self.entries {
            let now = nearest(&self.sources, &entry.asset, 0.0);
            let ahead = nearest(&self.sources, &entry.asset, ahead_s);
            entry.distance = now;
            residency.set_distance(*id, now.is_finite().then_some(now));
            entry.want_now = levels_for(
                &entry.asset.detail_m,
                self.view.pixels_per_metre(now),
                threshold,
            );
            entry.want_ahead = levels_for(
                &entry.asset.detail_m,
                self.view.pixels_per_metre(ahead),
                threshold,
            );
            entry.want_feedback = match entry.feedback {
                Some((level, at))
                    if self.tick.saturating_sub(at) <= u64::from(self.settings.feedback_frames) =>
                {
                    level + 1
                }
                _ => 0,
            };
        }
    }

    /// Takes finished reads; hands over each level once every coarser one is.
    fn collect(&mut self, residency: &ResidencyManager) {
        for (id, entry) in &mut self.entries {
            let mut finished = Vec::new();
            let mut failures = Vec::new();
            for (level, flight) in &entry.in_flight {
                match flight.handle.status() {
                    RequestStatus::Queued | RequestStatus::InFlight => {}
                    status => finished.push((*level, status)),
                }
            }
            for (level, status) in finished {
                let flight = entry.in_flight.remove(&level).expect("in flight");
                match status {
                    RequestStatus::Done => {
                        if let Some(bytes) = flight.handle.take_bytes() {
                            entry.loaded.insert(level, bytes);
                        }
                    }
                    RequestStatus::Failed(error) => {
                        entry.failed = Some(entry.failed.map_or(level, |f| f.min(level)));
                        self.stats.failed += 1;
                        failures.push(LevelEvent::Failed {
                            id: *id,
                            level,
                            error,
                        });
                    }
                    _ => {}
                }
            }
            while let Some(bytes) = entry.loaded.remove(&entry.resident) {
                self.events.push(LevelEvent::Ready {
                    id: *id,
                    level: entry.resident,
                    bytes,
                });
                self.stats.ready += 1;
                entry.resident += 1;
            }
            self.events.append(&mut failures);
            // Levels past a failed one can never be handed over.
            if let Some(failed) = entry.failed {
                let past: Vec<u8> = entry.loaded.range(failed..).map(|(l, _)| *l).collect();
                for level in past {
                    entry.loaded.remove(&level);
                }
                if entry.resident <= failed {
                    residency.remove_level(*id, failed);
                }
            }
        }
    }

    /// Cancels reads and drops levels finer than the asset still needs, with hysteresis.
    fn drop_unneeded(&mut self, residency: &ResidencyManager) {
        let slack = 1.0 + self.settings.hysteresis_pct as f32 / 100.0;
        let threshold = self.settings.detail_pct.max(1) as f32 / 100.0 / slack;
        for (id, entry) in &mut self.entries {
            let keep_now = levels_for(
                &entry.asset.detail_m,
                self.view.pixels_per_metre(entry.distance),
                threshold,
            );
            let keep = keep_now.max(entry.wanted());
            let unneeded: Vec<u8> = entry.in_flight.range(keep..).map(|(l, _)| *l).collect();
            for level in unneeded {
                let flight = entry.in_flight.remove(&level).expect("in flight");
                flight.handle.cancel();
                // A read that finished before the cancel was admitted: forget it.
                if flight.handle.status() == RequestStatus::Done {
                    residency.remove_level(*id, level);
                }
                self.stats.cancelled += 1;
            }
            let stale: Vec<u8> = entry.loaded.range(keep..).map(|(l, _)| *l).collect();
            for level in stale {
                entry.loaded.remove(&level);
            }
            if entry.resident > keep {
                self.events.push(LevelEvent::Dropped {
                    id: *id,
                    level: keep,
                });
                self.stats.dropped += 1;
                entry.resident = keep;
            }
            // Whatever the residency manager counts from `keep` on is gone: dropped here, or
            // read and discarded above.
            residency.remove_level(*id, keep);
        }
    }

    /// Asks for missing levels, most urgent first, while each category has room; a level that
    /// does not fit takes the finest level of a farther asset in its category.
    fn request(&mut self, io: &Io) {
        let residency = io.residency();
        let mut free: [i128; 7] = [0; 7];
        for usage in residency.usage() {
            free[usage.category as usize] = i128::from(usage.budget) - i128::from(usage.used);
        }
        let mut in_flight = 0usize;
        for entry in self.entries.values() {
            in_flight += entry.in_flight.len();
            for level in entry.in_flight.keys() {
                free[entry.asset.category as usize] -= i128::from(entry.sizes[usize::from(*level)]);
            }
        }
        // Reprioritise reads still queued; collect the levels to ask for.
        let mut wanted: Vec<(IoPriority, u32, AssetId, u8)> = Vec::new();
        for (id, entry) in &mut self.entries {
            let levels: Vec<u8> = entry.in_flight.keys().copied().collect();
            for level in levels {
                let priority = entry.priority(level);
                let flight = entry.in_flight.get_mut(&level).expect("in flight");
                if priority != flight.priority {
                    flight.handle.reprioritise(priority, Deadline::None);
                    flight.priority = priority;
                }
            }
            for level in entry.resident..entry.wanted() {
                if !entry.in_flight.contains_key(&level) && !entry.loaded.contains_key(&level) {
                    wanted.push((entry.priority(level), entry.distance.to_bits(), *id, level));
                }
            }
        }
        // Most urgent first, then nearest, then by id and coarse level first.
        // A distance is never negative, so its bits order as the distance does.
        wanted.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        let mut blocked: Vec<AssetId> = Vec::new();
        for (priority, _, id, level) in wanted {
            if in_flight >= self.settings.max_requests.max(1) as usize {
                break;
            }
            if blocked.contains(&id) {
                continue;
            }
            let (category, size, distance) = {
                let entry = &self.entries[&id];
                (
                    entry.asset.category,
                    i128::from(entry.sizes[usize::from(level)]),
                    entry.distance,
                )
            };
            let slot = category as usize;
            // Level 0 is the floor: it always loads.
            while level > 0 && free[slot] < size {
                match self.displace(residency, category, distance, id) {
                    Some(freed) => free[slot] += i128::from(freed),
                    None => break,
                }
            }
            if level > 0 && free[slot] < size {
                blocked.push(id);
                continue;
            }
            free[slot] -= size;
            let entry = self.entries.get_mut(&id).expect("entry");
            let handle = io.request(
                IoRequest::asset(id, level, priority)
                    .with_category(category)
                    .with_tag("stream"),
            );
            entry.in_flight.insert(level, InFlight { handle, priority });
            self.stats.requested += 1;
            in_flight += 1;
        }
    }

    /// Drops the finest resident level of the farthest asset in `category` that is farther
    /// than `distance` and holds more than level 0, to make room. Returns the bytes freed.
    fn displace(
        &mut self,
        residency: &ResidencyManager,
        category: StreamCategory,
        distance: f32,
        for_id: AssetId,
    ) -> Option<u64> {
        let (victim, _) = self
            .entries
            .iter()
            .filter(|(id, entry)| {
                **id != for_id
                    && entry.asset.category == category
                    && entry.resident > 1
                    && entry.distance > distance
                    && entry.want_feedback < entry.resident
            })
            .max_by(|a, b| a.1.distance.total_cmp(&b.1.distance).then(b.0.cmp(a.0)))
            .map(|(id, entry)| (*id, entry.distance))?;
        let entry = self.entries.get_mut(&victim).expect("victim");
        let level = entry.resident - 1;
        entry.resident = level;
        entry.loaded.retain(|l, _| *l < level);
        // Its finer reads would wait for the level it just lost.
        let finer: Vec<u8> = entry.in_flight.range(level..).map(|(l, _)| *l).collect();
        for l in finer {
            let flight = entry.in_flight.remove(&l).expect("in flight");
            flight.handle.cancel();
            self.stats.cancelled += 1;
        }
        let freed = residency.remove_level(victim, level);
        self.events.push(LevelEvent::Dropped { id: victim, level });
        self.stats.dropped += 1;
        self.stats.displaced += 1;
        Some(freed)
    }
}

/// Levels needed at `pixels_per_metre`: up to the coarsest level whose detail covers at most
/// `threshold_px` pixels, or every level when none does. At least 1.
pub fn levels_for(detail_m: &[f32], pixels_per_metre: f32, threshold_px: f32) -> u8 {
    let count = detail_m
        .iter()
        .position(|detail| detail * pixels_per_metre <= threshold_px)
        .map_or(detail_m.len(), |level| level + 1);
    count.clamp(1, MAX_STREAM_LEVELS) as u8
}

/// Metres from the nearest source, `ahead_s` seconds along its velocity, to the asset's
/// bounding sphere; infinite with no source.
fn nearest(sources: &[StreamSource], asset: &StreamedAsset, ahead_s: f32) -> f32 {
    sources
        .iter()
        .map(|source| {
            let mut sum = 0.0f64;
            for axis in 0..3 {
                let at = source.position[axis] + f64::from(source.velocity[axis] * ahead_s);
                let d = at - asset.center[axis];
                sum += d * d;
            }
            (sum.sqrt() as f32 - asset.radius).max(0.0)
        })
        .fold(f32::INFINITY, f32::min)
}
