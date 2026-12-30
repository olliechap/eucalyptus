//! [`WaterWorld`]: the bodies and the ocean of one world, answering [`WaterQuery`].

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_math::{DAabb, Vec3, WorldPos};

use crate::body::{
    Compiled, Rise, RiseKey, RiverSection, WaterBody, WaterBodyId, WaterBodyKind, WaterShape,
};
use crate::cascade::CascadeTable;
use crate::kernel::BLOCK;
use crate::rocks::{PlacedRock, RiverRock};
use crate::waves::{GerstnerWave, OceanSettings, SetAt, SurfacePoint, WaveSet, WindSea};
use crate::{WaterError, WaterQuery, WaterSample};

/// Metres per cell of the index from the ground plane to the bodies over it.
const BODY_CELL_M: f64 = 256.0;
/// Cells a bounds query walks before it tests every body instead.
const MAX_QUERY_CELLS: i64 = 4_096;

struct Entry {
    id: WaterBodyId,
    body: WaterBody,
    compiled: Compiled,
    /// Its bounds as authored; `None` for the ocean.
    authored: Option<DAabb>,
    /// Where its water may be at any tick its rise answers for; `None` for the ocean.
    bounds: Option<DAabb>,
    rise: Rise,
}

/// Added above a moved body's bounds: a river's surface between two cut points may round past
/// both.
const BOUNDS_PAD_M: f64 = 1.0e-3;

impl Entry {
    /// Makes the bounds reach the highest the body's moves take it. The bed stays where it was
    /// authored, so the bounds' floor and plan do too.
    fn fit_bounds(&mut self) {
        self.bounds = self.authored;
        if let (Some(bounds), Some(highest)) = (&mut self.bounds, self.rise.highest()) {
            let top = bounds.max.0.y + highest + BOUNDS_PAD_M;
            bounds.max.0.y = top.max(bounds.min.0.y);
        }
    }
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
    current: SetAt<'a>,
    /// The set being turned from and its share, while a change blends in.
    previous: Option<(SetAt<'a>, f64)>,
}

/// The sea at one tick, for a renderer: what `sample` evaluates, before it is evaluated.
/// [`WaterWorld::ocean_surface`] makes it.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanSurface {
    pub now: OceanWaveState,
    /// While a change of sea blends in: the sea being turned from and its share of the answer.
    pub from: Option<(OceanWaveState, f64)>,
    /// The greatest [`WaterBody::priority`] of the world's ocean bodies: a query names a body of a
    /// greater one over the sea.
    pub priority: i16,
}

/// One set of waves at an instant. A wave of wavenumber `k = TAU / wavelength_m` has the phase
/// `k * direction · (x, z) - sqrt(GRAVITY * k) * time_s + phase_rad`.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanWaveState {
    pub sea_level_m: f64,
    /// The list the set was built from, directions made unit.
    pub waves: Vec<GerstnerWave>,
    pub time_s: f64,
    /// The heights laid over the waves, for a sea with a cascade.
    pub cascade: Option<CascadeTable>,
    /// The wind the waves were drawn from; `None` for a calm sea and for a game's own waves.
    pub wind_sea: Option<WindSea>,
}

/// A lake or pool as a renderer draws it: flat water at `level_m` inside `outline`.
/// [`WaterWorld::still_surfaces`] makes it.
#[derive(Clone, Debug, PartialEq)]
pub struct StillSurface {
    pub id: WaterBodyId,
    pub kind: WaterBodyKind,
    /// [`WaterBody::priority`].
    pub priority: i16,
    /// The shore on the ground plane, `[x, z]` in world metres. The same allocation for as long
    /// as the body is in the world, so it is cheap to tell that it has not changed.
    pub outline: Arc<[[f64; 2]]>,
    /// World height of the surface, its rise included.
    pub level_m: f64,
}

