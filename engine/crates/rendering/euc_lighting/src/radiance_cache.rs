//! The radiance cache of SDF GI (LGT-39): four clipmap levels of probes around the camera, each
//! level's probes twice as far apart as the one inside it, each probe holding the radiance
//! arriving from 64 directions in an 8 × 8 octahedral map. A probe's rays trace the global
//! distance-field clipmap (`sdf_clipmap.rs`); a hit reads the surface cache's radiance atlas
//! (LGT-09), a miss the sky. It gives the far field and multiple bounces to whatever gathers
//! from it: the surface cache's own bounce rays that leave the clipmap, and the screen probes
//! (LGT-40).
//!
//! Probes sit on an absolute world lattice and are stored toroidally by it, so a window that
//! follows the camera keeps every probe it still holds, and an origin shift (a whole number of
//! metres, so whole probes) moves nothing. Each frame a budget of probes is traced: probes new
//! to their window first, then those near where the scene changed, then round-robin: half of
//! what is left over the central half of the finest level, where the screen probes read, and
//! half over every probe (LGT-42: a light switched on reaches the probes around the camera in a
//! frame or two, not in a whole cycle of every level).
//!
//! Radiance is stored as RGB9E5 in a `u32`, packed and unpacked with integer operations on both
//! sides, so the twin ([`CpuRadianceCache`]) stores the bits the GPU does from the same input.
//!
//! Each texel also keeps how far its ray went before it hit something, four bits in eighths of
//! the level's spacing (15 when it went 15/8 spacings or more, past the farthest probe a read
//! uses, √3 spacings away), so a read weights each of the eight
//! probes around a point by whether that point is in the probe's view (LGT-42): a probe on the
//! far side of a wall, a floor or a roof sees that surface nearer than the point and drops out,
//! as DDGI's visibility test does with one ray a texel.

use std::collections::BTreeSet;

use euc_math::WorldPos;

use crate::sdf_clipmap::{Traced, WorldBounds};
use crate::surface_cache::{
    CacheLighting, CpuSurfaceCache, FrameInputs, FramePlan, SurfaceCache, TraceHit,
    SURFACE_CACHE_TRACE_M,
};

/// Levels of probes, finest first.
pub const RADIANCE_CACHE_LEVELS: usize = 4;
/// Texels a side of a probe's octahedral map.
pub const PROBE_SIDE: u32 = 8;
/// Texels, and rays, a probe.
pub const PROBE_TEXELS: usize = 64;
/// Most probes a side of a level.
pub const MAX_PROBES_PER_SIDE: u32 = 32;
/// Words of hit distances a probe: four bits a texel, eight a word, texel `t` in bits
/// `4 (t % 8)` of word `t / 8` (LGT-42).
pub const PROBE_DEPTH_WORDS: usize = PROBE_TEXELS / 8;
/// Hit distance codes a spacing: a code is `min(t / spacing × 8, 15)`, truncated.
pub const PROBE_DEPTH_SCALE: f32 = 8.0;
/// The code of a ray that went 15/8 spacings or more without a hit: open past any read.
pub const PROBE_DEPTH_OPEN: u32 = 15;
/// Over how much of a spacing past a texel's hit distance a read point fades from seen to
/// hidden.
pub const PROBE_VISIBILITY_RAMP: f32 = 0.5;
/// The spec's radiance cache memory, bytes.
pub const RADIANCE_CACHE_BUDGET_BYTES: u64 = 64 << 20;

/// What the radiance cache reads from settings (`r.gi.radiance_cache_*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadianceCacheSettings {
    /// Probes a side of each level (`r.gi.radiance_cache_probes`).
    pub probes: u32,
    /// The finest level's spacing, metres (`r.gi.radiance_cache_spacing_m`); each level doubles it.
    pub spacing_m: f32,
    /// Probes traced a frame (`r.gi.radiance_cache_update_probes`).
    pub update_probes: u32,
}

