//! Population profiles: archetype mixes and densities over the day, the week and the weather
//! (module spec, What to build 1; Data formats, population profile asset).

use euc_reflect::Reflect;
use euc_weather::{Curve24h, WeatherKind};
use serde::{Deserialize, Serialize};

use crate::{ArchetypeId, ArchetypeRole, DensityInputs, DensityKind, PopulationError};

/// The [`PopulationProfile`] format this build reads.
pub const POPULATION_PROFILE_VERSION: u16 = 1;

/// The largest hourly, weekday or weather multiplier (module spec: curves within `[0, 4] × base`).
pub const MAX_CURVE_SCALE: f32 = 4.0;

/// The largest base density a profile may give: 1,000 agents per 1,000 m² of sidewalk (one a
/// square metre) or per km of lane (one a metre). Anything above is a typo, not a city.
const MAX_BASE_DENSITY: f32 = 1000.0;

/// One weighted entry of a profile's archetype tables.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct WeightedArchetype {
    pub archetype: ArchetypeId,
    pub role: ArchetypeRole,
    /// Relative weight within the role; finite and not negative.
    pub weight: f32,
}

/// What a weather kind does to density: `scale` multiplies it while that kind is the weather.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct WeatherModifier {
    pub kind: WeatherKind,
    /// `0..=`[`MAX_CURVE_SCALE`].
    pub scale: f32,
}

/// A density over the day: `base` agents per unit, times the `hourly` multiplier at the hour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct DensityCurve {
    /// Agents per unit at a multiplier of 1; finite and not negative.
    pub base: f32,
    /// Multiplier per hour of the world clock, each sample `0..=`[`MAX_CURVE_SCALE`].
    pub hourly: Curve24h,
}

impl DensityCurve {
    /// The same density all day.
    pub const fn flat(base: f32) -> Self {
        Self {
            base,
            hourly: Curve24h::constant(1.0),
        }
    }

    /// Agents per unit at `hour`.
    pub fn at(&self, hour: f32) -> f32 {
        self.base * self.hourly.sample(hour)
    }
}

/// Who a district holds and how densely. Stored as RON. A district names its profile in
/// [`crate::DistrictRules::profile`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct PopulationProfile {
    pub version: u16,
    /// Unique within a game's tables.
    pub name: String,
    /// Weighted archetypes, by role. A role with a non-zero density needs a positive weight.
    pub archetypes: Vec<WeightedArchetype>,
    /// Pedestrians per 1,000 m² of sidewalk.
    pub pedestrians: DensityCurve,
    /// Vehicles per km of lane.
    pub vehicles: DensityCurve,
    /// The share of a street's parking spots that are taken, by the hour: `base` 0 to 1. The
    /// weekday and the weather do not change it.
    #[serde(default = "none_parked")]
    pub parked: DensityCurve,
    /// How often a parked car that can get out drives off, a real hour: 0 to 12, 0 for never. 1 is a
    /// busy street. The world clock's speed does not change it.
    #[serde(default)]
    pub parked_leave_per_h: f32,
    /// Multipliers by weather kind; a kind not listed scales by 1.
    pub weather: Vec<WeatherModifier>,
    /// Multipliers by weekday, `0..=6`, each `0..=`[`MAX_CURVE_SCALE`]. Day 0 of the world clock
    /// is weekday 0; a game names the days.
    pub weekday: [f32; 7],
}

/// The most often that a parked car may drive off, an hour.
const MAX_LEAVE_PER_H: f32 = 12.0;

/// Nobody parks where a profile does not say.
fn none_parked() -> DensityCurve {
    DensityCurve::flat(0.0)
}

impl Default for PopulationProfile {
    /// An empty profile: no archetypes, no density.
    fn default() -> Self {
        Self {
            version: POPULATION_PROFILE_VERSION,
            name: String::new(),
            archetypes: Vec::new(),
            pedestrians: DensityCurve::flat(0.0),
            vehicles: DensityCurve::flat(0.0),
            parked: none_parked(),
            parked_leave_per_h: 0.0,
            weather: Vec::new(),
            weekday: [1.0; 7],
        }
    }
}

impl PopulationProfile {
    /// Parses a profile and checks it.
    pub fn from_ron(text: &str) -> Result<Self, PopulationError> {
        let profile: Self =
            euc_reflect::from_ron(text).map_err(|err| PopulationError::Parse(err.to_string()))?;
        profile.validate()?;
        Ok(profile)
    }

