//! The weather grid: regions that each run a Markov chain over weather kinds (WTHR-03).
//!
//! # Determinism
//!
//! A region's weather is a pure function of the grid's seed, its climate and the history of
//! the game clock. Each region takes its decisions at scheduled game times, and every random
//! draw is counter-based, keyed by the region and the decision's number. So the result does
//! not depend on how often [`WeatherGrid::update`] runs, on the order regions are visited, or
//! on where any player stands: a server and a client that agree on the seed and the clock
//! agree on the weather.
//!
//! All durations here are game seconds, the world clock's time.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use euc_ecs::Resource;
use euc_math::{HashRng, StreamId, WorldPos};
use serde::{Deserialize, Serialize};

use crate::climate::{pick, ClimateProfile};
use crate::clock::{Season, SeasonCalendar, SeasonState, WorldClock};
use crate::front::{
    FrontId, OverrideId, WeatherFront, WeatherOverride, FRONT_RADIUS_MAX_M, FRONT_RADIUS_MIN_M,
    MAX_FRONTS,
};
use crate::state::{RegionId, WeatherKind, WeatherState};
use crate::EnvError;

/// The most regions a grid may have (the spec's cap).
pub const MAX_REGIONS: u32 = 10_240;
/// `env.cell_m`'s default: one world-partition L4 cell.
pub const DEFAULT_CELL_M: u32 = 2048;
/// `env.transition_min_s` and `env.transition_max_s`'s defaults.
pub const DEFAULT_TRANSITION_MIN_S: f32 = 180.0;
pub const DEFAULT_TRANSITION_MAX_S: f32 = 600.0;
/// The settings a grid's description reads.
pub const CELL_SETTING: &str = "env.cell_m";
pub const TRANSITION_MIN_SETTING: &str = "env.transition_min_s";
pub const TRANSITION_MAX_SETTING: &str = "env.transition_max_s";

/// A clock that moves forward by more than this in one update, or backward by more than
/// [`REWIND_TOLERANCE_S`], has been set, not ticked: the grid starts afresh at the new time
/// rather than replay every decision between.
pub const CATCH_UP_LIMIT_S: f64 = 7.0 * 86_400.0;
/// A clock may step back this far (a client's correction) without the grid starting afresh.
pub const REWIND_TOLERANCE_S: f64 = 3_600.0;

const KIND_STREAM: StreamId = StreamId::from_name("euc_weather.grid.kind");
const INTENSITY_STREAM: StreamId = StreamId::from_name("euc_weather.grid.intensity");
const RAMP_STREAM: StreamId = StreamId::from_name("euc_weather.grid.ramp");
const DWELL_STREAM: StreamId = StreamId::from_name("euc_weather.grid.dwell");

/// Where the grid is and how it behaves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherGridDesc {
    /// The grid's corner with the least x and z, in metres.
    pub origin_x_m: f64,
    pub origin_z_m: f64,
    /// Regions along x and along z. `width * height` is at most [`MAX_REGIONS`].
    pub width: u32,
    pub height: u32,
    /// A region's edge in metres, `512..=8192`.
    pub cell_m: u32,
    /// Seed for every draw. Same seed, climate and clock history, same weather.
    pub seed: u64,
    /// The least and most game seconds a change of weather takes to ramp in.
    pub transition_min_s: f32,
    pub transition_max_s: f32,
}

impl Default for WeatherGridDesc {
    /// One region centred on the origin.
    fn default() -> Self {
        Self::centred(1, 1, DEFAULT_CELL_M, 0)
    }
}

impl WeatherGridDesc {
    /// A `width` by `height` grid of `cell_m` regions centred on the world origin.
    pub fn centred(width: u32, height: u32, cell_m: u32, seed: u64) -> Self {
        Self {
            origin_x_m: -f64::from(width) * f64::from(cell_m) / 2.0,
            origin_z_m: -f64::from(height) * f64::from(cell_m) / 2.0,
            width,
            height,
            cell_m,
            seed,
            transition_min_s: DEFAULT_TRANSITION_MIN_S,
            transition_max_s: DEFAULT_TRANSITION_MAX_S,
        }
    }