impl RadianceCacheSettings {
    pub fn from_lighting(s: &crate::settings::LightingSettings) -> Self {
        Self {
            probes: s.radiance_cache_probes,
            spacing_m: s.radiance_cache_spacing_m,
            update_probes: s.radiance_cache_update_probes,
        }
    }

    /// The settings as used: probes an even number from 8 to 32, the spacing a power of two
    /// metres from 1/4 to 8 (so whole-metre origin shifts are whole probes), at least one update.
    pub fn clamped(self) -> Self {
        let probes = (self.probes / 2 * 2).clamp(8, MAX_PROBES_PER_SIDE);
        let s = if self.spacing_m.is_finite() && self.spacing_m > 0.0 {
            self.spacing_m.clamp(0.25, 8.0)
        } else {
            1.0
        };
        Self {
            probes,
            spacing_m: 2f32.powi(s.log2().floor() as i32),
            update_probes: self.update_probes.max(1),
        }
    }

    /// Probes over every level.
    pub fn total(self) -> u32 {
        RADIANCE_CACHE_LEVELS as u32 * self.probes.pow(3)
    }

    /// Level `l`'s spacing, metres.
    pub fn spacing(self, level: usize) -> f64 {
        f64::from(self.spacing_m) * f64::from(1u32 << level)
    }

    /// Bytes of the probe buffer: a state word, 64 RGB9E5 texels and 8 words of hit distances
    /// a probe.
    pub fn bytes(self) -> u64 {
        u64::from(self.total()) * (PROBE_TEXELS + 1 + PROBE_DEPTH_WORDS) as u64 * 4
    }
}

impl Default for RadianceCacheSettings {
    fn default() -> Self {
        Self::from_lighting(&crate::settings::LightingSettings::default())
    }
}

/// One level of probes as a pass reads it, relative to a frame's origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProbeLevel {
    /// The window's lowest probe's cell corner, camera-relative metres; probe `i` of the window
    /// sits at `min + (i + 0.5) spacing`.
    pub min: [f32; 3],
    pub spacing: f32,
    /// The window's lowest world probe modulo the probes a side.
    pub wrap: [u32; 3],
}

/// One frame's probe work.
#[derive(Clone, Debug, Default)]
pub struct RadiancePlan {
    pub frame: u64,
    /// Camera-relative positions are relative to this (the surface cache plan's origin).
    pub origin: WorldPos,
    pub levels: [ProbeLevel; RADIANCE_CACHE_LEVELS],
    /// Probes to trace: `[x | y << 8 | z << 16 | level << 24, slot]`, `x, y, z` in the window.
    pub probes: Vec<[u32; 2]>,
    /// Slots whose probe left its window this frame: no data until traced again.
    pub invalidated: Vec<u32>,
    /// How many of `probes` were new to their window or near a change.
    pub priority: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadianceCacheStats {
    pub probes: u32,
    /// Probes traced by the last plan.
    pub updated: u32,
    /// Of those, new to their window or near a change.
    pub priority: u32,
    /// Probes holding no data yet.
    pub stale: u32,
    pub frames: u64,
    /// Bytes of the probe buffer.
    pub bytes: u64,
}

/// The radiance cache's CPU side: the windows and the schedule.
#[derive(Clone, Debug)]
pub struct RadianceCache {
    settings: RadianceCacheSettings,
    min_probe: [Option<[i64; 3]>; RADIANCE_CACHE_LEVELS],
    /// The world probe each slot's data is for.
    held: Vec<Option<[i64; 3]>>,
    /// Slots with no data for their window's probe: `(level, distance² from the window's
    /// centre in half probes, slot)`.
    stale: BTreeSet<(u32, u32, u32)>,
    /// Slots near a change, to trace soon.
    near_change: BTreeSet<u32>,
    /// Regions to refresh at the next plan ([`Self::invalidate`]).
    invalidated: Vec<WorldBounds>,
    cursor: u32,
    /// The round-robin over the central half of the finest level (LGT-42).
    near_cursor: u32,
    frame: u64,
    stats: RadianceCacheStats,
}

impl RadianceCache {
    pub fn new(settings: RadianceCacheSettings) -> Self {
        let settings = settings.clamped();
        Self {
            settings,
            min_probe: [None; RADIANCE_CACHE_LEVELS],
            held: vec![None; settings.total() as usize],
            stale: BTreeSet::new(),
            near_change: BTreeSet::new(),
            invalidated: Vec::new(),
            cursor: 0,
            near_cursor: 0,
            frame: 0,
            stats: RadianceCacheStats::default(),
        }
    }