/// A river as a renderer draws it: level across, straight between its sections, `rise_m` above
/// where they stand. [`WaterWorld::river_surfaces`] makes it.
#[derive(Clone, Debug, PartialEq)]
pub struct RiverSurface {
    pub id: WaterBodyId,
    /// [`WaterBody::priority`].
    pub priority: i16,
    /// The cut points of its curve, in the order its points run, as authored. The same
    /// allocation for as long as the body is in the world.
    pub sections: Arc<[RiverSection]>,
    /// Metres the surface stands above its sections. Below 0 the water has left the banks, where
    /// the depth across falls to nothing.
    pub rise_m: f64,
    /// The rocks its current goes round ([`WaterWorld::set_rocks`]). The same allocation until
    /// they are set again.
    pub rocks: Arc<[PlacedRock]>,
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

    #[inline(always)]
    fn sample(&self, x: f64, z: f64) -> OceanValue {
        let now = Self::value(self.current.set, self.current.eval(x, z));
        let Some((then, share)) = &self.previous else {
            return now;
        };
        Self::mix(now, Self::value(then.set, then.eval(x, z)), *share)
    }

    /// [`OceanAt::sample`] at a block of points: the same bits, point for point.
    fn sample_block(&self, x: &[f64; BLOCK], z: &[f64; BLOCK]) -> [OceanValue; BLOCK] {
        let mut points = [SurfacePoint::FLAT; BLOCK];
        self.current.eval_block(x, z, &mut points);
        let now = points.map(|p| Self::value(self.current.set, p));
        let Some((then, share)) = &self.previous else {
            return now;
        };
        then.eval_block(x, z, &mut points);
        std::array::from_fn(|i| Self::mix(now[i], Self::value(then.set, points[i]), *share))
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
/// time scale speeds up). The answer for a tick is a pure function of the world's bodies and
/// their rises, its ocean settings and the tick, so a server and its clients agree bit for bit.
///
/// A lake, pool or river can be moved up and down while the game runs
/// ([`WaterWorld::set_level`], [`WaterWorld::set_rise`]). Its *rise* is how far it stands above
/// its authored surface, a list of [`RiseKey`]s, each a straight line.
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

/// One a world: vehicles float on it (`euc_vehicles`), and a game reads it there.
impl euc_ecs::Resource for WaterWorld {}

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

    /// Adds a body, at its authored level. Its id must be new to the world.
    pub fn insert(&mut self, id: WaterBodyId, body: WaterBody) -> Result<(), WaterError> {
        let at = match self.bodies.binary_search_by_key(&id, |e| e.id) {
            Ok(_) => return Err(WaterError::DuplicateBody(id)),
            Err(at) => at,
        };
        let compiled = Compiled::new(&body.shape)?;
        let authored = compiled.bounds();
        self.bodies.insert(
            at,
            Entry {
                id,
                body,
                compiled,
                authored,
                bounds: authored,
                rise: Rise::default(),
            },
        );
        self.reindex();
        Ok(())
    }

    /// Removes a body, returning it. Its rise and its rocks go with it: to bring the body back
    /// where it stood, keep its [`WaterWorld::rise_keys`] and give them to
    /// [`WaterWorld::set_rise_keys`] after inserting it again, and set its rocks again.
    pub fn remove(&mut self, id: WaterBodyId) -> Option<WaterBody> {
        let at = self.bodies.binary_search_by_key(&id, |e| e.id).ok()?;
        let entry = self.bodies.remove(at);
        self.reindex();
        Some(entry.body)
    }

    /// Has a river's current go round `rocks`, piers and the like, and slacken behind them, in
    /// place of any it had before; an empty list takes them away. Only the flow changes: the
    /// height, the depth and what a point is in stay, and inside a rock the flow is 0. No rock
    /// stops anything: give it a collider of its own.
    ///
    /// The list is part of the world, as an outline is: server and clients give the same one when
    /// they load the river, and it does not change with the tick, so change it only where a
    /// rollback cannot reach. The river keeps it until it is removed.
    ///
    /// Rocks closer to each other than a radius leak: up to a sixth of the current runs through
    /// the edge of one beside another. Give such a cluster as one circle. The slack is a slower
    /// current, straight down the river from the rock; nothing turns back in it.
    ///
    /// # Errors
    /// For a body that is not a river, a list over [`MAX_RIVER_ROCKS`](crate::MAX_RIVER_ROCKS)
    /// long, a radius outside [`MIN_ROCK_RADIUS_M`](crate::MIN_ROCK_RADIUS_M) to
    /// [`MAX_ROCK_RADIUS_M`](crate::MAX_ROCK_RADIUS_M), and more than
    /// [`MAX_ROCKS_IN_REACH`](crate::MAX_ROCKS_IN_REACH) rocks in reach of one place on the river.
    /// The river then keeps the rocks it had.
    pub fn set_rocks(&mut self, id: WaterBodyId, rocks: &[RiverRock]) -> Result<(), WaterError> {
        let at = (self.bodies.binary_search_by_key(&id, |e| e.id))
            .map_err(|_| WaterError::UnknownBody(id))?;
        let entry = &mut self.bodies[at];
        if entry.body.kind() != WaterBodyKind::River {
            return Err(WaterError::NotARiver(id));
        }
        entry.compiled.set_rocks(rocks)
    }

    /// The rocks [`WaterWorld::set_rocks`] gave a river, in its order; none for a body that has
    /// none or is not in the world.
    pub fn rocks(&self, id: WaterBodyId) -> Vec<RiverRock> {
        let at = self.bodies.binary_search_by_key(&id, |e| e.id);
        at.map_or(Vec::new(), |at| {
            let placed = self.bodies[at].compiled.rocks();
            placed.iter().map(|p| p.rock).collect()
        })
    }

    pub fn body(&self, id: WaterBodyId) -> Option<&WaterBody> {
        let at = self.bodies.binary_search_by_key(&id, |e| e.id).ok()?;
        Some(&self.bodies[at].body)
    }

    /// Every body, by id.
    pub fn bodies(&self) -> impl ExactSizeIterator<Item = (WaterBodyId, &WaterBody)> + '_ {
        self.bodies.iter().map(|e| (e.id, &e.body))
    }