    /// The smallest grid of `cell_m` regions, aligned to multiples of `cell_m`, that covers
    /// the rectangle from `min` to `max` on the ground plane.
    pub fn covering(min: WorldPos, max: WorldPos, cell_m: u32, seed: u64) -> Self {
        let cell = f64::from(cell_m.max(1));
        let lo = |a: f64, b: f64| (a.min(b) / cell).floor();
        let hi = |a: f64, b: f64| (a.max(b) / cell).ceil();
        let (x0, x1) = (lo(min.0.x, max.0.x), hi(min.0.x, max.0.x));
        let (z0, z1) = (lo(min.0.z, max.0.z), hi(min.0.z, max.0.z));
        Self {
            origin_x_m: x0 * cell,
            origin_z_m: z0 * cell,
            width: ((x1 - x0) as u32).max(1),
            height: ((z1 - z0) as u32).max(1),
            cell_m,
            seed,
            transition_min_s: DEFAULT_TRANSITION_MIN_S,
            transition_max_s: DEFAULT_TRANSITION_MAX_S,
        }
    }

    /// The description with the game's resolved `env.cell_m`, `env.transition_min_s` and
    /// `env.transition_max_s` in place of its own. The grid keeps its corner and its region
    /// counts, so a caller that wants the same ground covered at another cell size builds the
    /// description with [`Self::covering`] from the setting.
    pub fn with_settings(
        mut self,
        values: &euc_reflect::settings::Resolved,
    ) -> Result<Self, EnvError> {
        let int = |key: &'static str, range: std::ops::RangeInclusive<i64>| match values.get(key) {
            None => Ok(None),
            Some(euc_reflect::settings::SettingValue::Int(v)) if range.contains(v) => Ok(Some(*v)),
            Some(value) => Err(EnvError::BadSetting {
                key,
                value: value.to_json().to_string(),
            }),
        };
        if let Some(cell) = int(CELL_SETTING, 512..=8192)? {
            self.cell_m = cell as u32;
        }
        if let Some(min) = int(TRANSITION_MIN_SETTING, 10..=3600)? {
            self.transition_min_s = min as f32;
        }
        if let Some(max) = int(TRANSITION_MAX_SETTING, 10..=3600)? {
            self.transition_max_s = max as f32;
        }
        // The two are separate settings; a game that sets the least above the most gets the
        // most for both rather than an error at start-up.
        self.transition_min_s = self.transition_min_s.min(self.transition_max_s);
        self.validate()?;
        Ok(self)
    }

    /// Checks sizes and ranges.
    pub fn validate(&self) -> Result<(), EnvError> {
        let bad = |why: &str| Err(EnvError::BadGrid(why.into()));
        if !(self.origin_x_m.is_finite() && self.origin_z_m.is_finite()) {
            return bad("the origin must be finite");
        }
        if self.width == 0 || self.height == 0 {
            return bad("the grid needs at least one region each way");
        }
        if u64::from(self.width) * u64::from(self.height) > u64::from(MAX_REGIONS) {
            return bad("the grid has more than 10,240 regions");
        }
        if !(512..=8192).contains(&self.cell_m) {
            return bad("cell_m must be in 512..=8192");
        }
        if !(self.transition_min_s.is_finite() && self.transition_max_s.is_finite())
            || self.transition_min_s < 1.0
            || self.transition_max_s < self.transition_min_s
        {
            return bad("transition times must be finite, at least 1 s, and min not above max");
        }
        Ok(())
    }

    /// How many regions the grid has.
    pub fn region_count(&self) -> u32 {
        self.width * self.height
    }
}

/// One region's chain. `from` ramps to `to` over `ramp_len_s` from `ramp_start_s`; at
/// `next_decision_s` the chain draws again. Temperature and humidity are not stored: they
/// follow the climate and the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Region {
    from: Look,
    to: Look,
    ramp_start_s: f64,
    ramp_len_s: f32,
    next_decision_s: f64,
    /// How many decisions the region has taken: the counter its draws are keyed by.
    decisions: u64,
}