    pub fn settings(&self) -> RadianceCacheSettings {
        self.settings
    }

    /// New settings; a new layout starts the cache over.
    pub fn set_settings(&mut self, settings: RadianceCacheSettings) {
        let settings = settings.clamped();
        if settings.probes != self.settings.probes || settings.spacing_m != self.settings.spacing_m
        {
            *self = Self::new(settings);
        } else {
            self.settings = settings;
        }
    }

    pub fn stats(&self) -> RadianceCacheStats {
        self.stats
    }

    /// Traces the probes near `bounds` before the round-robin at the next plan, as if the scene
    /// changed there (a light switched off, a door opened): the spec's `invalidate`.
    pub fn invalidate(&mut self, bounds: WorldBounds) {
        self.invalidated.push(bounds);
    }

    /// Level `l`'s window: its lowest world probe, once placed.
    pub fn window_min(&self, level: usize) -> Option<[i64; 3]> {
        self.min_probe.get(level).copied().flatten()
    }

    fn window(&self, level: usize, camera: WorldPos) -> [i64; 3] {
        let s = self.settings.spacing(level);
        let half = i64::from(self.settings.probes / 2);
        [camera.0.x, camera.0.y, camera.0.z].map(|x| (x / s).floor() as i64 - half)
    }

    /// The storage slot of world probe `g` of level `l`.
    pub fn slot(&self, level: usize, g: [i64; 3]) -> u32 {
        let p = i64::from(self.settings.probes);
        let s = g.map(|v| v.rem_euclid(p) as u32);
        let n = self.settings.probes;
        level as u32 * n * n * n + s[0] + n * (s[1] + n * s[2])
    }

    /// The world probe a slot is for in its level's current window.
    fn slot_probe(&self, slot: u32) -> Option<(usize, [i64; 3], [u32; 3])> {
        let n = self.settings.probes;
        let level = (slot / (n * n * n)) as usize;
        let mp = self.min_probe.get(level).copied().flatten()?;
        let r = slot % (n * n * n);
        let s = [r % n, r / n % n, r / (n * n)];
        let p = i64::from(n);
        let g: [i64; 3] = std::array::from_fn(|k| {
            let base = mp[k] - mp[k].rem_euclid(p);
            let g = base + i64::from(s[k]);
            if g < mp[k] {
                g + p
            } else {
                g
            }
        });
        let local = [0, 1, 2].map(|k| (g[k] - mp[k]) as u32);
        Some((level, g, local))
    }

    /// Each level's window relative to `origin`.
    pub fn levels(&self, origin: WorldPos) -> [ProbeLevel; RADIANCE_CACHE_LEVELS] {
        let p = i64::from(self.settings.probes);
        std::array::from_fn(|l| {
            let Some(mp) = self.min_probe[l] else {
                return ProbeLevel::default();
            };
            let s = self.settings.spacing(l);
            let o = [origin.0.x, origin.0.y, origin.0.z];
            ProbeLevel {
                min: [0, 1, 2].map(|k| (mp[k] as f64 * s - o[k]) as f32),
                spacing: s as f32,
                wrap: mp.map(|m| m.rem_euclid(p) as u32),
            }
        })
    }

