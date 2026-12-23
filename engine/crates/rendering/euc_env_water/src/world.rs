//! [`WaterWorld`]: the bodies and the ocean of one world, answering [`WaterQuery`].

use std::collections::BTreeMap;

use euc_math::{DAabb, Vec3, WorldPos};

use crate::body::{Compiled, WaterBody, WaterBodyId};
use crate::kernel::BLOCK;
use crate::waves::{GerstnerWave, OceanSettings, Phases, SurfacePoint, WaveSet};
use crate::{WaterError, WaterQuery, WaterSample};

/// Metres per cell of the index from the ground plane to the bodies over it.
const BODY_CELL_M: f64 = 256.0;
/// Cells a bounds query walks before it tests every body instead.
const MAX_QUERY_CELLS: i64 = 4_096;

struct Entry {
    id: WaterBodyId,
    body: WaterBody,
    compiled: Compiled,
    bounds: Option<DAabb>,
}

/// The ocean's waves now, and the ones they are turning from.
struct Ocean {
    settings: OceanSettings,
    waves: WaveSet,
    from_tick: u64,
    blend_ticks: u32,
    previous: Option<WaveSet>,
}

/// The ocean at one tick: which wave sets to evaluate and how to mix them.
struct OceanAt<'a> {
    current: (&'a WaveSet, Phases),
    /// The set being turned from and its share, while a change blends in.
    previous: Option<(&'a WaveSet, Phases, f64)>,
}

/// The sea at one tick, for a renderer: what `sample` evaluates, before it is evaluated.
/// [`WaterWorld::ocean_surface`] makes it.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanSurface {
    pub now: OceanWaveState,
    /// While a change of sea blends in: the sea being turned from and its share of the answer.
    pub from: Option<(OceanWaveState, f64)>,
}

/// One set of waves at an instant. A wave of wavenumber `k = TAU / wavelength_m` has the phase
/// `k * direction · (x, z) - sqrt(GRAVITY * k) * time_s + phase_rad`.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanWaveState {
    pub sea_level_m: f64,
    /// The list the set was built from, directions made unit.
    pub waves: Vec<GerstnerWave>,
    pub time_s: f64,
}

/// The ocean's answer at a point: surface height, normal, flow and depth.
type OceanValue = (f64, Vec3, Vec3, f32);

impl OceanAt<'_> {
    fn value(set: &WaveSet, p: SurfacePoint) -> OceanValue {
        (
            set.sea_level_m + p.height_m,
            p.normal,
            p.velocity,
            set.depth_m,
        )
    }

    /// The current sea, mixed with the one it is turning from while a change blends in.
    fn mix(now: OceanValue, then: OceanValue, share: f64) -> OceanValue {
        let w = 1.0 - share;
        let mix = |a: Vec3, b: Vec3| a * (1.0 - w as f32) + b * w as f32;
        let depth = if now.3.is_finite() && then.3.is_finite() {
            then.3 + (now.3 - then.3) * w as f32
        } else {
            now.3
        };
        (
            then.0 + (now.0 - then.0) * w,
            mix(then.1, now.1).normalize_or_zero(),
            mix(then.2, now.2),
            depth,
        )
    }

    fn sample(&self, x: f64, z: f64) -> OceanValue {
        let (set, phases) = (self.current.0, &self.current.1);
        let now = Self::value(set, set.eval(phases, x, z));
        let Some((set, phases, share)) = &self.previous else {
            return now;
        };
        Self::mix(now, Self::value(set, set.eval(phases, x, z)), *share)
    }

    /// [`OceanAt::sample`] at a block of points: the same bits, point for point.
    fn sample_block(&self, x: &[f64; BLOCK], z: &[f64; BLOCK]) -> [OceanValue; BLOCK] {
        let mut points = [SurfacePoint::FLAT; BLOCK];
        let (set, phases) = (self.current.0, &self.current.1);
        set.eval_block(phases, x, z, &mut points);
        let now = points.map(|p| Self::value(set, p));
        let Some((set, phases, share)) = &self.previous else {
            return now;
        };
        set.eval_block(phases, x, z, &mut points);
        std::array::from_fn(|i| Self::mix(now[i], Self::value(set, points[i]), *share))
    }
}