/// The part of a state the chain owns: everything but temperature and humidity.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    kind: WeatherKind,
    intensity: f32,
    cloud_cover: f32,
    precip_mm_per_h: f32,
    fog_density: f32,
    lightning_per_min: f32,
    /// What the weather adds to the climate's temperature and humidity. They ramp with the
    /// rest, so neither jumps when the kind flips half way through a ramp.
    temperature_offset_c: f32,
    humidity_offset: f32,
    /// How much of the weather is snow, `0..=1`: that share of the temperature is held at or
    /// below freezing.
    snow: f32,
    /// The wind's mean speed and its gusts under this weather, as multiples of the climate's.
    wind_factor: f32,
    gust_factor: f32,
}

impl Look {
    fn of(state: &WeatherState) -> Self {
        Self {
            kind: state.kind,
            intensity: state.intensity,
            cloud_cover: state.cloud_cover,
            precip_mm_per_h: state.precip_mm_per_h,
            fog_density: state.fog_density,
            lightning_per_min: state.lightning_per_min,
            temperature_offset_c: state.kind.temperature_offset_c() * state.intensity,
            humidity_offset: state.kind.humidity_offset() * state.intensity,
            snow: if state.kind == WeatherKind::Snow {
                1.0
            } else {
                0.0
            },
            wind_factor: 1.0 + (state.kind.wind_factor() - 1.0) * state.intensity,
            gust_factor: 1.0 + (state.kind.gust_factor() - 1.0) * state.intensity,
        }
    }

    fn of_kind(kind: WeatherKind, intensity: f32) -> Self {
        Self::of(&WeatherState::of_kind(kind, intensity, 0.0, 0.0))
    }

    fn lerp(&self, other: &Look, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            kind: if t < 0.5 { self.kind } else { other.kind },
            intensity: mix(self.intensity, other.intensity),
            cloud_cover: mix(self.cloud_cover, other.cloud_cover),
            precip_mm_per_h: mix(self.precip_mm_per_h, other.precip_mm_per_h),
            fog_density: mix(self.fog_density, other.fog_density),
            lightning_per_min: mix(self.lightning_per_min, other.lightning_per_min),
            temperature_offset_c: mix(self.temperature_offset_c, other.temperature_offset_c),
            humidity_offset: mix(self.humidity_offset, other.humidity_offset),
            snow: mix(self.snow, other.snow),
            wind_factor: mix(self.wind_factor, other.wind_factor),
            gust_factor: mix(self.gust_factor, other.gust_factor),
        }
    }
}

/// The world's weather regions. A resource; the plugin updates it each tick.
#[derive(Clone, Debug)]
pub struct WeatherGrid {
    desc: WeatherGridDesc,
    climate: ClimateProfile,
    regions: Vec<Region>,
    /// Regions by the game time of their next decision, soonest first; ties by region id.
    schedule: BinaryHeap<Reverse<(u64, u32)>>,
    /// The game time of the newest update, and what the climate gives at it.
    now_s: f64,
    season: SeasonState,
    hour: f32,
    calendar: SeasonCalendar,
    started: bool,
    /// How many decisions [`Self::update`] has processed since the grid was made.
    decisions_taken: u64,
    /// Live fronts in spawn order.
    fronts: Vec<FrontSlot>,
    next_front: u32,
    /// The override stack in push order.
    overrides: Vec<(OverrideId, WeatherOverride)>,
    next_override: u32,
    /// Regions whose decision came due under a holding override, in the order they came due.
    parked: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct FrontSlot {
    id: FrontId,
    front: WeatherFront,
    /// Its footprint has touched the grid.
    entered: bool,
}

impl Resource for WeatherGrid {}

impl WeatherGrid {
    /// A grid over `desc` with `climate`. Its regions take their first weather at the first
    /// [`Self::update`].
    pub fn new(desc: WeatherGridDesc, climate: ClimateProfile) -> Result<Self, EnvError> {
        desc.validate()?;
        climate.validate()?;
        let clear = Look::of_kind(WeatherKind::Clear, 0.0);
        let region = Region {
            from: clear,
            to: clear,
            ramp_start_s: 0.0,
            ramp_len_s: 0.0,
            next_decision_s: 0.0,
            decisions: 0,
        };
        Ok(Self {
            desc,
            climate,
            regions: vec![region; desc.region_count() as usize],
            schedule: BinaryHeap::new(),
            now_s: 0.0,
            // Before the first update, as before WTHR-15: spring, unblended.
            season: SeasonState {
                season: Season::Spring,
                next: Season::Summer,
                progress: 0.0,
                blend: 0.0,
            },
            hour: 0.0,
            calendar: SeasonCalendar::default(),
            started: false,
            decisions_taken: 0,
            fronts: Vec::new(),
            next_front: 0,
            overrides: Vec::new(),
            next_override: 0,
            parked: Vec::new(),
        })
    }