    fn movable(&self, id: WaterBodyId) -> Result<usize, WaterError> {
        let at = self
            .bodies
            .binary_search_by_key(&id, |e| e.id)
            .map_err(|_| WaterError::UnknownBody(id))?;
        match self.bodies[at].body.kind() {
            WaterBodyKind::Ocean => Err(WaterError::CannotMove(id)),
            _ => Ok(at),
        }
    }

    /// Moves a lake, pool or river: from the rise it has at `at_tick`, in a straight line to
    /// `rise_m` metres above its authored surface over `over_ticks` ticks, and it stays there.
    /// With `over_ticks` 0 it is there at `at_tick`, which counts as a move in one tick: the
    /// flow at `at_tick` has that speed, so spread a large move over some ticks.
    ///
    /// Moves planned at or past `at_tick` are dropped. Ticks before it answer with the bits they
    /// did, so a rollback reads what it read. Server and clients must make the same calls with
    /// the same ticks, in the same order.
    ///
    /// A body keeps its newest [`crate::MAX_RISE_KEYS`] moves. When an older one is dropped, the
    /// ticks before the oldest move kept hold the rise that move starts from. With a call every
    /// tick, the 126 ticks before a call still read as they did.
    ///
    /// Refuses a body the world does not have, the ocean, a rise that is not a number within
    /// [`crate::MAX_RISE_M`], and an end past the last tick; then nothing changes.
    pub fn set_rise(
        &mut self,
        id: WaterBodyId,
        rise_m: f64,
        at_tick: u64,
        over_ticks: u32,
    ) -> Result<(), WaterError> {
        let at = self.movable(id)?;
        let entry = &mut self.bodies[at];
        if !(Rise::usable(rise_m) && entry.rise.set(rise_m, at_tick, over_ticks)) {
            return Err(WaterError::BadRise);
        }
        entry.fit_bounds();
        Ok(())
    }

    /// [`WaterWorld::set_rise`] to a world height, for a lake or pool. A river has no one level,
    /// so it is refused.
    pub fn set_level(
        &mut self,
        id: WaterBodyId,
        level_m: f64,
        at_tick: u64,
        over_ticks: u32,
    ) -> Result<(), WaterError> {
        let at = self.movable(id)?;
        match &self.bodies[at].body.shape {
            WaterShape::Lake(still) | WaterShape::Pool(still) => {
                let rise_m = level_m - still.level_m;
                self.set_rise(id, rise_m, at_tick, over_ticks)
            }
            WaterShape::Ocean | WaterShape::River { .. } => Err(WaterError::CannotMove(id)),
        }
    }