/// The winner so far at a point, and its sample.
type Best = Option<(Key, WaterSample)>;

fn offer(best: &mut Best, key: Key, sample: WaterSample) {
    let wins = match best {
        None => true,
        Some((k, _)) => key
            .0
            .cmp(&k.0)
            .then(key.1.total_cmp(&k.1))
            .then(key.2.cmp(&k.2))
            .is_gt(),
    };
    if wins {
        *best = Some((key, sample));
    }
}

/// Points of a batch waiting for the ocean, answered a block at a time.
struct Pending {
    slot: [usize; BLOCK],
    best: [Best; BLOCK],
    x: [f64; BLOCK],
    z: [f64; BLOCK],
    len: usize,
}

/// The water of one world: its bodies and its ocean. Immutable while it is sampled, so any
/// number of jobs read it at once without locks; bodies are inserted and removed between
/// ticks as their cells stream.
///
/// Time is the simulation's: tick `n` is `n / tick_hz` seconds, not game time (which a
/// time scale speeds up). The answer for a tick is a pure function of the world's bodies, its
/// ocean settings and the tick, so a server and its clients agree bit for bit.
pub struct WaterWorld {
    tick_hz: u32,
    ocean: Ocean,
    /// Sorted by id.
    bodies: Vec<Entry>,
    /// Indices into `bodies` of the ocean bodies.
    oceans: Vec<u32>,
    /// Ground cell to indices into `bodies` of the other bodies over it.
    cells: CellIndex,
}

impl WaterWorld {
    /// An empty world whose ticks run at `tick_hz`, with a calm sea at level 0.
    pub fn new(tick_hz: u32) -> Result<WaterWorld, WaterError> {
        if tick_hz == 0 {
            return Err(WaterError::BadTickRate);
        }
        let settings = OceanSettings::calm(0.0);
        let waves = WaveSet::new(&settings)?;
        Ok(WaterWorld {
            tick_hz,
            ocean: Ocean {
                settings,
                waves,
                from_tick: 0,
                blend_ticks: 0,
                previous: None,
            },
            bodies: Vec::new(),
            oceans: Vec::new(),
            cells: CellIndex::default(),
        })
    }

    pub fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    /// Seconds of simulation at `tick`.
    pub fn time_s(&self, tick: u64) -> f64 {
        tick as f64 / f64::from(self.tick_hz)
    }

    /// Sets the ocean from `at_tick` on, blending from the settings before over
    /// `blend_ticks` (0 changes at once). Server and clients must make the same calls with
    /// the same ticks. One change is remembered: ticks before `at_tick` answer with the
    /// settings it replaced, so a rollback of a few ticks reads what it read before.
    pub fn set_ocean(
        &mut self,
        settings: OceanSettings,
        at_tick: u64,
        blend_ticks: u32,
    ) -> Result<(), WaterError> {
        let waves = WaveSet::new(&settings)?;
        let previous = std::mem::replace(&mut self.ocean.waves, waves);
        self.ocean.settings = settings;
        self.ocean.from_tick = at_tick;
        self.ocean.blend_ticks = blend_ticks;
        self.ocean.previous = Some(previous);
        Ok(())
    }

    pub fn ocean(&self) -> &OceanSettings {
        &self.ocean.settings
    }

    /// Adds a body. Its id must be new to the world.
    pub fn insert(&mut self, id: WaterBodyId, body: WaterBody) -> Result<(), WaterError> {
        let at = match self.bodies.binary_search_by_key(&id, |e| e.id) {
            Ok(_) => return Err(WaterError::DuplicateBody(id)),
            Err(at) => at,
        };
        let compiled = Compiled::new(&body.shape)?;
        let bounds = compiled.bounds();
        self.bodies.insert(
            at,
            Entry {
                id,
                body,
                compiled,
                bounds,
            },
        );
        self.reindex();
        Ok(())
    }