    pub fn desc(&self) -> &WeatherGridDesc {
        &self.desc
    }

    pub fn climate(&self) -> &ClimateProfile {
        &self.climate
    }

    /// How many regions the grid has.
    pub fn region_count(&self) -> u32 {
        self.regions.len() as u32
    }

    /// The game time of the newest update.
    pub fn now_s(&self) -> f64 {
        self.now_s
    }

    /// How many chain decisions the grid has taken since it was made.
    pub fn decisions_taken(&self) -> u64 {
        self.decisions_taken
    }

    /// The region at grid coordinates, if they are inside the grid.
    pub fn region_xz(&self, x: u32, z: u32) -> Option<RegionId> {
        (x < self.desc.width && z < self.desc.height).then(|| RegionId(z * self.desc.width + x))
    }

    /// A region's grid coordinates, if it is in the grid.
    pub fn region_coords(&self, id: RegionId) -> Option<(u32, u32)> {
        (id.0 < self.region_count()).then(|| (id.0 % self.desc.width, id.0 / self.desc.width))
    }

    /// The centre of a region on the ground plane (`y` is 0).
    pub fn region_centre(&self, id: RegionId) -> Option<WorldPos> {
        let (x, z) = self.region_coords(id)?;
        let cell = f64::from(self.desc.cell_m);
        Some(WorldPos(euc_math::DVec3::new(
            self.desc.origin_x_m + (f64::from(x) + 0.5) * cell,
            0.0,
            self.desc.origin_z_m + (f64::from(z) + 0.5) * cell,
        )))
    }

    /// The region `pos` is in. A position outside the grid reads the nearest edge region, so
    /// the grid's weather carries on past its border.
    pub fn region_at(&self, pos: WorldPos) -> RegionId {
        let (fx, fz) = self.cell_coords(pos);
        let x = (fx.floor().max(0.0) as u32).min(self.desc.width - 1);
        let z = (fz.floor().max(0.0) as u32).min(self.desc.height - 1);
        RegionId(z * self.desc.width + x)
    }

    /// `pos` in cells from the grid's corner. Non-finite coordinates read as the corner.
    fn cell_coords(&self, pos: WorldPos) -> (f64, f64) {
        let cell = f64::from(self.desc.cell_m);
        let along = |value: f64, origin: f64| {
            if value.is_finite() {
                (value - origin) / cell
            } else {
                0.0
            }
        };
        (
            along(pos.0.x, self.desc.origin_x_m),
            along(pos.0.z, self.desc.origin_z_m),
        )
    }