    /// The profile as RON.
    pub fn to_ron(&self) -> Result<String, PopulationError> {
        euc_reflect::to_ron(self).map_err(|err| PopulationError::Parse(err.to_string()))
    }

    /// Checks the version and every range.
    pub fn validate(&self) -> Result<(), PopulationError> {
        let invalid = |what: String| Err(PopulationError::Invalid(what));
        let name = &self.name;
        if self.version == 0 || self.version > POPULATION_PROFILE_VERSION {
            return invalid(format!(
                "profile {name:?}: version {} (this build reads 1 to {POPULATION_PROFILE_VERSION})",
                self.version
            ));
        }
        if name.is_empty() {
            return invalid("a profile has no name".into());
        }
        for (i, entry) in self.archetypes.iter().enumerate() {
            if !entry.weight.is_finite() || entry.weight < 0.0 {
                return invalid(format!(
                    "profile {name:?}: archetype {:?} has weight {}",
                    entry.archetype, entry.weight
                ));
            }
            let twice = self.archetypes[..i]
                .iter()
                .any(|e| e.role == entry.role && e.archetype == entry.archetype);
            if twice {
                return invalid(format!(
                    "profile {name:?}: archetype {:?} is listed twice as {:?}",
                    entry.archetype, entry.role
                ));
            }
        }
        for (what, curve, most, role) in [
            (
                "Pedestrians",
                &self.pedestrians,
                MAX_BASE_DENSITY,
                ArchetypeRole::Pedestrian,
            ),
            (
                "Vehicles",
                &self.vehicles,
                MAX_BASE_DENSITY,
                ArchetypeRole::Vehicle,
            ),
            ("Parked", &self.parked, 1.0, ArchetypeRole::Vehicle),
        ] {
            if !curve.base.is_finite() || !(0.0..=most).contains(&curve.base) {
                return invalid(format!(
                    "profile {name:?}: {what} base {} is outside 0 to {most}",
                    curve.base
                ));
            }
            if let Some(hour) = curve.hourly.samples.iter().position(|s| !in_scale(*s)) {
                return invalid(format!(
                    "profile {name:?}: {what} hourly multiplier at hour {hour} is {} (0 to {MAX_CURVE_SCALE})",
                    curve.hourly.samples[hour]
                ));
            }
            let can_be_dense = curve.base > 0.0 && curve.hourly.samples.iter().any(|s| *s > 0.0);
            if can_be_dense && self.role_weight(role) <= 0.0 {
                return invalid(format!(
                    "profile {name:?}: {what} density is not zero but no {role:?} archetype has weight"
                ));
            }
        }
        if !(0.0..=MAX_LEAVE_PER_H).contains(&self.parked_leave_per_h) {
            return invalid(format!(
                "profile {name:?}: parked_leave_per_h {} is outside 0 to {MAX_LEAVE_PER_H}",
                self.parked_leave_per_h
            ));
        }
        for (i, modifier) in self.weather.iter().enumerate() {
            if !in_scale(modifier.scale) {
                return invalid(format!(
                    "profile {name:?}: weather {:?} scale {} (0 to {MAX_CURVE_SCALE})",
                    modifier.kind, modifier.scale
                ));
            }
            if self.weather[..i].iter().any(|m| m.kind == modifier.kind) {
                return invalid(format!(
                    "profile {name:?}: weather {:?} is listed twice",
                    modifier.kind
                ));
            }
        }
        if let Some(day) = self.weekday.iter().position(|s| !in_scale(*s)) {
            return invalid(format!(
                "profile {name:?}: weekday {day} multiplier {} (0 to {MAX_CURVE_SCALE})",
                self.weekday[day]
            ));
        }
        Ok(())
    }

    /// The total weight of `role`'s archetypes.
    pub fn role_weight(&self, role: ArchetypeRole) -> f32 {
        self.archetypes
            .iter()
            .filter(|e| e.role == role)
            .map(|e| e.weight)
            .sum()
    }

    /// The multiplier while `kind` is the weather: its modifier, or 1 when it has none.
    pub fn weather_scale(&self, kind: WeatherKind) -> f32 {
        self.weather
            .iter()
            .find(|m| m.kind == kind)
            .map_or(1.0, |m| m.scale)
    }

    /// The multiplier on `weekday`, taken modulo 7.
    pub fn weekday_scale(&self, weekday: u8) -> f32 {
        self.weekday[usize::from(weekday % 7)]
    }

