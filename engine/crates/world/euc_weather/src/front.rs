//! Weather fronts and the override stack (WTHR-04).
//!
//! A front is a moving disc of weather: inside its footprint the regions' weather blends
//! toward the front's profile, fully at the centre and not at all at the rim. Fronts are what
//! make weather travel across a large map. An override is authored weather (a mission's
//! storm, a cinematic's clear sky) that replaces what the simulation gives a region, by rank.
//!
//! Both live in the [`WeatherGrid`](crate::WeatherGrid), so [`sample`](crate::WeatherGrid::sample)
//! stays a pure function of the grid.

use euc_math::{Vec3, WorldPos};
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::state::{RegionId, WeatherKind, WeatherState};

/// The most fronts a grid holds at once (the snapshot's cap).
pub const MAX_FRONTS: usize = 32;
/// The range a front's radius is held to, in metres.
pub const FRONT_RADIUS_MIN_M: f32 = 2_000.0;
pub const FRONT_RADIUS_MAX_M: f32 = 15_000.0;
/// Game seconds a front takes to build to full strength after it spawns, and to fade before
/// its lifetime ends.
pub const FRONT_FADE_S: f32 = 600.0;

/// The built-in override ranks. Higher wins: cinematic > mission > match > simulation.
pub const RANK_SIM: i16 = 0;
pub const RANK_MATCH: i16 = 10;
pub const RANK_MISSION: i16 = 20;
pub const RANK_CINEMATIC: i16 = 30;

/// A kind of weather front.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Reflect,
)]
pub enum FrontKind {
    Warm,
    Cold,
    StormCell,
    FogBank,
    Sandstorm,
}

impl FrontKind {
    pub const ALL: [FrontKind; 5] = [
        FrontKind::Warm,
        FrontKind::Cold,
        FrontKind::StormCell,
        FrontKind::FogBank,
        FrontKind::Sandstorm,
    ];

    /// The weather this kind of front carries at its centre.
    pub fn profile(self) -> WeatherState {
        let (kind, intensity) = match self {
            FrontKind::Warm => (WeatherKind::Rain, 0.4),
            FrontKind::Cold => (WeatherKind::Rain, 0.8),
            FrontKind::StormCell => (WeatherKind::Storm, 0.9),
            FrontKind::FogBank => (WeatherKind::Fog, 0.9),
            FrontKind::Sandstorm => (WeatherKind::Sandstorm, 0.9),
        };
        WeatherState::of_kind(kind, intensity, 15.0, 0.5)
    }

    /// What the front adds to the air temperature at its centre, in °C, on top of what its
    /// weather does: a cold front drops it, a warm front lifts it.
    pub fn temperature_delta_c(self) -> f32 {
        match self {
            FrontKind::Warm => 4.0,
            FrontKind::Cold => -6.0,
            FrontKind::StormCell => -2.0,
            FrontKind::FogBank => 0.0,
            FrontKind::Sandstorm => 1.0,
        }
    }
}

/// A front's handle in its grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FrontId(pub u32);

/// A moving disc of weather.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherFront {
    pub kind: FrontKind,
    /// The centre on the ground plane; `y` is not read.
    pub centre: WorldPos,
    /// Metres a game second; `y` is not read.
    pub velocity_m_s: Vec3,
    /// Held to `2_000..=15_000` when the front spawns.
    pub radius_m: f32,
    /// The weather at the centre. Its `temperature_c` and `humidity` are not read: a front
    /// shifts the climate's temperature by its weather and its kind, as a region's own
    /// weather does, so a front that lives through a night follows the night.
    pub profile: WeatherState,
    /// Game seconds since it spawned. The grid advances it.
    pub age_s: f32,
    /// Game seconds the front lives; 0 or less means until it leaves the grid.
    pub lifetime_s: f32,
}

impl WeatherFront {
    /// A front of `kind` with that kind's profile, which lives until it leaves the grid.
    pub fn new(kind: FrontKind, centre: WorldPos, velocity_m_s: Vec3, radius_m: f32) -> Self {
        Self {
            kind,
            centre,
            velocity_m_s,
            radius_m,
            profile: kind.profile(),
            age_s: 0.0,
            lifetime_s: 0.0,
        }
    }

    /// The same front with a lifetime in game seconds.
    pub fn with_lifetime(mut self, lifetime_s: f32) -> Self {
        self.lifetime_s = lifetime_s;
        self
    }

    /// The same front carrying other weather.
    pub fn with_profile(mut self, profile: WeatherState) -> Self {
        self.profile = profile;
        self
    }

    /// How strongly the front's weather replaces a region's at `distance_m` from its centre,
    /// `0..=1`: 1 at the centre, easing to 0 at the rim, scaled by the fade in after it
    /// spawns and the fade out before its lifetime ends.
    pub fn weight_at(&self, distance_m: f64) -> f32 {
        if self.radius_m.is_nan() || self.radius_m <= 0.0 || !distance_m.is_finite() {
            return 0.0;
        }
        let u = (1.0 - distance_m / f64::from(self.radius_m)).clamp(0.0, 1.0) as f32;
        u * u * (3.0 - 2.0 * u) * self.envelope()
    }

    /// The fade in and out over the front's life, `0..=1`.
    pub fn envelope(&self) -> f32 {
        let age = self.age_s.max(0.0);
        let mut envelope = (age / FRONT_FADE_S).min(1.0);
        if self.lifetime_s > 0.0 {
            envelope = envelope.min(((self.lifetime_s - age) / FRONT_FADE_S).clamp(0.0, 1.0));
        }
        envelope
    }
}

/// An override's handle in its grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OverrideId(pub u32);

/// Authored weather over the simulation's. Among the overrides that cover a region the
/// highest `rank` wins, and of two with the same rank the one pushed later. The built-in
/// ranks are [`RANK_SIM`], [`RANK_MATCH`], [`RANK_MISSION`] and [`RANK_CINEMATIC`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeatherOverride {
    pub rank: i16,
    /// The region it covers; `None` is the whole world.
    pub region: Option<RegionId>,
    /// The weather it shows, whole: temperature and humidity too.
    pub state: WeatherState,
    /// If true, the chain underneath does not run while this covers a region: when the
    /// override is popped the region carries on from where it was. If false the chain keeps
    /// changing unseen.
    pub hold: bool,
}

impl WeatherOverride {
    /// An override of the whole world.
    pub fn world(rank: i16, state: WeatherState) -> Self {
        Self {
            rank,
            region: None,
            state,
            hold: false,
        }
    }

    /// An override of one region.
    pub fn region(rank: i16, region: RegionId, state: WeatherState) -> Self {
        Self {
            rank,
            region: Some(region),
            state,
            hold: false,
        }
    }

    /// The same override, holding the chain underneath.
    pub fn holding(mut self) -> Self {
        self.hold = true;
        self
    }

    /// Whether it covers `region`.
    pub fn covers(&self, region: RegionId) -> bool {
        self.region.is_none_or(|r| r == region)
    }
}