    /// Moves the grid to the clock's time: every region whose next decision is due takes it,
    /// in time order. The first call gives every region its first weather. A clock that was
    /// set (more than [`CATCH_UP_LIMIT_S`] forward or [`REWIND_TOLERANCE_S`] back) starts
    /// every region afresh at the new time.
    pub fn update(&mut self, clock: &WorldClock, calendar: &SeasonCalendar) {
        let t = clock.seconds();
        self.calendar = *calendar;
        if self.started && t > self.now_s {
            self.move_fronts(t - self.now_s);
        }
        if !self.started || t - self.now_s > CATCH_UP_LIMIT_S || self.now_s - t > REWIND_TOLERANCE_S
        {
            self.start(t);
        } else {
            while let Some(&Reverse((due_bits, index))) = self.schedule.peek() {
                let due = f64::from_bits(due_bits);
                if due > t {
                    break;
                }
                self.schedule.pop();
                // An entry `set_region` left behind no longer matches its region: drop it.
                if self.regions[index as usize].next_decision_s.to_bits() != due_bits {
                    continue;
                }
                if self.held(RegionId(index)) {
                    // A holding override covers the region: the decision waits for its pop.
                    self.parked.push(index);
                } else {
                    self.decide(index, due);
                }
            }
        }
        self.now_s = t;
        let at = WorldClock::new(t, 1.0);
        self.season = self.calendar.state_at(&at);
        self.hour = at.hour();
    }

    /// Gives every region a first weather at game time `t`, drawn from the climate's weights
    /// for that season and hour, with its first decision spread over one dwell so the regions
    /// do not all change at once.
    fn start(&mut self, t: f64) {
        let at = WorldClock::new(t, 1.0);
        let (season, hour) = (at.season(&self.calendar), at.hour());
        let rng = HashRng::new(self.desc.seed ^ t.to_bits().rotate_left(17));
        let weights = *self.climate.probabilities.row(season, hour);
        self.schedule.clear();
        self.parked.clear();
        for index in 0..self.regions.len() as u32 {
            let id = u64::from(index);
            let kind = pick(&weights, rng.f32(id, 0, KIND_STREAM), WeatherKind::Clear);
            let look = Look::of_kind(kind, rng.f32(id, 0, INTENSITY_STREAM));
            let dwell = self.dwell(rng.f32(id, 0, DWELL_STREAM)) * rng.f32(id, 1, DWELL_STREAM);
            let next = t + f64::from(dwell.max(1.0));
            self.regions[index as usize] = Region {
                from: look,
                to: look,
                ramp_start_s: t,
                ramp_len_s: 0.0,
                next_decision_s: next,
                decisions: 0,
            };
            self.schedule.push(Reverse((next.to_bits(), index)));
        }
        self.started = true;
    }

    fn dwell(&self, u: f32) -> f32 {
        let (min, max) = (self.climate.dwell_min_s, self.climate.dwell_max_s);
        min + (max - min) * u
    }

    /// Region `index` takes the decision that was due at game time `due`.
    fn decide(&mut self, index: u32, due: f64) {
        let at = WorldClock::new(due, 1.0);
        let (season, hour) = (at.season(&self.calendar), at.hour());
        let rng = HashRng::new(self.desc.seed);
        let region = self.regions[index as usize];
        let (id, n) = (u64::from(index), region.decisions + 1);
        let now = region_look(&region, due);
        let row = self.climate.transition_row(season, hour, region.to.kind);
        let kind = pick(&row, rng.f32(id, n, KIND_STREAM), region.to.kind);
        let to = Look::of_kind(kind, rng.f32(id, n, INTENSITY_STREAM));
        let dwell = self.dwell(rng.f32(id, n, DWELL_STREAM));
        let (min, max) = (self.desc.transition_min_s, self.desc.transition_max_s);
        // A ramp never outlasts the dwell, so a region reaches its weather before it may leave.
        let ramp = (min + (max - min) * rng.f32(id, n, RAMP_STREAM)).min(dwell);
        let next = due + f64::from(dwell);
        self.regions[index as usize] = Region {
            from: now,
            to,
            ramp_start_s: due,
            ramp_len_s: ramp,
            next_decision_s: next,
            decisions: n,
        };
        self.schedule.push(Reverse((next.to_bits(), index)));
        self.decisions_taken += 1;
    }

    /// The chain's own state of a region now, before fronts and overrides. `None` for an id
    /// outside the grid.
    pub fn region_base(&self, id: RegionId) -> Option<WeatherState> {
        let region = self.regions.get(id.0 as usize)?;
        Some(self.dress(&region_look(region, self.now_s)))
    }