    /// Removes a body, returning it.
    pub fn remove(&mut self, id: WaterBodyId) -> Option<WaterBody> {
        let at = self.bodies.binary_search_by_key(&id, |e| e.id).ok()?;
        let entry = self.bodies.remove(at);
        self.reindex();
        Some(entry.body)
    }

    pub fn body(&self, id: WaterBodyId) -> Option<&WaterBody> {
        let at = self.bodies.binary_search_by_key(&id, |e| e.id).ok()?;
        Some(&self.bodies[at].body)
    }

    /// Every body, by id.
    pub fn bodies(&self) -> impl ExactSizeIterator<Item = (WaterBodyId, &WaterBody)> + '_ {
        self.bodies.iter().map(|e| (e.id, &e.body))
    }

    /// The bodies whose bounds meet `bounds`, by id. The ocean meets anything that reaches
    /// down to its highest crest.
    pub fn bodies_in(&self, bounds: &DAabb, out: &mut Vec<WaterBodyId>) {
        out.clear();
        let ocean_top = self.ocean_top();
        for entry in &self.bodies {
            let meets = match &entry.bounds {
                Some(b) => b.intersects(*bounds),
                None => bounds.min.0.y <= ocean_top,
            };
            if meets {
                out.push(entry.id);
            }
        }
    }

    /// The highest any crest of the ocean reaches, over its current waves and those it may
    /// still be turning from.
    fn ocean_top(&self) -> f64 {
        let top = |s: &WaveSet| s.sea_level_m + s.max_amplitude_m;
        let now = top(&self.ocean.waves);
        match &self.ocean.previous {
            Some(previous) => now.max(top(previous)),
            None => now,
        }
    }

    fn reindex(&mut self) {
        self.oceans.clear();
        let mut cells: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();
        for (index, entry) in self.bodies.iter().enumerate() {
            let Some(b) = &entry.bounds else {
                self.oceans.push(index as u32);
                continue;
            };
            for cx in body_cell(b.min.0.x)..=body_cell(b.max.0.x) {
                for cz in body_cell(b.min.0.z)..=body_cell(b.max.0.z) {
                    cells.entry((cx, cz)).or_default().push(index as u32);
                }
            }
        }
        self.cells = CellIndex::new(&cells);
    }

    fn ocean_at(&self, tick: u64) -> OceanAt<'_> {
        let t = self.time_s(tick);
        let ocean = &self.ocean;
        let current = (&ocean.waves, ocean.waves.phases(t));
        let Some(previous) = &ocean.previous else {
            return OceanAt {
                current,
                previous: None,
            };
        };
        if tick < ocean.from_tick {
            return OceanAt {
                current: (previous, previous.phases(t)),
                previous: None,
            };
        }
        let into = tick - ocean.from_tick;
        if into >= u64::from(ocean.blend_ticks) {
            return OceanAt {
                current,
                previous: None,
            };
        }
        let share = 1.0 - into as f64 / f64::from(ocean.blend_ticks);
        OceanAt {
            current,
            previous: Some((previous, previous.phases(t), share)),
        }
    }

    /// The sea at `tick` for a renderer, or `None` without a [`crate::WaterShape::Ocean`] body.
    /// `alpha` is how far to go toward the next tick, clamped to 0 to 1: at 0 the surface is
    /// what [`WaterQuery::sample`] answers at `tick`, to the bit.
    pub fn ocean_surface(&self, tick: u64, alpha: f64) -> Option<OceanSurface> {
        if self.oceans.is_empty() {
            return None;
        }
        let alpha = if alpha.is_nan() {
            0.0
        } else {
            alpha.clamp(0.0, 1.0)
        };
        let time_s = (tick as f64 + alpha) / f64::from(self.tick_hz);
        let state = |set: &WaveSet| OceanWaveState {
            sea_level_m: set.sea_level_m,
            waves: set.waves.clone(),
            time_s,
        };
        let ocean = &self.ocean;
        let now = |set| OceanSurface {
            now: state(set),
            from: None,
        };
        let Some(previous) = &ocean.previous else {
            return Some(now(&ocean.waves));
        };
        if tick < ocean.from_tick {
            return Some(now(previous));
        }
        let into = (tick - ocean.from_tick) as f64 + alpha;
        let blend = f64::from(ocean.blend_ticks);
        if into >= blend {
            return Some(now(&ocean.waves));
        }
        Some(OceanSurface {
            now: state(&ocean.waves),
            from: Some((state(previous), 1.0 - into / blend)),
        })
    }

    /// The bodies other than the ocean at `(x, z)`: the winner among them, and whether an
    /// ocean could still take the point.
    fn local(&self, x: f64, z: f64) -> (Best, bool) {
        let mut best: Best = None;
        {
            for &index in self.cells.get(body_cell(x), body_cell(z)) {
                let entry = &self.bodies[index as usize];
                if let Some(hit) = entry.compiled.hit(x, z) {
                    offer(
                        &mut best,
                        (entry.body.priority, hit.surface_m, entry.id),
                        WaterSample {
                            surface_height_m: hit.surface_m,
                            normal: hit.normal,
                            flow_mps: hit.flow,
                            depth_m: hit.depth_m,
                            body: Some(entry.id),
                        },
                    );
                }
            }
        }
        let floor = best.as_ref().map(|(k, _)| k.0);
        let ocean = self.oceans.iter().any(|&index| {
            // A body of greater priority already holds the point.
            !floor.is_some_and(|p| p > self.bodies[index as usize].body.priority)
        });
        (best, ocean)
    }

    /// Offers every ocean body that may still take the point the ocean's answer there.
    fn with_ocean(&self, mut best: Best, ocean: OceanValue) -> Option<WaterSample> {
        let floor = best.as_ref().map(|(k, _)| k.0);
        let (surface, normal, flow, depth) = ocean;
        for &index in &self.oceans {
            let entry = &self.bodies[index as usize];
            if floor.is_some_and(|p| p > entry.body.priority) {
                continue;
            }
            offer(
                &mut best,
                (entry.body.priority, surface, entry.id),
                WaterSample {
                    surface_height_m: surface,
                    normal,
                    flow_mps: flow,
                    depth_m: depth,
                    body: Some(entry.id),
                },
            );
        }
        best.map(|(_, sample)| sample)
    }

    /// Answers the pending points from one block evaluation of the ocean.
    fn flush(&self, ocean: &OceanAt<'_>, pending: &mut Pending, out: &mut [Option<WaterSample>]) {
        if pending.len == 0 {
            return;
        }
        // Unused lanes repeat the first point; their answers are dropped.
        for i in pending.len..BLOCK {
            pending.x[i] = pending.x[0];
            pending.z[i] = pending.z[0];
        }
        let values = ocean.sample_block(&pending.x, &pending.z);
        for (i, value) in values.into_iter().enumerate().take(pending.len) {
            out[pending.slot[i]] = self.with_ocean(pending.best[i].take(), value);
        }
        pending.len = 0;
    }
}

