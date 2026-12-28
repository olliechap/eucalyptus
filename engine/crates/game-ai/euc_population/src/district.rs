//! District rules and the tables that resolve them (module spec, What to build 2).

use euc_ecs::Resource;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::{DistrictId, PopulationError, PopulationProfile};

/// The [`DistrictTable`] format this build reads.
pub const DISTRICT_TABLE_VERSION: u16 = 1;

/// A district's driving culture: Intelligent Driver Model and MOBIL parameters, read by
/// traffic (POP-02). The defaults are the published models' textbook values for city traffic.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[serde(default)]
pub struct DriverParams {
    /// Desired speed as a share of the lane's limit, `0.5..=1.5`.
    pub desired_speed_factor: f32,
    /// IDM safe time headway, `0.5..=3` s (module spec: 1.0 to 1.8 in practice).
    pub time_headway_s: f32,
    /// IDM jam distance, `0.5..=10` m.
    pub min_gap_m: f32,
    /// IDM maximum acceleration, `0.3..=6` m/s².
    pub max_accel_m_s2: f32,
    /// IDM comfortable deceleration, `0.5..=9` m/s². Traffic counts it as 2 at most for a line
    /// and 6 at most behind a car, so that a car can still stop.
    pub comfort_decel_m_s2: f32,
    /// MOBIL politeness, `0..=1`: how much a lane change weighs the followers' loss.
    pub politeness: f32,
    /// MOBIL threshold, `0..=2` m/s²: the gain a lane change must beat.
    pub change_threshold_m_s2: f32,
    /// `0..=1`: gap acceptance and road rage lean, for behaviour.
    pub aggression: f32,
    /// Horn presses a minute while blocked, `0..=60`.
    pub honk_per_min: f32,
}

impl Default for DriverParams {
    fn default() -> Self {
        Self {
            desired_speed_factor: 1.0,
            time_headway_s: 1.5,
            min_gap_m: 2.0,
            max_accel_m_s2: 1.5,
            comfort_decel_m_s2: 2.0,
            politeness: 0.3,
            change_threshold_m_s2: 0.1,
            aggression: 0.3,
            honk_per_min: 1.0,
        }
    }
}

impl DriverParams {
    fn validate(&self, district: DistrictId) -> Result<(), PopulationError> {
        check_ranges(district, "driver.", &self.ranges())
    }

    /// Every field with its name and the least and the most it may be.
    pub(crate) fn ranges(&self) -> [(&'static str, f32, f32, f32); 9] {
        [
            ("desired_speed_factor", self.desired_speed_factor, 0.5, 1.5),
            ("time_headway_s", self.time_headway_s, 0.5, 3.0),
            ("min_gap_m", self.min_gap_m, 0.5, 10.0),
            ("max_accel_m_s2", self.max_accel_m_s2, 0.3, 6.0),
            ("comfort_decel_m_s2", self.comfort_decel_m_s2, 0.5, 9.0),
            ("politeness", self.politeness, 0.0, 1.0),
            (
                "change_threshold_m_s2",
                self.change_threshold_m_s2,
                0.0,
                2.0,
            ),
            ("aggression", self.aggression, 0.0, 1.0),
            ("honk_per_min", self.honk_per_min, 0.0, 60.0),
        ]
    }
}

/// What one district is like (module spec, API sketch). Ambient events join with their WP.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct DistrictRules {
    pub id: DistrictId,
    /// For tools and debug views.
    pub name: String,
    /// The [`PopulationProfile::name`] this district uses.
    pub profile: String,
    /// Multiplies the profile's densities here, `0..=4`.
    pub density_scale: f32,
    pub driver: DriverParams,
    /// Patrol density multiplier, `0..=10`.
    pub police_presence: f32,
    /// No emergency response arrives sooner than this, `0..=600` s.
    pub response_eta_floor_s: f32,
}

impl DistrictRules {
    /// A district with the default driver, police presence 1 and a 30 s response floor.
    pub fn new(id: DistrictId, name: &str, profile: &str) -> Self {
        Self {
            id,
            name: name.into(),
            profile: profile.into(),
            density_scale: 1.0,
            driver: DriverParams::default(),
            police_presence: 1.0,
            response_eta_floor_s: 30.0,
        }
    }