    /// The weather kind a region is in or ramping to, and the game time of its next decision.
    pub fn region_forecast(&self, id: RegionId) -> Option<(WeatherKind, f64)> {
        let region = self.regions.get(id.0 as usize)?;
        Some((region.to.kind, region.next_decision_s))
    }

    /// Adds the climate's temperature and humidity for the time of the newest update. The
    /// temperature's season offset blends into the next season's ([`SeasonState::blend`]).
    fn dress(&self, look: &Look) -> WeatherState {
        let open = self.climate.seasonal_temperature_c(&self.season, self.hour)
            + look.temperature_offset_c;
        let temperature = open + (open.min(0.0) - open) * look.snow;
        let humidity = self.climate.humidity.sample(self.hour) + look.humidity_offset;
        WeatherState {
            kind: look.kind,
            intensity: look.intensity,
            cloud_cover: look.cloud_cover,
            precip_mm_per_h: look.precip_mm_per_h,
            fog_density: look.fog_density,
            temperature_c: temperature,
            humidity: humidity.clamp(0.0, 1.0),
            lightning_per_min: look.lightning_per_min,
        }
    }

    /// The state of a region now: the chain's, blended toward each front whose footprint
    /// covers the region's centre, then replaced by the winning override if one covers it.
    /// `None` for an id outside the grid.
    pub fn region_state(&self, id: RegionId) -> Option<WeatherState> {
        let region = self.regions.get(id.0 as usize)?;
        if let Some(over) = self.winning_override(id) {
            return Some(over.state.cleaned());
        }
        let look = self.look_under_fronts(id, region);
        Some(self.dress(&look))
    }

    /// The chain's look of a region now, blended toward each front over its centre.
    fn look_under_fronts(&self, id: RegionId, region: &Region) -> Look {
        let mut look = region_look(region, self.now_s);
        if self.fronts.is_empty() {
            return look;
        }
        let Some(centre) = self.region_centre(id) else {
            return look;
        };
        for slot in &self.fronts {
            let front = &slot.front;
            let (dx, dz) = (centre.0.x - front.centre.0.x, centre.0.z - front.centre.0.z);
            let weight = front.weight_at((dx * dx + dz * dz).sqrt());
            if weight > 0.0 {
                let mut carried = Look::of(&front.profile.cleaned());
                carried.temperature_offset_c += front.kind.temperature_delta_c();
                look = look.lerp(&carried, weight);
            }
        }
        look
    }

    /// How a region's weather scales the wind now: `(speed, gusts)` as multiples of the
    /// climate's mean speed and the wind profile's gusts. Both ramp with the weather, under
    /// fronts too. `None` for an id outside the grid.
    pub fn region_wind(&self, id: RegionId) -> Option<(f32, f32)> {
        let region = self.regions.get(id.0 as usize)?;
        let look = match self.winning_override(id) {
            Some(over) => Look::of(&over.state.cleaned()),
            None => self.look_under_fronts(id, region),
        };
        Some((look.wind_factor, look.gust_factor))
    }

    // ---------- Fronts ----------

    /// Adds a front. Its radius is held to `2_000..=15_000` m and its age starts at 0. Fails
    /// when the grid already has [`MAX_FRONTS`], or the front's centre, velocity or radius is
    /// not finite.
    pub fn spawn_front(&mut self, front: WeatherFront) -> Result<FrontId, EnvError> {
        if self.fronts.len() >= MAX_FRONTS {
            return Err(EnvError::TooManyFronts(MAX_FRONTS));
        }
        let (c, v) = (front.centre.0, front.velocity_m_s);
        if !(c.x.is_finite() && c.z.is_finite() && v.x.is_finite() && v.z.is_finite())
            || !front.radius_m.is_finite()
        {
            return Err(EnvError::BadFront(
                "centre, velocity and radius must be finite".into(),
            ));
        }
        let id = FrontId(self.next_front);
        self.next_front = self.next_front.wrapping_add(1);
        let front = WeatherFront {
            radius_m: front.radius_m.clamp(FRONT_RADIUS_MIN_M, FRONT_RADIUS_MAX_M),
            profile: front.profile.cleaned(),
            age_s: 0.0,
            lifetime_s: if front.lifetime_s.is_finite() {
                front.lifetime_s.max(0.0)
            } else {
                0.0
            },
            ..front
        };
        let entered = self.footprint_distance(&front) <= 0.0;
        self.fronts.push(FrontSlot { id, front, entered });
        Ok(id)
    }

