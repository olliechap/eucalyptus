//! `euc_env_water`: the environment module's water model, the one source of truth for where
//! the water surface is and how the water moves. Gameplay (swimming), vehicles (buoyancy),
//! AI, VFX and audio read it through [`WaterQuery`]; a dedicated server links it, so it holds
//! no renderer type (environment spec, ENV-D5).
//!
//! Built so far (ENV-02): water bodies as data ([`WaterBody`], [`WaterShape`]: the ocean,
//! lakes, pools and rivers, and rivers from terrain's river splines), the ocean's swell as
//! Gerstner waves drawn from a Pierson-Moskowitz or JONSWAP spectrum under the weather's wind
//! ([`OceanSettings`], [`OceanWind::from_weather`]) or given by hand, [`WaterWorld`] answering
//! [`WaterQuery`] (height, normal, flow and depth at a point; a batch; a fast reject), the
//! ground under the water from [`WaterBed`] (terrain implements it) and the [`Underwater`]
//! component. The ocean is summed in `f32` lanes after an `f64` phase anchor, one point or a
//! block of points at a time (ENV-20). [`WaterWorld::ocean_surface`] hands a renderer the sea it
//! evaluates (ENV-07), and [`WaterWorld::still_surfaces`] its lakes and pools (ENV-38) and
//! [`WaterWorld::river_surfaces`] its rivers (ENV-08). A lake, pool or river moves up and down at
//! the game's call ([`WaterWorld::set_level`], [`WaterWorld::set_rise`], ENV-37), and a river's
//! current goes round the rocks the game names ([`WaterWorld::set_rocks`], ENV-41). A sea
//! may give its short waves to a cascade, a grid of heights a tick ([`OceanCascade`], ENV-33;
//! [`WaterWorld::prepare`]). Drawing the water is `euc_env_render`'s (ENV-07, ENV-38, ENV-08).
//!
//! Axes are the world's: Y is up; a body's outline and a wave's direction are on the ground
//! plane, `x` along world X and the second coordinate along world Z.
//!
//! Determinism: every answer is a pure function of the world's bodies and their rises, its ocean
//! settings and the tick. Nothing on a sampled path calls the platform's libm (transcendentals are the crate's
//! own polynomials or [`euc_math::det::soft`]) and nothing reads a clock, so machines agree bit
//! for bit.

#![forbid(unsafe_code)]

mod body;
mod cascade;
mod kernel;
mod rocks;
mod trig;
mod waves;
mod world;

pub use body::{
    RiseKey, RiverPoint, RiverSection, StillWater, WaterBody, WaterBodyId, WaterBodyKind,
    WaterShape, MAX_OUTLINE_POINTS, MAX_RISE_KEYS, MAX_RISE_M, MAX_RIVER_POINTS, MAX_RIVER_WIDTH_M,
    RIVER_STEP_M,
};
pub use cascade::{CascadeTable, OceanCascade, CASCADE_LONGEST_M, CASCADE_TILE_M};
pub use rocks::{
    PlacedRock, RiverRock, MAX_RIVER_ROCKS, MAX_ROCKS_IN_REACH, MAX_ROCK_RADIUS_M,
    MIN_ROCK_RADIUS_M, ROCK_REACH, ROCK_SLACK,
};
pub use waves::{
    GerstnerWave, OceanSettings, OceanWaves, OceanWind, WaveSpectrum, WindSea, DEFAULT_WAVE_COUNT,
    GRAVITY, MAX_CHOPPINESS, MAX_WAVES, NEWTON_STEPS,
};
pub use world::{OceanSurface, OceanWaveState, RiverSurface, StillSurface, WaterWorld};

use euc_math::{DAabb, Vec3, WorldPos};
use euc_terrain::{SamplePrecision, Terrain};

/// The water surface at one point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WaterSample {
    /// World height of the surface.
    pub surface_height_m: f64,
    /// Unit normal of the surface.
    pub normal: Vec3,
    /// The water's velocity at the surface: a river's current, or the ocean waves' orbital
    /// motion. While a body is being moved, `y` gains the speed it rose at over the tick that
    /// ended at the one asked for.
    pub flow_mps: Vec3,
    /// From the surface down to the bed: the ground's, through [`WaterBed`], or the body's
    /// authored depth plus its rise. `f32::INFINITY` for open ocean with no bed known.
    pub depth_m: f32,
    /// The body the point is in.
    pub body: Option<WaterBodyId>,
}