    /// Metres a body stands above its authored surface at `tick`, and `alpha` of the way
    /// (clamped to 0 to 1) toward where it stands at the next tick. At `alpha` 0 it is what
    /// [`WaterQuery::sample`] adds. `None` for the ocean and for a body the world does not have.
    pub fn rise_m(&self, id: WaterBodyId, tick: u64, alpha: f64) -> Option<f64> {
        let at = self.movable(id).ok()?;
        Some(self.bodies[at].rise.between(tick, alpha))
    }

    /// The moves a body keeps, oldest first: what a save or a player who joins late needs. Empty
    /// for a body that never moved, for the ocean and for a body the world does not have.
    pub fn rise_keys(&self, id: WaterBodyId) -> &[RiseKey] {
        self.movable(id)
            .map_or(&[], |at| self.bodies[at].rise.keys())
    }

    /// Replaces a body's moves with another world's [`WaterWorld::rise_keys`]: every tick then
    /// answers as it does there. No keys puts the body back as authored.
    ///
    /// Refuses the bodies and rises [`WaterWorld::set_rise`] does, keys that do not each begin
    /// at a later tick than the one before, a key that ends before it begins, and more than
    /// [`crate::MAX_RISE_KEYS`]; then nothing changes.
    pub fn set_rise_keys(&mut self, id: WaterBodyId, keys: &[RiseKey]) -> Result<(), WaterError> {
        let at = self.movable(id)?;
        self.bodies[at].rise = Rise::from_keys(keys).ok_or(WaterError::BadRise)?;
        self.bodies[at].fit_bounds();
        Ok(())
    }

    /// The bodies whose bounds meet `bounds`, by id. A moved body's bounds cover every
    /// [`RiseKey`] it keeps. The ocean meets anything that reaches down to its highest crest.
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

    /// Which of the two seas answer for `tick`: the one now, and of the one before its share.
    #[inline(always)]
    fn seas_at(&self, tick: u64) -> (bool, Option<f64>) {
        let ocean = &self.ocean;
        if ocean.previous.is_none() {
            return (true, None);
        }
        if tick < ocean.from_tick {
            return (false, Some(1.0));
        }
        let into = tick - ocean.from_tick;
        if into >= u64::from(ocean.blend_ticks) {
            return (true, None);
        }
        (true, Some(1.0 - into as f64 / f64::from(ocean.blend_ticks)))
    }