    /// Removes a front. False when the grid has no such front.
    pub fn despawn_front(&mut self, id: FrontId) -> bool {
        let before = self.fronts.len();
        self.fronts.retain(|slot| slot.id != id);
        self.fronts.len() != before
    }

    /// A live front.
    pub fn front(&self, id: FrontId) -> Option<&WeatherFront> {
        self.fronts
            .iter()
            .find(|slot| slot.id == id)
            .map(|slot| &slot.front)
    }

    /// The live fronts in spawn order.
    pub fn fronts(&self) -> impl Iterator<Item = (FrontId, &WeatherFront)> + '_ {
        self.fronts.iter().map(|slot| (slot.id, &slot.front))
    }

    /// How far a front's footprint is from the grid's rectangle, in metres: 0 or less when
    /// they overlap.
    fn footprint_distance(&self, front: &WeatherFront) -> f64 {
        let (nx, nz) = self.nearest_point(front.centre);
        let (dx, dz) = (nx - front.centre.0.x, nz - front.centre.0.z);
        (dx * dx + dz * dz).sqrt() - f64::from(front.radius_m)
    }

    /// The point of the grid's rectangle nearest to `pos`.
    fn nearest_point(&self, pos: WorldPos) -> (f64, f64) {
        let cell = f64::from(self.desc.cell_m);
        let (x0, z0) = (self.desc.origin_x_m, self.desc.origin_z_m);
        let (x1, z1) = (
            x0 + f64::from(self.desc.width) * cell,
            z0 + f64::from(self.desc.height) * cell,
        );
        (pos.0.x.clamp(x0, x1), pos.0.z.clamp(z0, z1))
    }

    /// Moves every front by `dt` game seconds and drops the ones that are done: past their
    /// lifetime, or off the grid after crossing it, or off the grid and not heading for it.
    fn move_fronts(&mut self, dt: f64) {
        if self.fronts.is_empty() {
            return;
        }
        let mut fronts = std::mem::take(&mut self.fronts);
        fronts.retain_mut(|slot| {
            let front = &mut slot.front;
            front.centre.0.x += f64::from(front.velocity_m_s.x) * dt;
            front.centre.0.z += f64::from(front.velocity_m_s.z) * dt;
            front.age_s = (f64::from(front.age_s) + dt) as f32;
            if front.lifetime_s > 0.0 && front.age_s >= front.lifetime_s {
                return false;
            }
            if self.footprint_distance(front) <= 0.0 {
                slot.entered = true;
                return true;
            }
            if slot.entered {
                return false;
            }
            // Not on the grid yet: keep it only while it is closing in.
            let (nx, nz) = self.nearest_point(front.centre);
            let closing = (nx - front.centre.0.x) * f64::from(front.velocity_m_s.x)
                + (nz - front.centre.0.z) * f64::from(front.velocity_m_s.z);
            closing > 0.0
        });
        self.fronts = fronts;
    }

    // ---------- Overrides ----------

    /// Pushes authored weather onto the stack. It shows at once in every region it covers
    /// where no override of a higher rank does.
    pub fn push_override(&mut self, over: WeatherOverride) -> OverrideId {
        let id = OverrideId(self.next_override);
        self.next_override = self.next_override.wrapping_add(1);
        self.overrides.push((id, over));
        id
    }