/// Samples the water surface for buoyancy, swimming, AI, VFX and audio.
///
/// Deterministic: the same water and tick give the same answer on every machine.
/// Implementations are lock-free reads, callable from any job.
pub trait WaterQuery: Send + Sync {
    /// The surface above or below `pos` at `tick`, if `pos` is over water. The height of `pos`
    /// does not matter.
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample>;
    /// [`WaterQuery::sample`] for many points at one tick (a hull's 16 to 64 points, a
    /// particle system): `out[i]` for `positions[i]`, as far as the shorter slice reaches.
    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]);
    /// Fast reject: could any water be inside `bounds`, at any tick the water still answers for
    /// (a [`WaterWorld`] covers every [`RiseKey`] it keeps)? False means none is; true may be a
    /// near miss.
    fn has_water(&self, bounds: &DAabb) -> bool;
}

/// The ground under the water, where it is known.
pub trait WaterBed: Send + Sync {
    /// World height of the bed under `pos`, or `None` where it is not known.
    fn bed_height_m(&self, pos: WorldPos) -> Option<f64>;
}

impl WaterBed for Terrain {
    /// The terrain's surface where a tile or far heightfield is resident and not cut away.
    fn bed_height_m(&self, pos: WorldPos) -> Option<f64> {
        let sample = self.sample(pos);
        (sample.precision != SamplePrecision::Missing && !sample.hole).then_some(sample.height_m)
    }
}

/// Water over a known bed: the depth is the surface's height above the bed, and where the bed
/// stands at or above the surface there is no water. Where the bed is not known, the water's
/// own answer stands.
pub struct WaterOverBed<'a, W: ?Sized, B: ?Sized> {
    pub water: &'a W,
    pub bed: &'a B,
}

impl<'a, W: WaterQuery + ?Sized, B: WaterBed + ?Sized> WaterOverBed<'a, W, B> {
    pub fn new(water: &'a W, bed: &'a B) -> Self {
        WaterOverBed { water, bed }
    }

    fn over_bed(&self, pos: WorldPos, sample: WaterSample) -> Option<WaterSample> {
        match self.bed.bed_height_m(pos) {
            Some(bed) => {
                let depth = sample.surface_height_m - bed;
                (depth > 0.0).then_some(WaterSample {
                    depth_m: depth as f32,
                    ..sample
                })
            }
            None => Some(sample),
        }
    }
}

impl<W: WaterQuery + ?Sized, B: WaterBed + ?Sized> WaterQuery for WaterOverBed<'_, W, B> {
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample> {
        let sample = self.water.sample(pos, tick)?;
        self.over_bed(pos, sample)
    }

    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]) {
        self.water.sample_batch(positions, tick, out);
        for (pos, slot) in positions.iter().zip(out.iter_mut()) {
            if let Some(sample) = *slot {
                *slot = self.over_bed(*pos, sample);
            }
        }
    }

    fn has_water(&self, bounds: &DAabb) -> bool {
        self.water.has_water(bounds)
    }
}

/// On a listener or camera entity that is under water: how far below the surface it is.
/// Audio filters by it, post adds its lens effects.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Underwater {
    pub depth_m: f32,
}

impl euc_ecs::Component for Underwater {}

impl Underwater {
    /// `Some` when `pos` is below the water's surface at `tick`.
    pub fn at(water: &dyn WaterQuery, pos: WorldPos, tick: u64) -> Option<Underwater> {
        let sample = water.sample(pos, tick)?;
        let depth = sample.surface_height_m - pos.0.y;
        (depth > 0.0).then_some(Underwater {
            depth_m: depth as f32,
        })
    }
}

#[derive(thiserror::Error, Clone, PartialEq, Debug)]
pub enum WaterError {
    #[error("bad ocean settings: {0}")]
    BadOcean(&'static str),
    #[error("bad water shape: {0}")]
    BadShape(&'static str),
    #[error("water body {0:?} is already in the world")]
    DuplicateBody(WaterBodyId),
    #[error("water body {0:?} is not in the world")]
    UnknownBody(WaterBodyId),
    #[error("water body {0:?} cannot be moved that way: the ocean has no rise, a river no level")]
    CannotMove(WaterBodyId),
    #[error("water body {0:?} is not a river, and only a river's current goes round rocks")]
    NotARiver(WaterBodyId),
    #[error("bad river rocks: {0}")]
    BadRocks(&'static str),
    #[error("a rise is not a number within 1,000 km, or its ticks are out of order or too many")]
    BadRise,
    #[error("the tick rate is zero")]
    BadTickRate,
}
