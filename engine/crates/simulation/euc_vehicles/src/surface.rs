//! How much each kind of ground grips a tyre (vehicles spec, Data formats and schemas).

use euc_ecs::Resource;
use euc_physics::SurfaceType;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::VehicleError;

/// What one surface does to a tyre.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::SurfaceGrip")]
#[serde(default)]
pub struct SurfaceGrip {
    /// The project's surface id, physics' [`SurfaceType`].
    pub surface: u32,
    /// Multiplies a tyre's peak friction when the surface is dry.
    pub grip: f32,
    /// Multiplies `grip` again when the surface is soaked; in between by how wet it is.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub wet_grip_scale: f32,
    /// Multiplies a tyre's rolling resistance: loose ground holds a wheel back.
    pub rolling_resistance: f32,
}

impl Default for SurfaceGrip {
    fn default() -> Self {
        Self {
            surface: 0,
            grip: 1.0,
            wet_grip_scale: 0.7,
            rolling_resistance: 1.0,
        }
    }
}

impl SurfaceGrip {
    /// The grip at a wetness from 0 to 1.
    pub fn grip_at(&self, wetness: f32) -> f32 {
        let wet = if wetness.is_finite() {
            wetness.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.grip * (1.0 + (self.wet_grip_scale - 1.0) * wet)
    }
}

/// The document a table is written as.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::SurfaceGripList")]
#[serde(default)]
struct SurfaceGripList {
    /// What a surface with no row of its own does.
    other: SurfaceGrip,
    surfaces: Vec<SurfaceGrip>,
}

/// The grip of every surface a project has. A surface it does not list grips as `other` does,
/// which is dry road unless the table says something else.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceGripTable {
    other: SurfaceGrip,
    /// By surface, for a search.
    rows: Vec<SurfaceGrip>,
}

impl Resource for SurfaceGripTable {}

impl SurfaceGripTable {
    /// Checks the rows: every number finite and not negative, no surface twice.
    pub fn new(
        other: SurfaceGrip,
        rows: impl IntoIterator<Item = SurfaceGrip>,
    ) -> Result<Self, VehicleError> {
        let mut rows: Vec<SurfaceGrip> = rows.into_iter().collect();
        rows.sort_by_key(|row| row.surface);
        if let Some(pair) = rows.windows(2).find(|p| p[0].surface == p[1].surface) {
            return Err(VehicleError::InvalidSurfaces(format!(
                "surface {} is listed twice",
                pair[0].surface
            )));
        }
        for row in rows.iter().chain([&other]) {
            for (name, value) in [
                ("grip", row.grip),
                ("wet_grip_scale", row.wet_grip_scale),
                ("rolling_resistance", row.rolling_resistance),
            ] {
                if !value.is_finite() || value < 0.0 {
                    return Err(VehicleError::InvalidSurfaces(format!(
                        "surface {}: {name} is {value}",
                        row.surface
                    )));
                }
            }
            if row.surface > u32::from(u16::MAX) {
                return Err(VehicleError::InvalidSurfaces(format!(
                    "surface {} is past the largest id, {}",
                    row.surface,
                    u16::MAX
                )));
            }
        }
        Ok(Self { other, rows })
    }

    /// Reads a table from RON: `(other: (grip: 1.0), surfaces: [(surface: 3, grip: 0.2)])`.
    pub fn from_ron(text: &str) -> Result<Self, VehicleError> {
        let list: SurfaceGripList = euc_reflect::from_ron(text)
            .map_err(|err| VehicleError::InvalidSurfaces(err.to_string()))?;
        Self::new(list.other, list.surfaces)
    }

    /// All that is in it, for a hash.
    pub(crate) fn document(&self) -> (&SurfaceGrip, &[SurfaceGrip]) {
        (&self.other, &self.rows)
    }

    pub fn get(&self, surface: SurfaceType) -> &SurfaceGrip {
        let id = u32::from(surface.0);
        match self.rows.binary_search_by_key(&id, |row| row.surface) {
            Ok(at) => &self.rows[at],
            Err(_) => &self.other,
        }
    }
}