    /// Takes an override off the stack, wherever it is in it. Regions it was holding carry
    /// on: a decision that came due under the hold is taken at the next update. An id that
    /// is not on the stack is ignored.
    pub fn pop_override(&mut self, id: OverrideId) {
        let before = self.overrides.len();
        self.overrides.retain(|(other, _)| *other != id);
        if self.overrides.len() == before || self.parked.is_empty() {
            return;
        }
        let parked = std::mem::take(&mut self.parked);
        for index in parked {
            if self.held(RegionId(index)) {
                self.parked.push(index);
            } else {
                self.regions[index as usize].next_decision_s = self.now_s;
                self.schedule.push(Reverse((self.now_s.to_bits(), index)));
            }
        }
    }

    /// The override stack in push order.
    pub fn overrides(&self) -> impl Iterator<Item = (OverrideId, &WeatherOverride)> + '_ {
        self.overrides.iter().map(|(id, over)| (*id, over))
    }

    /// The override a region shows: the highest rank that covers it, the latest pushed of
    /// equals.
    pub fn winning_override(&self, region: RegionId) -> Option<&WeatherOverride> {
        let mut best: Option<&WeatherOverride> = None;
        for (_, over) in &self.overrides {
            if over.covers(region) && best.is_none_or(|b| over.rank >= b.rank) {
                best = Some(over);
            }
        }
        best
    }

    /// Whether any override covering `region` holds its chain.
    fn held(&self, region: RegionId) -> bool {
        self.overrides
            .iter()
            .any(|(_, over)| over.hold && over.covers(region))
    }

    /// Sets a region's weather now (server or editor). The chain carries on from it: the
    /// region holds `state`'s kind for a fresh dwell, then draws again. Temperature and
    /// humidity keep following the climate. An id outside the grid is ignored.
    pub fn set_region(&mut self, id: RegionId, state: WeatherState) {
        let Some(region) = self.regions.get(id.0 as usize).copied() else {
            return;
        };
        let look = Look::of(&state.cleaned());
        let rng = HashRng::new(self.desc.seed ^ self.now_s.to_bits().rotate_left(29));
        let dwell = self.dwell(rng.f32(u64::from(id.0), region.decisions, DWELL_STREAM));
        let next = self.now_s + f64::from(dwell);
        self.regions[id.0 as usize] = Region {
            from: look,
            to: look,
            ramp_start_s: self.now_s,
            ramp_len_s: 0.0,
            next_decision_s: next,
            decisions: region.decisions,
        };
        // The region's old entry stays in the schedule; `update` drops entries that no longer
        // match the region's next decision.
        self.schedule.push(Reverse((next.to_bits(), id.0)));
    }

    /// The weather at `pos`: a bilinear blend of the four nearest regions' states, by the
    /// distance to their centres, so there is no seam at a region border. Past the grid's
    /// edge the edge regions carry on.
    pub fn sample(&self, pos: WorldPos) -> WeatherState {
        let (fx, fz) = self.cell_coords(pos);
        let axis = |f: f64, count: u32| {
            // In cells from the first region's centre, held inside the centres' span.
            let c = (f - 0.5).clamp(0.0, f64::from(count - 1));
            let lo = (c.floor() as u32).min(count - 1);
            let hi = (lo + 1).min(count - 1);
            (lo, hi, (c - f64::from(lo)) as f32)
        };
        let (x0, x1, tx) = axis(fx, self.desc.width);
        let (z0, z1, tz) = axis(fz, self.desc.height);
        let state = |x: u32, z: u32| {
            self.region_state(RegionId(z * self.desc.width + x))
                .unwrap_or_default()
        };
        WeatherState::blend(&[
            (state(x0, z0), (1.0 - tx) * (1.0 - tz)),
            (state(x1, z0), tx * (1.0 - tz)),
            (state(x0, z1), (1.0 - tx) * tz),
            (state(x1, z1), tx * tz),
        ])
    }
}

/// The chain's look of a region at game time `t`: `from` eased into `to` over the ramp.
fn region_look(region: &Region, t: f64) -> Look {
    if region.ramp_len_s <= 0.0 {
        return region.to;
    }
    let u = (((t - region.ramp_start_s) / f64::from(region.ramp_len_s)) as f32).clamp(0.0, 1.0);
    // Smoothstep: the change eases in and out.
    region.from.lerp(&region.to, u * u * (3.0 - 2.0 * u))
}
