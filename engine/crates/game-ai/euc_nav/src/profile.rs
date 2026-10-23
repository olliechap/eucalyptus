//! Agent profile assets in RON.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
    AgentProfile, AreaId, LinkCost, LinkCosts, NavError, NavLayer, NavLinkKind, QueryFilter,
};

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
    /// Link costs by kind name (`jump`, `drop`, `vault`, `ladder`, `door`, `elevator`,
    /// `vehicle_entry`, `teleport`, `custom`); kinds left out keep the `Human` costs.
    #[serde(default)]
    pub links: BTreeMap<String, LinkCostAsset>,
}

/// One link kind's cost as authored: `(extra_m: 3.0, pace: 0.4, settle_s: 0.5)`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCostAsset {
    pub extra_m: f32,
    pub pace: f32,
    #[serde(default)]
    pub settle_s: f32,
}

fn link_kind(name: &str) -> Option<NavLinkKind> {
    Some(match name {
        "jump" => NavLinkKind::Jump,
        "drop" => NavLinkKind::Drop,
        "vault" => NavLinkKind::Vault,
        "ladder" => NavLinkKind::Ladder,
        "door" => NavLinkKind::Door,
        "elevator" => NavLinkKind::Elevator,
        "vehicle_entry" => NavLinkKind::VehicleEntry,
        "teleport" => NavLinkKind::Teleport,
        "custom" => NavLinkKind::Custom(0),
        _ => return None,
    })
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
        for (name, c) in &asset.links {
            if link_kind(name).is_none() {
                return Err(NavError::BadAsset(format!(
                    "{}: unknown link kind {name}",
                    asset.name
                )));
            }
            let ok = c.extra_m.is_finite()
                && c.extra_m >= 0.0
                && c.pace.is_finite()
                && c.pace > 0.0
                && c.settle_s.is_finite()
                && c.settle_s >= 0.0;
            if !ok {
                return Err(NavError::BadAsset(format!(
                    "{}: link {name} needs extra_m and settle_s of 0 or more and a pace above 0",
                    asset.name
                )));
            }
        }
        Ok(asset)
    }

    /// The profile's link costs over the `Human` defaults.
    pub fn link_costs(&self) -> LinkCosts {
        let mut costs = LinkCosts::default();
        for (name, c) in &self.links {
            if let Some(kind) = link_kind(name) {
                costs.set(
                    kind,
                    LinkCost {
                        extra_m: c.extra_m,
                        pace: c.pace,
                        settle_s: c.settle_s,
                    },
                );
            }
        }
        costs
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

    /// A filter that allows only the profile's areas, with its link costs.
    pub fn filter(&self) -> QueryFilter {
        let mut f = QueryFilter {
            link_costs: self.link_costs(),
            ..QueryFilter::default()
        };
        if let Some(areas) = &self.areas_allowed {
            f.include = areas
                .iter()
                .filter(|a| usize::from(**a) < AreaId::COUNT)
                .fold(0u64, |m, a| m | (1 << a));
        }
        f
    }
}
