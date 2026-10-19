//! Agent profile assets in RON.

use serde::Deserialize;

use crate::{AgentProfile, AreaId, NavError, NavLayer, QueryFilter};

/// An agent profile as authored:
/// `(name: "Human", layer: 0, radius_m: 0.4, height_m: 1.8, max_step_m: 0.4, max_slope_deg: 45)`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProfileAsset {
    pub name: String,
    #[serde(default)]
    pub layer: u8,
    pub radius_m: f32,
    pub height_m: f32,
    pub max_step_m: f32,
    pub max_slope_deg: f32,
    /// Voxel size for this profile's bakes; the `nav.voxel_size_m` setting when absent.
    #[serde(default)]
    pub voxel_size_m: Option<f32>,
    /// Areas the profile may walk; all when absent.
    #[serde(default)]
    pub areas_allowed: Option<Vec<u8>>,
}

impl AgentProfileAsset {
    /// Parses and checks one profile.
    pub fn from_ron(text: &str) -> Result<Self, NavError> {
        let asset: Self = ron::from_str(text).map_err(|e| NavError::BadAsset(e.to_string()))?;
        asset.profile()?;
        if let Some(v) = asset.voxel_size_m {
            if !(v.is_finite() && (0.05..=1.0).contains(&v)) {
                return Err(NavError::BadAsset(format!(
                    "{}: voxel_size_m must be 0.05 to 1",
                    asset.name
                )));
            }
        }
        if let Some(areas) = &asset.areas_allowed {
            if let Some(a) = areas.iter().find(|a| usize::from(**a) >= AreaId::COUNT) {
                return Err(NavError::BadAsset(format!(
                    "{}: area {a} is not below 64",
                    asset.name
                )));
            }
        }
        Ok(asset)
    }

    /// The runtime profile.
    pub fn profile(&self) -> Result<AgentProfile, NavError> {
        let p = AgentProfile {
            name: self.name.clone(),
            radius_m: self.radius_m,
            height_m: self.height_m,
            max_step_m: self.max_step_m,
            max_slope_rad: self.max_slope_deg.to_radians(),
            layer: NavLayer(self.layer),
        };
        p.validate()?;
        Ok(p)
    }

    /// A filter that allows only the profile's areas.
    pub fn filter(&self) -> QueryFilter {
        let mut f = QueryFilter::default();
        if let Some(areas) = &self.areas_allowed {
            f.include = areas
                .iter()
                .filter(|a| usize::from(**a) < AreaId::COUNT)
                .fold(0u64, |m, a| m | (1 << a));
        }
        f
    }
}