/// The ground-cell index as an open-addressed table under a fixed hash, so finding the bodies
/// over a point is a hash and a probe or two. Only looked up, never walked, so its order
/// changes nothing; it is rebuilt from a sorted map whenever the bodies change.
#[derive(Default)]
struct CellIndex {
    /// `(cell x, cell z, first, count)` into `indices`; `count` 0 is an empty slot.
    slots: Vec<(i64, i64, u32, u32)>,
    indices: Vec<u32>,
}

impl CellIndex {
    fn new(cells: &BTreeMap<(i64, i64), Vec<u32>>) -> CellIndex {
        if cells.is_empty() {
            return CellIndex::default();
        }
        let size = (cells.len() * 2).next_power_of_two();
        let mut index = CellIndex {
            slots: vec![(0, 0, 0, 0); size],
            indices: Vec::new(),
        };
        for (&(cx, cz), bodies) in cells {
            let mut at = cell_hash(cx, cz) & (size - 1);
            while index.slots[at].3 != 0 {
                at = (at + 1) & (size - 1);
            }
            index.slots[at] = (cx, cz, index.indices.len() as u32, bodies.len() as u32);
            index.indices.extend_from_slice(bodies);
        }
        index
    }

    /// The bodies over cell `(cx, cz)`.
    #[inline]
    fn get(&self, cx: i64, cz: i64) -> &[u32] {
        if self.slots.is_empty() {
            return &[];
        }
        let mask = self.slots.len() - 1;
        let mut at = cell_hash(cx, cz) & mask;
        loop {
            let (x, z, first, count) = self.slots[at];
            if count == 0 {
                return &[];
            }
            if x == cx && z == cz {
                return &self.indices[first as usize..(first + count) as usize];
            }
            at = (at + 1) & mask;
        }
    }
}