    /// Agents per unit (1,000 m² of sidewalk, or km of lane) at these inputs: the base, times
    /// the hourly, weekday and weather multipliers. `inputs.scale` and the district's scale are
    /// applied by the density field, not here.
    pub fn density(&self, kind: DensityKind, inputs: &DensityInputs) -> f32 {
        let curve = match kind {
            DensityKind::Pedestrians => &self.pedestrians,
            DensityKind::Vehicles => &self.vehicles,
        };
        curve.at(inputs.hour)
            * self.weekday_scale(inputs.weekday)
            * self.weather_scale(inputs.weather)
    }

    /// The archetype of `role` that a uniform draw `unit` in `[0, 1)` picks, by weight: entries
    /// in list order, each owning a share of `[0, 1)` as wide as its weight's share. A `unit`
    /// outside `[0, 1)` is clamped into it (NaN reads as 0). `None` when the role has no weight.
    pub fn pick(&self, role: ArchetypeRole, unit: f32) -> Option<ArchetypeId> {
        let total = self.role_weight(role);
        if total <= 0.0 || !total.is_finite() {
            return None;
        }
        let unit = if unit.is_nan() {
            0.0
        } else {
            unit.clamp(0.0, 1.0)
        };
        let goal = unit * total;
        let mut last = None;
        let mut sum = 0.0;
        for entry in self
            .archetypes
            .iter()
            .filter(|e| e.role == role && e.weight > 0.0)
        {
            sum += entry.weight;
            last = Some(entry.archetype);
            if goal < sum {
                return last;
            }
        }
        // A draw at the very top (or float rounding in the sum) picks the last entry.
        last
    }
}