    #[inline(always)]
    fn ocean_at(&self, tick: u64) -> OceanAt<'_> {
        let t = self.time_s(tick);
        let ocean = &self.ocean;
        let (now, before) = self.seas_at(tick);
        match (&ocean.previous, before) {
            (Some(previous), Some(_)) if !now => OceanAt {
                current: previous.at(tick, t),
                previous: None,
            },
            (Some(previous), Some(share)) => OceanAt {
                current: ocean.waves.at(tick, t),
                previous: Some((previous.at(tick, t), share)),
            },
            _ => OceanAt {
                current: ocean.waves.at(tick, t),
                previous: None,
            },
        }
    }

    /// Makes the short waves of `tick` ahead, for a sea with a
    /// [cascade](crate::OceanSettings::cascade): call it once a tick, before the jobs that sample.
    /// The last 32 ticks prepared are kept. It changes no answer. A tick that was not prepared,
    /// as in a long rollback, is made again in every call that asks for it, which for one sample
    /// costs a thousand times the sample. Without a cascade it does nothing.
    pub fn prepare(&mut self, tick: u64) {
        let t = self.time_s(tick);
        let (now, before) = self.seas_at(tick);
        let ocean = &mut self.ocean;
        if now && let Some(cascade) = &mut ocean.waves.cascade {
            cascade.prepare(tick, t);
        }
        if before.is_some()
            && let Some(cascade) = ocean.previous.as_mut().and_then(|p| p.cascade.as_mut())
        {
            cascade.prepare(tick, t);
        }
    }

    /// The lakes and pools that hold water, by id, for a renderer: at `alpha` 0 each stands where
    /// [`WaterQuery::sample`] answers at `tick`, and up to 1 (clamped) it is on the way to where
    /// it stands at the next tick. One that has been drained to its bed is left out.
    pub fn still_surfaces(&self, tick: u64, alpha: f64) -> impl Iterator<Item = StillSurface> + '_ {
        self.bodies.iter().filter_map(move |entry| {
            let (outline, level_m) = entry.compiled.still(entry.rise.between(tick, alpha))?;
            Some(StillSurface {
                id: entry.id,
                kind: entry.body.kind(),
                priority: entry.body.priority,
                outline,
                level_m,
            })
        })
    }

    /// The rivers that hold water, by id, for a renderer: `tick` and `alpha` as
    /// [`WaterWorld::still_surfaces`] has them. One that has fallen to its bed everywhere is left
    /// out.
    pub fn river_surfaces(&self, tick: u64, alpha: f64) -> impl Iterator<Item = RiverSurface> + '_ {
        self.bodies.iter().filter_map(move |entry| {
            let rise_m = entry.rise.between(tick, alpha);
            Some(RiverSurface {
                id: entry.id,
                priority: entry.body.priority,
                sections: entry.compiled.river(rise_m)?,
                rise_m,
                rocks: entry.compiled.rocks(),
            })
        })
    }

    /// The sea at `tick` for a renderer, or `None` without a [`crate::WaterShape::Ocean`] body.
    /// `alpha` is how far to go toward the next tick, clamped to 0 to 1: at 0 the surface is
    /// what [`WaterQuery::sample`] answers at `tick`, to the bit.
    pub fn ocean_surface(&self, tick: u64, alpha: f64) -> Option<OceanSurface> {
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
            cascade: (set.cascade.as_ref())
                .map(|c| c.for_renderer((alpha == 0.0).then_some(tick), time_s)),
            wind_sea: set.wind_sea,
        };
        let ocean = &self.ocean;
        let of_ocean = |&i: &u32| self.bodies[i as usize].body.priority;
        let priority = self.oceans.iter().map(of_ocean).max()?;
        let now = |set| OceanSurface {
            now: state(set),
            from: None,
            priority,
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
            priority,
        })
    }

    /// The bodies other than the ocean at `(x, z)` and `tick`: the winner among them, and whether an
    /// ocean could still take the point.
    fn local(&self, x: f64, z: f64, tick: u64) -> (Best, bool) {
        let mut best: Best = None;
        {
            for &index in self.cells.get(body_cell(x), body_cell(z)) {
                let entry = &self.bodies[index as usize];
                let mut hit = entry.compiled.hit(x, z);
                if !entry.rise.keys().is_empty() {
                    hit = hit.and_then(|h| h.raised(&entry.rise, tick, self.tick_hz));
                }
                if let Some(hit) = hit {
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

    /// Answers the pending points from one block evaluation of the ocean at `tick`, which is found
    /// the first time a point of the batch needs it.
    fn flush<'a>(
        &'a self,
        ocean: &mut Option<OceanAt<'a>>,
        tick: u64,
        pending: &mut Pending,
        out: &mut [Option<WaterSample>],
    ) {
        if pending.len == 0 {
            return;
        }
        // Unused lanes repeat the first point; their answers are dropped.
        for i in pending.len..BLOCK {
            pending.x[i] = pending.x[0];
            pending.z[i] = pending.z[0];
        }
        let ocean = ocean.get_or_insert_with(|| self.ocean_at(tick));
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
        let (best, ocean) = self.local(x, z, tick);
        if !ocean {
            return best.map(|(_, sample)| sample);
        }
        self.with_ocean(best, self.ocean_at(tick).sample(x, z))
    }

    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]) {
        let mut ocean = None;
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
            let (best, needs_ocean) = self.local(x, z, tick);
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
                self.flush(&mut ocean, tick, &mut pending, out);
            }
        }
        self.flush(&mut ocean, tick, &mut pending, out);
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
        let cells = |from: i64, to: i64| to.saturating_sub(from).saturating_add(1);
        if cells(x0, x1).saturating_mul(cells(z0, z1)) > MAX_QUERY_CELLS {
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