    /// Moves the windows to the surface cache plan's origin (the camera), marks the probes near
    /// its changes, and picks this frame's probes.
    pub fn plan(&mut self, surface: &FramePlan) -> RadiancePlan {
        self.frame += 1;
        let camera = surface.origin;
        let n = self.settings.probes;
        let per_level = n * n * n;
        let mut invalidated = Vec::new();
        for l in 0..RADIANCE_CACHE_LEVELS {
            let new = self.window(l, camera);
            if self.min_probe[l] == Some(new) {
                continue;
            }
            self.min_probe[l] = Some(new);
            for r in 0..per_level {
                let slot = l as u32 * per_level + r;
                let (_, g, local) = self.slot_probe(slot).expect("placed");
                if self.held[slot as usize] != Some(g) {
                    if self.held[slot as usize].is_some() {
                        invalidated.push(slot);
                    }
                    self.held[slot as usize] = None;
                    let d2 = local.iter().map(|&x| (2 * x + 1).abs_diff(n).pow(2)).sum();
                    self.stale.insert((l as u32, d2, slot));
                    self.near_change.remove(&slot);
                }
            }
            // Stale entries of slots that now hold their probe, or moved, are dropped below.
        }
        let extra = std::mem::take(&mut self.invalidated);
        for b in surface.changed.iter().chain(&extra) {
            for l in 0..RADIANCE_CACHE_LEVELS {
                let s = self.settings.spacing(l);
                let mp = self.min_probe[l].expect("placed above");
                let p = i64::from(n);
                // Probes whose cell is within a spacing of the box.
                let lo = [0, 1, 2].map(|k| (((b.0[k] - s) / s).floor() as i64).max(mp[k]));
                let hi = [0, 1, 2].map(|k| (((b.1[k] + s) / s).floor() as i64).min(mp[k] + p - 1));
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            let slot = self.slot(l, [x, y, z]);
                            if self.held[slot as usize].is_some() {
                                self.near_change.insert(slot);
                            }
                        }
                    }
                }
            }
        }
        // The schedule.
        let budget = self.settings.update_probes.min(self.settings.total()) as usize;
        let mut chosen: Vec<u32> = Vec::with_capacity(budget);
        let mut taken = BTreeSet::new();
        let mut keep_stale = BTreeSet::new();
        for &(l, d2, slot) in &self.stale {
            if self.held[slot as usize].is_some() {
                continue;
            }
            if chosen.len() < budget && taken.insert(slot) {
                chosen.push(slot);
            } else {
                keep_stale.insert((l, d2, slot));
            }
        }
        self.stale = keep_stale;
        while chosen.len() < budget {
            let Some(slot) = self.near_change.pop_first() else {
                break;
            };
            if taken.insert(slot) {
                chosen.push(slot);
            }
        }
        let priority = chosen.len() as u32;
        // The central half of the finest level, a side of n / 2 probes around the camera.
        let near_budget = chosen.len() + (budget - chosen.len()) / 2;
        let side = (n / 2).max(1);
        let near_total = side * side * side;
        let mp0 = self.min_probe[0].expect("placed above");
        let mut scanned = 0;
        while chosen.len() < near_budget && scanned < near_total {
            let r = self.near_cursor % near_total;
            self.near_cursor = (r + 1) % near_total;
            scanned += 1;
            let local = [r % side, r / side % side, r / (side * side)].map(|v| v + n / 4);
            let slot = self.slot(0, [0, 1, 2].map(|k| mp0[k] + i64::from(local[k])));
            if self.held[slot as usize].is_some() && taken.insert(slot) {
                chosen.push(slot);
            }
        }
        let total = self.settings.total();
        let mut scanned = 0;
        while chosen.len() < budget && scanned < total {
            let slot = self.cursor;
            self.cursor = (self.cursor + 1) % total;
            scanned += 1;
            if self.held[slot as usize].is_some() && taken.insert(slot) {
                chosen.push(slot);
            }
        }
        let mut probes = Vec::with_capacity(chosen.len());
        for slot in chosen {
            let (l, g, local) = self.slot_probe(slot).expect("placed");
            self.held[slot as usize] = Some(g);
            probes.push([
                local[0] | local[1] << 8 | local[2] << 16 | (l as u32) << 24,
                slot,
            ]);
        }
        self.stats = RadianceCacheStats {
            probes: total,
            updated: probes.len() as u32,
            priority,
            stale: self.stale.len() as u32,
            frames: self.frame,
            bytes: self.settings.bytes(),
        };
        RadiancePlan {
            frame: self.frame,
            origin: camera,
            levels: self.levels(camera),
            probes,
            invalidated,
            priority,
        }
    }
}

