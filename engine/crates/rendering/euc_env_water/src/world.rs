//! [`WaterWorld`]: the bodies and the ocean of one world, answering [`WaterQuery`].

use std::collections::BTreeMap;

use euc_math::{DAabb, Vec3, WorldPos};

use crate::body::{Compiled, WaterBody, WaterBodyId};
use crate::waves::{OceanSettings, Phases, WaveSet};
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

impl OceanAt<'_> {
    fn sample(&self, x: f64, z: f64) -> (f64, Vec3, Vec3, f32) {
        let eval = |set: &WaveSet, phases: &Phases| {
            let p = set.eval(phases, x, z);
            (
                set.sea_level_m + p.height_m,
                p.normal,
                p.velocity,
                set.depth_m,
            )
        };
        let now = eval(self.current.0, &self.current.1);
        let Some((set, phases, share)) = &self.previous else {
            return now;
        };
        let then = eval(set, phases);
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
    cells: BTreeMap<(i64, i64), Vec<u32>>,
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
            cells: BTreeMap::new(),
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
        self.cells.clear();
        for (index, entry) in self.bodies.iter().enumerate() {
            let Some(b) = &entry.bounds else {
                self.oceans.push(index as u32);
                continue;
            };
            for cx in body_cell(b.min.0.x)..=body_cell(b.max.0.x) {
                for cz in body_cell(b.min.0.z)..=body_cell(b.max.0.z) {
                    self.cells.entry((cx, cz)).or_default().push(index as u32);
                }
            }
        }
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

    fn sample_with(&self, ocean: &OceanAt<'_>, pos: WorldPos) -> Option<WaterSample> {
        let (x, z) = (pos.0.x, pos.0.z);
        // (priority, surface, id) of the winner so far, and its sample.
        let mut best: Option<(Key, WaterSample)> = None;
        fn offer(best: &mut Option<(Key, WaterSample)>, key: Key, sample: WaterSample) {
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
        if let Some(indices) = self.cells.get(&(body_cell(x), body_cell(z))) {
            for &index in indices {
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
        let mut ocean_sample = None;
        for &index in &self.oceans {
            let entry = &self.bodies[index as usize];
            // A body of greater priority already holds the point.
            if floor.is_some_and(|p| p > entry.body.priority) {
                continue;
            }
            let (surface, normal, flow, depth) =
                *ocean_sample.get_or_insert_with(|| ocean.sample(x, z));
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
}

/// What decides between overlapping bodies: priority, then surface height, then id.
type Key = (i16, f64, WaterBodyId);

fn body_cell(v: f64) -> i64 {
    (v / BODY_CELL_M).floor() as i64
}

impl WaterQuery for WaterWorld {
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample> {
        self.sample_with(&self.ocean_at(tick), pos)
    }

    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]) {
        let ocean = self.ocean_at(tick);
        for (pos, slot) in positions.iter().zip(out.iter_mut()) {
            *slot = self.sample_with(&ocean, *pos);
        }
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
                if self
                    .cells
                    .get(&(cx, cz))
                    .is_some_and(|indices| indices.iter().any(|&i| meets(i)))
                {
                    return true;
                }
            }
        }
        false
    }
}