    /// Checks every range.
    pub fn validate(&self) -> Result<(), PopulationError> {
        let fields = [
            ("density_scale", self.density_scale, 0.0, 4.0),
            ("police_presence", self.police_presence, 0.0, 10.0),
            (
                "response_eta_floor_s",
                self.response_eta_floor_s,
                0.0,
                600.0,
            ),
        ];
        check_ranges(self.id, "", &fields)?;
        self.driver.validate(self.id)
    }
}

fn check_ranges(
    district: DistrictId,
    prefix: &str,
    fields: &[(&str, f32, f32, f32)],
) -> Result<(), PopulationError> {
    for &(field, value, min, max) in fields {
        if !value.is_finite() || !(min..=max).contains(&value) {
            return Err(PopulationError::Invalid(format!(
                "district {district:?}: {prefix}{field} is {value} ({min} to {max})"
            )));
        }
    }
    Ok(())
}

/// A game's district rules as one RON file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct DistrictTable {
    pub version: u16,
    pub districts: Vec<DistrictRules>,
}

impl DistrictTable {
    /// Parses a table and checks its version and each district's ranges. Profile names are
    /// resolved by [`PopulationTables::new`].
    pub fn from_ron(text: &str) -> Result<Self, PopulationError> {
        let table: Self =
            euc_reflect::from_ron(text).map_err(|err| PopulationError::Parse(err.to_string()))?;
        if table.version == 0 || table.version > DISTRICT_TABLE_VERSION {
            return Err(PopulationError::Invalid(format!(
                "district table version {} (this build reads 1 to {DISTRICT_TABLE_VERSION})",
                table.version
            )));
        }
        for district in &table.districts {
            district.validate()?;
        }
        Ok(table)
    }

    /// The table as RON.
    pub fn to_ron(&self) -> Result<String, PopulationError> {
        euc_reflect::to_ron(self).map_err(|err| PopulationError::Parse(err.to_string()))
    }
}

/// Profiles and districts, checked and resolved once so lookups are binary searches: districts
/// by ascending id, profiles by name, and each district's profile as an index. An ECS resource.
#[derive(Clone, Debug, Default)]
pub struct PopulationTables {
    profiles: Vec<PopulationProfile>,
    districts: Vec<DistrictRules>,
    /// `district_profile[i]` indexes `profiles` for `districts[i]`.
    district_profile: Vec<usize>,
}

impl Resource for PopulationTables {}