#[inline]
fn cell_hash(cx: i64, cz: i64) -> usize {
    let h = (cx as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (cz as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    (h ^ (h >> 31)) as usize
}

/// What decides between overlapping bodies: priority, then surface height, then id.
type Key = (i16, f64, WaterBodyId);

fn body_cell(v: f64) -> i64 {
    (v / BODY_CELL_M).floor() as i64
}

impl WaterQuery for WaterWorld {
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample> {
        let (x, z) = (pos.0.x, pos.0.z);
        let (best, ocean) = self.local(x, z);
        if !ocean {
            return best.map(|(_, sample)| sample);
        }
        self.with_ocean(best, self.ocean_at(tick).sample(x, z))
    }

    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]) {
        let ocean = self.ocean_at(tick);
        let mut pending = Pending {
            slot: [0; BLOCK],
            best: [None; BLOCK],
            x: [0.0; BLOCK],
            z: [0.0; BLOCK],
            len: 0,
        };
        let len = positions.len().min(out.len());
        for (slot, pos) in positions[..len].iter().enumerate() {
            let (x, z) = (pos.0.x, pos.0.z);
            let (best, needs_ocean) = self.local(x, z);
            if !needs_ocean {
                out[slot] = best.map(|(_, sample)| sample);
                continue;
            }
            let i = pending.len;
            pending.slot[i] = slot;
            pending.best[i] = best;
            pending.x[i] = x;
            pending.z[i] = z;
            pending.len += 1;
            if pending.len == BLOCK {
                self.flush(&ocean, &mut pending, out);
            }
        }
        self.flush(&ocean, &mut pending, out);
    }

    fn has_water(&self, bounds: &DAabb) -> bool {
        if !self.oceans.is_empty() && bounds.min.0.y <= self.ocean_top() {
            return true;
        }
        let (x0, x1) = (body_cell(bounds.min.0.x), body_cell(bounds.max.0.x));
        let (z0, z1) = (body_cell(bounds.min.0.z), body_cell(bounds.max.0.z));
        let meets = |index: u32| {
            self.bodies[index as usize]
                .bounds
                .is_some_and(|b| b.intersects(*bounds))
        };
        if (x1 - x0 + 1).saturating_mul(z1 - z0 + 1) > MAX_QUERY_CELLS {
            return (0..self.bodies.len() as u32).any(meets);
        }
        for cx in x0..=x1 {
            for cz in z0..=z1 {
                if self.cells.get(cx, cz).iter().any(|&i| meets(i)) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OceanWaves, OceanWind, WaterBody, WaterShape, WaveSpectrum};
    use euc_math::{DVec3, Rng, StreamId, Vec2};

    fn wind_sea(level: f64, seed: u64, speed_mps: f32) -> OceanSettings {
        let wind = OceanWind {
            direction: Vec2::new(0.6, -0.8),
            speed_mps,
        };
        OceanSettings::wind_sea(level, seed, wind)
    }

    fn sea() -> WaterWorld {
        let mut world = WaterWorld::new(60).unwrap();
        let ocean = WaterBody::new(WaterShape::Ocean);
        world.insert(WaterBodyId(1), ocean).unwrap();
        world
    }

    /// Evaluates a returned wave state as a renderer would, through the kernel `sample` uses.
    fn height(state: &OceanWaveState, x: f64, z: f64) -> f64 {
        let set = WaveSet::from_waves(state.waves.clone(), state.sea_level_m, f32::INFINITY);
        set.sea_level_m + set.eval(&set.phases(state.time_s), x, z).height_m
    }

    fn agrees(world: &WaterWorld, tick: u64, blending: bool) {
        let surface = world.ocean_surface(tick, 0.0).unwrap();
        assert_eq!(surface.from.is_some(), blending, "tick {tick}");
        let mut rng = Rng::stream(7, StreamId::from_name("env07.accessor"));
        for _ in 0..200 {
            let (x, z) = ((rng.f64() - 0.5) * 9_000.0, (rng.f64() - 0.5) * 9_000.0);
            let mut y = height(&surface.now, x, z);
            if let Some((from, share)) = &surface.from {
                let then = height(from, x, z);
                y = then + (y - then) * (1.0 - share);
            }
            let sample = world.sample(WorldPos(DVec3::new(x, 0.0, z)), tick).unwrap();
            assert_eq!(
                y.to_bits(),
                sample.surface_height_m.to_bits(),
                "tick {tick} at ({x}, {z}): {y} against {}",
                sample.surface_height_m
            );
        }
    }

    #[test]
    fn the_ocean_surface_is_what_a_sample_reads() {
        let mut world = sea();
        agrees(&world, 0, false);
        world.set_ocean(wind_sea(1.5, 3, 10.0), 0, 0).unwrap();
        for tick in [0, 1, 777, 1_000_003] {
            agrees(&world, tick, false);
        }
        // Turning to a rougher sea at another level, before, during and after the change.
        let mut next = wind_sea(-0.75, 9, 14.0);
        if let OceanWaves::Spectrum { spectrum, .. } = &mut next.waves {
            *spectrum = WaveSpectrum::Jonswap {
                fetch_km: 100.0,
                peak_enhancement: 3.3,
            };
        }
        world.set_ocean(next.clone(), 1_000, 120).unwrap();
        agrees(&world, 999, false);
        for tick in [1_000, 1_001, 1_037, 1_119] {
            agrees(&world, tick, true);
        }
        agrees(&world, 1_120, false);

        // The list is the one the set was built from.
        let after = world.ocean_surface(2_000, 0.0).unwrap();
        assert_eq!(after.now.waves, next.waves().unwrap());

        // `alpha` runs to the next tick, clamped, in time and in the blend.
        let mid = world.ocean_surface(1_036, 0.25).unwrap();
        assert_eq!(mid.now.time_s, 1_036.25 / 60.0);
        assert_eq!(mid.from.as_ref().unwrap().1, 1.0 - 36.25 / 120.0);
        assert_eq!(mid.from.as_ref().unwrap().0.time_s, mid.now.time_s);
        assert_eq!(
            world.ocean_surface(1_036, 7.0),
            world.ocean_surface(1_037, 0.0)
        );
        for low in [-3.0, f64::NAN] {
            assert_eq!(
                world.ocean_surface(1_036, low),
                world.ocean_surface(1_036, 0.0)
            );
        }
        assert!(world.ocean_surface(1_119, 1.0).unwrap().from.is_none());
    }

    #[test]
    fn no_ocean_body_no_surface() {
        let mut world = WaterWorld::new(60).unwrap();
        world.set_ocean(wind_sea(0.0, 1, 10.0), 0, 0).unwrap();
        assert_eq!(world.ocean_surface(5, 0.5), None);
        let ocean = WaterBody::new(WaterShape::Ocean);
        world.insert(WaterBodyId(4), ocean).unwrap();
        assert!(world.ocean_surface(5, 0.5).is_some());
        world.remove(WaterBodyId(4)).unwrap();
        assert_eq!(world.ocean_surface(5, 0.5), None);
    }
}