// ----- RGB9E5 and the octahedral map, as the WGSL does them -----

/// `2^e` for `e` in the normal range, built from its bits.
fn exp2i(e: i32) -> f32 {
    f32::from_bits(((e + 127) as u32) << 23)
}

/// Packs linear radiance as RGB9E5 (shared exponent, 9-bit mantissas, rounded to nearest),
/// with integer operations only.
pub fn pack_rgb9e5(c: [f32; 3]) -> u32 {
    const MAX: f32 = 65408.0; // (511 / 512) × 2^16
    let c = c.map(|v| if v > 0.0 { v.min(MAX) } else { 0.0 });
    let m = c[0].max(c[1]).max(c[2]);
    if m <= 0.0 {
        return 0;
    }
    // floor(log2(m)) from the bits, at least -16.
    let fl = ((m.to_bits() >> 23) as i32 - 127).max(-16);
    let mut e = fl + 1 + 15;
    let mut scale = exp2i(24 - e); // 1 / 2^(e - 15 - 9)
    if (m * scale + 0.5).floor() >= 512.0 {
        e += 1;
        scale *= 0.5;
    }
    let q = c.map(|v| ((v * scale + 0.5).floor() as u32).min(511));
    q[0] | q[1] << 9 | q[2] << 18 | (e as u32) << 27
}

/// Unpacks [`pack_rgb9e5`].
pub fn unpack_rgb9e5(v: u32) -> [f32; 3] {
    let e = (v >> 27) as i32;
    let s = exp2i(e - 24);
    [v & 511, v >> 9 & 511, v >> 18 & 511].map(|m| m as f32 * s)
}