fn in_scale(value: f32) -> bool {
    value.is_finite() && (0.0..=MAX_CURVE_SCALE).contains(&value)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small, valid profile the crate's tests share.
    pub(crate) fn downtown() -> PopulationProfile {
        let mut hourly = [1.0; 24];
        hourly[3] = 0.25;
        hourly[8] = 2.0;
        PopulationProfile {
            version: POPULATION_PROFILE_VERSION,
            name: "downtown".into(),
            archetypes: vec![
                WeightedArchetype {
                    archetype: ArchetypeId(1),
                    role: ArchetypeRole::Pedestrian,
                    weight: 3.0,
                },
                WeightedArchetype {
                    archetype: ArchetypeId(2),
                    role: ArchetypeRole::Pedestrian,
                    weight: 1.0,
                },
                WeightedArchetype {
                    archetype: ArchetypeId(10),
                    role: ArchetypeRole::Vehicle,
                    weight: 1.0,
                },
                WeightedArchetype {
                    archetype: ArchetypeId(20),
                    role: ArchetypeRole::Driver,
                    weight: 1.0,
                },
            ],
            pedestrians: DensityCurve {
                base: 20.0,
                hourly: Curve24h { samples: hourly },
            },
            vehicles: DensityCurve::flat(30.0),
            parked: DensityCurve::flat(0.4),
            parked_leave_per_h: 0.0,
            weather: vec![
                WeatherModifier {
                    kind: WeatherKind::Rain,
                    scale: 0.5,
                },
                WeatherModifier {
                    kind: WeatherKind::Clear,
                    scale: 1.25,
                },
            ],
            weekday: [1.0, 1.0, 1.0, 1.0, 1.0, 1.5, 0.5],
        }
    }

    fn inputs(hour: f32, weekday: u8, weather: WeatherKind) -> DensityInputs {
        DensityInputs {
            hour,
            weekday,
            weather,
            scale: 1.0,
        }
    }

    #[test]
    fn profile_round_trips_through_ron() {
        let profile = downtown();
        profile.validate().unwrap();
        let text = profile.to_ron().unwrap();
        assert_eq!(PopulationProfile::from_ron(&text).unwrap(), profile);
        assert!(matches!(
            PopulationProfile::from_ron("(version: 1, name: )"),
            Err(PopulationError::Parse(_))
        ));
    }

    #[test]
    fn nobody_parks_where_a_profile_does_not_say() {
        let new = downtown().to_ron().unwrap();
        // A file from before the field: without it and its curve.
        let from = new.find("parked").unwrap();
        let to = from + new[from..].find("weather").unwrap();
        let old = PopulationProfile::from_ron(&(new[..from].to_string() + &new[to..])).unwrap();
        assert_eq!(old.parked, DensityCurve::flat(0.0));
        let again = PopulationProfile {
            parked: downtown().parked,
            ..old
        };
        assert_eq!(again, downtown());
    }

    #[test]
    fn validate_refuses_profiles_out_of_range() {
        type Breaker = fn(&mut PopulationProfile);
        let cases: [(&str, Breaker); 16] = [
            ("version 0", |p| p.version = 0),
            ("future version", |p| {
                p.version = POPULATION_PROFILE_VERSION + 1
            }),
            ("no name", |p| p.name.clear()),
            ("negative weight", |p| p.archetypes[0].weight = -1.0),
            ("NaN weight", |p| p.archetypes[0].weight = f32::NAN),
            ("duplicate archetype", |p| {
                p.archetypes[1].archetype = ArchetypeId(1)
            }),
            ("negative base", |p| p.pedestrians.base = -0.5),
            ("huge base", |p| p.vehicles.base = 1.0e6),
            ("more parked than spots", |p| p.parked.base = 1.1),
            ("parked hourly NaN", |p| {
                p.parked.hourly.samples[2] = f32::NAN
            }),
            ("hourly above 4", |p| p.pedestrians.hourly.samples[5] = 4.5),
            ("weather NaN", |p| p.weather[0].scale = f32::NAN),
            ("weather twice", |p| p.weather[1].kind = WeatherKind::Rain),
            ("weekday negative", |p| p.weekday[6] = -1.0),
            ("vehicles dense but no vehicle", |p| {
                p.parked.base = 0.0;
                p.archetypes.retain(|e| e.role != ArchetypeRole::Vehicle)
            }),
            ("cars parked but no vehicle", |p| {
                p.vehicles.base = 0.0;
                p.archetypes.retain(|e| e.role != ArchetypeRole::Vehicle)
            }),
        ];
        for (what, breaker) in cases {
            let mut profile = downtown();
            breaker(&mut profile);
            assert!(
                matches!(profile.validate(), Err(PopulationError::Invalid(_))),
                "{what} was accepted"
            );
        }
        // A role with no density needs no archetypes.
        let mut quiet = downtown();
        quiet.vehicles.base = 0.0;
        quiet.parked.base = 0.0;
        quiet
            .archetypes
            .retain(|e| e.role != ArchetypeRole::Vehicle);
        quiet.validate().unwrap();
        PopulationProfile {
            name: "empty".into(),
            ..PopulationProfile::default()
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn density_follows_hour_weekday_and_weather() {
        let p = downtown();
        let ped = DensityKind::Pedestrians;
        // Base 20, hour 0 multiplier 1, weekday 0 multiplier 1, no modifier for fog.
        assert_eq!(p.density(ped, &inputs(0.0, 0, WeatherKind::Fog)), 20.0);
        // Hour 8 is 2, rain halves, weekday 5 is 1.5: 20 × 2 × 1.5 × 0.5.
        assert_eq!(p.density(ped, &inputs(8.0, 5, WeatherKind::Rain)), 30.0);
        // Halfway between hour 3 (0.25) and hour 4 (1).
        assert_eq!(
            p.density(ped, &inputs(3.5, 0, WeatherKind::Fog)),
            20.0 * 0.625
        );
        // Weekdays wrap, clear sky lifts by a quarter, vehicles are flat.
        assert_eq!(
            p.density(DensityKind::Vehicles, &inputs(3.0, 13, WeatherKind::Clear)),
            30.0 * 0.5 * 1.25
        );
        assert_eq!(p.weather_scale(WeatherKind::Snow), 1.0);
    }

    #[test]
    fn pick_follows_the_weights() {
        let p = downtown();
        let ped = ArchetypeRole::Pedestrian;
        // Archetype 1 owns [0, 0.75), archetype 2 [0.75, 1).
        assert_eq!(p.pick(ped, 0.0), Some(ArchetypeId(1)));
        assert_eq!(p.pick(ped, 0.7499), Some(ArchetypeId(1)));
        assert_eq!(p.pick(ped, 0.75), Some(ArchetypeId(2)));
        assert_eq!(p.pick(ped, 0.9999), Some(ArchetypeId(2)));
        assert_eq!(p.pick(ped, 1.0), Some(ArchetypeId(2)));
        assert_eq!(p.pick(ped, f32::NAN), Some(ArchetypeId(1)));
        assert_eq!(p.pick(ped, -3.0), Some(ArchetypeId(1)));
        assert_eq!(p.pick(ArchetypeRole::Vehicle, 0.5), Some(ArchetypeId(10)));
        assert_eq!(p.pick(ArchetypeRole::Wildlife, 0.5), None);
        // Over a fine sweep the shares match the weights.
        let picks_of_1 = (0..4000)
            .filter(|i| p.pick(ped, *i as f32 / 4000.0) == Some(ArchetypeId(1)))
            .count();
        assert_eq!(picks_of_1, 3000);
    }
}