impl PopulationTables {
    /// Validates every profile and district, refuses duplicates, and resolves each district's
    /// profile by name. The input order does not matter.
    pub fn new(
        mut profiles: Vec<PopulationProfile>,
        mut districts: Vec<DistrictRules>,
    ) -> Result<Self, PopulationError> {
        for profile in &profiles {
            profile.validate()?;
        }
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some(pair) = profiles.windows(2).find(|w| w[0].name == w[1].name) {
            return Err(PopulationError::DuplicateProfile(pair[0].name.clone()));
        }
        for district in &districts {
            district.validate()?;
        }
        districts.sort_by_key(|d| d.id);
        if let Some(pair) = districts.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(PopulationError::DuplicateDistrict(pair[0].id));
        }
        let mut district_profile = Vec::with_capacity(districts.len());
        for district in &districts {
            let index = profiles
                .binary_search_by(|p| p.name.as_str().cmp(&district.profile))
                .map_err(|_| PopulationError::UnknownProfile {
                    district: district.id,
                    profile: district.profile.clone(),
                })?;
            district_profile.push(index);
        }
        Ok(Self {
            profiles,
            districts,
            district_profile,
        })
    }

    /// The position of `id` in [`Self::districts`].
    pub fn district_index(&self, id: DistrictId) -> Option<usize> {
        self.districts.binary_search_by_key(&id, |d| d.id).ok()
    }

    pub fn rules(&self, id: DistrictId) -> Option<&DistrictRules> {
        self.district_index(id).map(|i| &self.districts[i])
    }

    /// The profile district `id` uses.
    pub fn profile_of(&self, id: DistrictId) -> Option<&PopulationProfile> {
        self.district_index(id)
            .map(|i| &self.profiles[self.district_profile[i]])
    }

    /// The profile of district number `index` in [`Self::districts`].
    pub(crate) fn profile_at(&self, index: usize) -> &PopulationProfile {
        &self.profiles[self.district_profile[index]]
    }

    pub fn profile(&self, name: &str) -> Option<&PopulationProfile> {
        self.profiles
            .binary_search_by(|p| p.name.as_str().cmp(name))
            .ok()
            .map(|i| &self.profiles[i])
    }

    /// Every district, by ascending id.
    pub fn districts(&self) -> &[DistrictRules] {
        &self.districts
    }

    /// Every profile, by name.
    pub fn profiles(&self) -> &[PopulationProfile] {
        &self.profiles
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::tests::downtown;

    fn quiet() -> PopulationProfile {
        PopulationProfile {
            name: "quiet".into(),
            ..PopulationProfile::default()
        }
    }

    #[test]
    fn tables_resolve_each_district_profile() {
        let tables = PopulationTables::new(
            vec![quiet(), downtown()],
            vec![
                DistrictRules::new(DistrictId(7), "park", "quiet"),
                DistrictRules::new(DistrictId(2), "core", "downtown"),
                DistrictRules::new(DistrictId(3), "core east", "downtown"),
            ],
        )
        .unwrap();
        let ids: Vec<_> = tables.districts().iter().map(|d| d.id.0).collect();
        assert_eq!(ids, [2, 3, 7]);
        assert_eq!(tables.profile_of(DistrictId(7)).unwrap().name, "quiet");
        assert_eq!(tables.profile_of(DistrictId(3)).unwrap().name, "downtown");
        assert_eq!(tables.rules(DistrictId(2)).unwrap().name, "core");
        assert!(tables.rules(DistrictId(4)).is_none());
        assert!(tables.profile_of(DistrictId(4)).is_none());
        assert_eq!(tables.profile("quiet").unwrap().name, "quiet");
        assert!(tables.profile("nowhere").is_none());
    }

    #[test]
    fn tables_refuse_unknown_and_duplicate_entries() {
        let unknown = PopulationTables::new(
            vec![quiet()],
            vec![DistrictRules::new(DistrictId(1), "a", "downtown")],
        );
        assert_eq!(
            unknown.unwrap_err(),
            PopulationError::UnknownProfile {
                district: DistrictId(1),
                profile: "downtown".into()
            }
        );
        let twice = PopulationTables::new(
            vec![quiet()],
            vec![
                DistrictRules::new(DistrictId(1), "a", "quiet"),
                DistrictRules::new(DistrictId(1), "b", "quiet"),
            ],
        );
        assert_eq!(
            twice.unwrap_err(),
            PopulationError::DuplicateDistrict(DistrictId(1))
        );
        let profile_twice = PopulationTables::new(vec![quiet(), quiet()], vec![]);
        assert_eq!(
            profile_twice.unwrap_err(),
            PopulationError::DuplicateProfile("quiet".into())
        );
        let mut bad = DistrictRules::new(DistrictId(1), "a", "quiet");
        bad.driver.politeness = 2.0;
        assert!(matches!(
            PopulationTables::new(vec![quiet()], vec![bad]),
            Err(PopulationError::Invalid(_))
        ));
        let mut bad = DistrictRules::new(DistrictId(1), "a", "quiet");
        bad.density_scale = f32::INFINITY;
        assert!(matches!(bad.validate(), Err(PopulationError::Invalid(_))));
        let mut broken = quiet();
        broken.weekday[0] = 9.0;
        assert!(matches!(
            PopulationTables::new(vec![broken], vec![]),
            Err(PopulationError::Invalid(_))
        ));
    }

    #[test]
    fn district_table_round_trips_through_ron() {
        let mut core = DistrictRules::new(DistrictId(2), "core", "downtown");
        core.driver.aggression = 0.8;
        core.density_scale = 1.5;
        let table = DistrictTable {
            version: DISTRICT_TABLE_VERSION,
            districts: vec![core, DistrictRules::new(DistrictId(7), "park", "quiet")],
        };
        let text = table.to_ron().unwrap();
        assert_eq!(DistrictTable::from_ron(&text).unwrap(), table);
        // Driver fields left out take their defaults.
        let short = "(version: 1, districts: [(id: (3), name: \"x\", profile: \"quiet\", \
                     density_scale: 1.0, driver: (aggression: 0.9), police_presence: 1.0, \
                     response_eta_floor_s: 10.0)])";
        let parsed = DistrictTable::from_ron(short).unwrap();
        assert_eq!(parsed.districts[0].driver.aggression, 0.9);
        assert_eq!(parsed.districts[0].driver.time_headway_s, 1.5);
        let future = text.replacen("version: 1", "version: 2", 1);
        assert!(matches!(
            DistrictTable::from_ron(&future),
            Err(PopulationError::Invalid(_))
        ));
    }
}