fn sgn(v: f32) -> f32 {
    if v < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// The direction of octahedral texel `(i, j)`'s centre, y up.
pub fn octahedral_dir(i: u32, j: u32) -> [f32; 3] {
    let fx = (2 * i + 1) as f32 * 0.125 - 1.0;
    let fy = (2 * j + 1) as f32 * 0.125 - 1.0;
    let mut n = [fx, 1.0 - fx.abs() - fy.abs(), fy];
    if n[1] < 0.0 {
        n[0] = (1.0 - fy.abs()) * sgn(fx);
        n[2] = (1.0 - fx.abs()) * sgn(fy);
    }
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n.map(|v| v * (1.0 / l))
}

/// The octahedral texel `x + 8 y` holding direction `d`.
pub fn octahedral_texel(d: [f32; 3]) -> u32 {
    let s = d[0].abs() + d[1].abs() + d[2].abs();
    let mut o = [d[0] / s, d[2] / s];
    if d[1] < 0.0 {
        o = [
            (1.0 - o[1].abs()) * sgn(o[0]),
            (1.0 - o[0].abs()) * sgn(o[1]),
        ];
    }
    let i = (((o[0] * 0.5 + 0.5) * 8.0) as u32).min(7);
    let j = (((o[1] * 0.5 + 0.5) * 8.0) as u32).min(7);
    i + PROBE_SIDE * j
}

// ----- the twin -----

/// Probe state words: traced, and inside geometry.
pub const PROBE_VALID: u32 = 1;
pub const PROBE_INSIDE: u32 = 2;

/// The hit distance code of a probe ray that hit at `t` metres, at a level of `spacing` metres
/// (the WGSL's `rc_depth_code`).
pub fn probe_depth_code(t: f32, spacing: f32) -> u32 {
    (t / spacing * PROBE_DEPTH_SCALE).min(PROBE_DEPTH_OPEN as f32) as u32
}

/// The CPU twin of the GPU probe buffer: a state word a probe, then 64 RGB9E5 texels a probe,
/// then 8 words of hit distance codes a probe.
#[derive(Clone, Debug)]
pub struct CpuRadianceCache {
    probes: u32,
    words: Vec<u32>,
    levels: [ProbeLevel; RADIANCE_CACHE_LEVELS],
}

impl CpuRadianceCache {
    pub fn new(cache: &RadianceCache) -> Self {
        let total = cache.settings().total() as usize;
        Self {
            probes: cache.settings().probes,
            words: vec![0; total * (PROBE_TEXELS + 1 + PROBE_DEPTH_WORDS)],
            levels: [ProbeLevel::default(); RADIANCE_CACHE_LEVELS],
        }
    }

    /// The buffer's words, as the GPU's.
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    fn total(&self) -> usize {
        RADIANCE_CACHE_LEVELS * (self.probes as usize).pow(3)
    }

    /// Probes a side of each level.
    pub(crate) fn per_side(&self) -> u32 {
        self.probes
    }

    /// The windows of the frame begun last.
    pub(crate) fn levels(&self) -> &[ProbeLevel; RADIANCE_CACHE_LEVELS] {
        &self.levels
    }

    /// A slot's state word.
    pub fn state(&self, slot: u32) -> u32 {
        self.words[slot as usize]
    }

    /// A slot's radiance, texel `x + 8 y`.
    pub fn texel(&self, slot: u32, texel: u32) -> [f32; 3] {
        unpack_rgb9e5(self.words[self.total() + slot as usize * PROBE_TEXELS + texel as usize])
    }

    /// A slot's hit distance code for texel `x + 8 y`.
    pub fn depth_code(&self, slot: u32, texel: u32) -> u32 {
        let w = self.words[self.total() * (PROBE_TEXELS + 1)
            + slot as usize * PROBE_DEPTH_WORDS
            + texel as usize / 8];
        (w >> (4 * (texel % 8))) & 0xf
    }

    /// Applies the plan's invalidations and takes its windows: what the frame's surface cache
    /// update reads.
    pub fn begin_frame(&mut self, plan: &RadiancePlan) {
        for &slot in &plan.invalidated {
            self.words[slot as usize] = 0;
        }
        self.levels = plan.levels;
    }

    /// Radiance arriving at camera-relative `p` from direction `d`: the probes of the finest
    /// level whose window holds the eight around `p` (else the coarsest, clamped), trilinear over
    /// the traced ones outside geometry, each weighted by whether `p` is in its view (its texel
    /// toward `p` hit nothing nearer); `None` where none sees `p`.
    pub fn sample(&self, p: [f32; 3], d: [f32; 3]) -> Option<[f32; 3]> {
        sample_probes(self.probes, &self.levels, p, d, |i| self.words[i])
    }

    /// Traces the plan's probes, after the surface cache's update of the same frame.
    pub fn apply(
        &mut self,
        cache: &SurfaceCache,
        surface_plan: &FramePlan,
        plan: &RadiancePlan,
        surface: &CpuSurfaceCache,
        lighting: &CacheLighting,
    ) {
        self.begin_frame(plan);
        let scene = cache.pack(surface_plan.origin);
        let frame = FrameInputs::new(surface_plan, lighting, cache.settings().bounce_rays);
        let total = self.total();
        for &[packed, slot] in &plan.probes {
            let local = [packed & 0xff, packed >> 8 & 0xff, packed >> 16 & 0xff];
            let lv = &plan.levels[(packed >> 24) as usize];
            let pos = [0, 1, 2].map(|k| lv.min[k] + (local[k] as f32 + 0.5) * lv.spacing);
            let inside = crate::surface_cache::inside(cache, &scene, pos);
            let mut codes = [0u32; PROBE_TEXELS];
            for j in 0..PROBE_SIDE {
                for i in 0..PROBE_SIDE {
                    let code = &mut codes[(i + PROBE_SIDE * j) as usize];
                    let radiance = if inside {
                        [0.0; 3]
                    } else {
                        let d = octahedral_dir(i, j);
                        match crate::surface_cache::trace(
                            cache,
                            &scene,
                            pos,
                            d,
                            SURFACE_CACHE_TRACE_M,
                        ) {
                            Traced::Hit { t, instance } => {
                                *code = probe_depth_code(t, lv.spacing);
                                surface.hit_radiance(
                                    cache,
                                    &scene,
                                    surface.radiance(),
                                    pos,
                                    d,
                                    TraceHit { t, instance },
                                )
                            }
                            Traced::Miss | Traced::Escaped { .. } => {
                                *code = PROBE_DEPTH_OPEN;
                                if d[1] >= 0.0 {
                                    frame.sky_up
                                } else {
                                    frame.sky_down
                                }
                            }
                        }
                    };
                    self.words
                        [total + slot as usize * PROBE_TEXELS + (i + PROBE_SIDE * j) as usize] =
                        pack_rgb9e5(radiance);
                }
            }
            let depths = total * (PROBE_TEXELS + 1) + slot as usize * PROBE_DEPTH_WORDS;
            for (w, c) in codes.chunks(8).enumerate() {
                self.words[depths + w] = c.iter().enumerate().fold(0, |a, (k, v)| a | v << (4 * k));
            }
            self.words[slot as usize] = if inside { PROBE_INSIDE } else { PROBE_VALID };
        }
    }
}

/// [`CpuRadianceCache::sample`] over any word reader (the WGSL's `rc_sample`, step for step).
pub(crate) fn sample_probes(
    n: u32,
    levels: &[ProbeLevel; RADIANCE_CACHE_LEVELS],
    p: [f32; 3],
    d: [f32; 3],
    word: impl Fn(usize) -> u32,
) -> Option<[f32; 3]> {
    sample_probes_weighted(n, levels, p, d, word).map(|(c, _)| c)
}

/// [`sample_probes`] and the share of the trilinear weight its probes kept after the
/// visibility test (0 to 1): how much of the cache around `p` sees it (LGT-44).
pub(crate) fn sample_probes_weighted(
    n: u32,
    levels: &[ProbeLevel; RADIANCE_CACHE_LEVELS],
    p: [f32; 3],
    d: [f32; 3],
    word: impl Fn(usize) -> u32,
) -> Option<([f32; 3], f32)> {
    let nf = n as f32;
    let mut level = RADIANCE_CACHE_LEVELS - 1;
    for (l, lv) in levels.iter().enumerate() {
        if lv.spacing <= 0.0 {
            return None;
        }
        let fits = (0..3).all(|k| {
            let u = (p[k] - lv.min[k]) / lv.spacing - 0.5;
            u >= 0.0 && u < nf - 1.0
        });
        if fits {
            level = l;
            break;
        }
    }
    let lv = &levels[level];
    let mut base = [0u32; 3];
    let mut frac = [0.0f32; 3];
    for k in 0..3 {
        let u = ((p[k] - lv.min[k]) / lv.spacing - 0.5).clamp(0.0, nf - 1.0);
        let b = (u.floor() as u32).min(n - 2);
        base[k] = b;
        frac[k] = (u - b as f32).clamp(0.0, 1.0);
    }
    let texel = octahedral_texel(d) as usize;
    let total = RADIANCE_CACHE_LEVELS * (n as usize).pow(3);
    let mut sum = [0.0f32; 3];
    let mut weight = 0.0f32;
    for corner in 0..8u32 {
        let o = [corner & 1, corner >> 1 & 1, corner >> 2];
        let mut w = 1.0f32;
        for k in 0..3 {
            w *= if o[k] == 1 { frac[k] } else { 1.0 - frac[k] };
        }
        let s = [0, 1, 2].map(|k| (base[k] + o[k] + lv.wrap[k]) % n);
        let slot = level * (n as usize).pow(3) + (s[0] + n * (s[1] + n * s[2])) as usize;
        if word(slot) != PROBE_VALID || w <= 0.0 {
            continue;
        }
        // Visibility (LGT-42): the probe's ray toward `p` against `p`'s distance from it.
        let q = [0, 1, 2].map(|k| lv.min[k] + ((base[k] + o[k]) as f32 + 0.5) * lv.spacing);
        let v = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        let dist = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if dist > 1e-4 {
            let inv = 1.0 / dist;
            let tq = octahedral_texel([v[0] * inv, v[1] * inv, v[2] * inv]) as usize;
            let packed = word(total * (PROBE_TEXELS + 1) + slot * PROBE_DEPTH_WORDS + tq / 8);
            let code = (packed >> (4 * (tq % 8))) & 0xf;
            if code < PROBE_DEPTH_OPEN {
                let hit = code as f32 * (1.0 / PROBE_DEPTH_SCALE) * lv.spacing;
                w *= (1.0 - (dist - hit) / (PROBE_VISIBILITY_RAMP * lv.spacing)).clamp(0.0, 1.0);
            }
        }
        if w <= 0.0 {
            continue;
        }
        let c = unpack_rgb9e5(word(total + slot * PROBE_TEXELS + texel));
        for k in 0..3 {
            sum[k] += c[k] * w;
        }
        weight += w;
    }
    (weight > 1e-4).then(|| (sum.map(|v| v * (1.0 / weight)), weight))
}

/// The bounds of a region in world space, from its centre and half extent (tests and tools).
pub fn bounds_around(centre: WorldPos, half: f64) -> WorldBounds {
    let c = [centre.0.x, centre.0.y, centre.0.z];
    (c.map(|v| v - half), c.map(|v| v + half))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb9e5_round_trips_within_its_precision() {
        for c in [
            [0.0, 0.0, 0.0],
            [1.0, 0.5, 0.25],
            [1000.0, 3.0, 0.001],
            [65408.0, 0.0, 1.0],
            [1e-6, 2e-6, 0.0],
            [0.75, 0.75, 0.75],
        ] {
            let back = unpack_rgb9e5(pack_rgb9e5(c));
            let m = c[0].max(c[1]).max(c[2]);
            for k in 0..3 {
                assert!(
                    (back[k] - c[k]).abs() <= m / 512.0 + 3e-8,
                    "{c:?} -> {back:?}"
                );
            }
        }
        // Exact for small integers and halves.
        assert_eq!(unpack_rgb9e5(pack_rgb9e5([3.0, 1.5, 0.5])), [3.0, 1.5, 0.5]);
        assert_eq!(pack_rgb9e5([-1.0, 0.0, 0.0]), 0);
    }

    #[test]
    fn octahedral_texels_round_trip() {
        let mut seen = BTreeSet::new();
        for j in 0..PROBE_SIDE {
            for i in 0..PROBE_SIDE {
                let d = octahedral_dir(i, j);
                assert!((d[0] * d[0] + d[1] * d[1] + d[2] * d[2] - 1.0).abs() < 1e-5);
                assert_eq!(octahedral_texel(d), i + PROBE_SIDE * j);
                seen.insert([d[0].to_bits(), d[1].to_bits(), d[2].to_bits()]);
            }
        }
        assert_eq!(seen.len(), PROBE_TEXELS);
        assert_eq!(octahedral_texel([0.0, 1.0, 0.0]) / PROBE_SIDE, 4);
    }

    #[test]
    fn settings_clamp_and_size() {
        let s = RadianceCacheSettings {
            probes: 33,
            spacing_m: 1.5,
            update_probes: 0,
        }
        .clamped();
        assert_eq!((s.probes, s.spacing_m, s.update_probes), (32, 1.0, 1));
        assert_eq!(s.total(), 4 * 32 * 32 * 32);
        assert_eq!(s.bytes(), 4 * 32768 * (65 + 8) * 4);
    }
}
