//! Distance fields and surface cards for every static mesh the asset cook makes (LGT-30).
//!
//! [`MeshGiProcessor`] is a [`MeshProcessor`]: a tool registers it with
//! `Cooker::add_mesh_processor`, and the scene cook then writes, beside each static mesh, its
//! distance field (`sdf/<mesh>`, [`MESH_SDF_TYPE`], LGT-08's step) and its surface cards
//! (`cards/<mesh>`, [`MESH_CARDS_TYPE`], LGT-29's step), through the cook's step runner so an
//! unchanged mesh is a cache hit even when its scene recooks.
//!
//! Which meshes: a mesh with joints or morph targets is not static and gets neither. A scene's
//! importer setting `gi_mesh` is `auto` (the default), `off` (none for any of its meshes) or
//! `two_sided` (unsigned fields and cards on both faces); `gi_voxels_per_m` sets its field
//! density. The project's `r.gi.mesh_*` settings (`config/lighting-gi.ron`) turn the cook off
//! and set the densities.

use std::path::Path;

use euc_asset_db::ImporterMeta;
use euc_asset_pipeline::{
    decode_cooked_mesh, MeshProcessor, MeshProcessorCtx, MeshProcessorInput, MeshProcessorOutput,
};
use euc_lighting::mesh_cards::MESH_CARDS_TYPE;
use euc_lighting::mesh_sdf::MESH_SDF_TYPE;
use euc_reflect::settings::{SettingValue, Values};

use crate::{
    bake_mesh_sdf, place_surface_cards, BakeError, MeshSdfBaker, MeshSdfSettings, SurfaceCardBaker,
    SurfaceCardSettings, MAX_MESH_SDF_RESOLUTION, MESH_SDF_STEP, MESH_SDF_STEP_VERSION,
    SURFACE_CARD_STEP, SURFACE_CARD_STEP_VERSION,
};

/// The processor's name in reports and errors.
pub const MESH_GI_PROCESSOR: &str = "lighting.mesh_gi";
/// Changes when what the processor writes for the same mesh and settings changes.
pub const MESH_GI_PROCESSOR_VERSION: u32 = 1;
/// The sub-asset kinds: a mesh's field is `sdf/<mesh>`, its cards `cards/<mesh>`.
pub const SDF_KIND: &str = "sdf";
pub const CARDS_KIND: &str = "cards";

/// The project settings the processor reads, by key.
pub mod keys {
    pub const MESH_COOK: &str = "r.gi.mesh_cook";
    pub const SDF_VOXELS_PER_M: &str = "r.gi.mesh_sdf_voxels_per_m";
    pub const SDF_MAX_RESOLUTION: &str = "r.gi.mesh_sdf_max_resolution";
    pub const CARD_TEXELS_PER_M: &str = "r.gi.mesh_card_texels_per_m";
}

/// The importer settings the processor reads from a scene's `.meta`.
pub mod importer_keys {
    /// `auto`, `off` or `two_sided`.
    pub const MODE: &str = "gi_mesh";
    /// The field's samples a metre, for this scene's meshes.
    pub const VOXELS_PER_M: &str = "gi_voxels_per_m";
}

/// The densities a project and an asset may set, as `lighting-gi.settings.ron` declares them.
const VOXELS_PER_M: (f64, f64) = (1.0, 64.0);
const MAX_RESOLUTION: (f64, f64) = (8.0, MAX_MESH_SDF_RESOLUTION as f64);
const TEXELS_PER_M: (f64, f64) = (1.0, 256.0);

/// The project's `r.gi.mesh_*` settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshGiSettings {
    /// `r.gi.mesh_cook`: off, no mesh gets a field or cards.
    pub enabled: bool,
    /// `r.gi.mesh_sdf_voxels_per_m`: field samples a metre along a mesh's longest side.
    pub sdf_voxels_per_m: f32,
    /// `r.gi.mesh_sdf_max_resolution`: most field cells along a mesh's longest side.
    pub sdf_max_resolution: u32,
    /// `r.gi.mesh_card_texels_per_m`: card texels a metre.
    pub card_texels_per_m: f32,
}

impl Default for MeshGiSettings {
    fn default() -> Self {
        let sdf = MeshSdfSettings::default();
        Self {
            enabled: true,
            sdf_voxels_per_m: sdf.voxels_per_m,
            sdf_max_resolution: sdf.max_resolution,
            card_texels_per_m: SurfaceCardSettings::default().texels_per_m,
        }
    }
}

impl MeshGiSettings {
    /// The project's saved values for the lighting module, relative to the project.
    pub const CONFIG_PATH: &'static str = "config/lighting-gi.ron";

    /// Each value clamped to its declared range; unset keys keep the defaults.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        let num = |key: &str, (min, max): (f64, f64)| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        if let Some(on) = values.get(keys::MESH_COOK).and_then(SettingValue::as_bool) {
            out.enabled = on;
        }
        if let Some(v) = num(keys::SDF_VOXELS_PER_M, VOXELS_PER_M) {
            out.sdf_voxels_per_m = v as f32;
        }
        if let Some(v) = num(keys::SDF_MAX_RESOLUTION, MAX_RESOLUTION) {
            out.sdf_max_resolution = v as u32;
        }
        if let Some(v) = num(keys::CARD_TEXELS_PER_M, TEXELS_PER_M) {
            out.card_texels_per_m = v as f32;
        }
        out
    }

    /// The project's values; unset keys and a missing file keep the defaults.
    pub fn load(project_root: &Path) -> Result<Self, BakeError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| BakeError::BadSettings(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(BakeError::BadSettings(format!("{}: {e}", path.display()))),
        }
    }
}

/// What a scene asks of its meshes (the importer setting `gi_mesh`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshGiMode {
    /// Static meshes get a signed field and one-sided cards.
    #[default]
    Auto,
    /// None of the scene's meshes gets a field or cards.
    Off,
    /// Unsigned fields and cards on both faces: foliage, cloth, single walls.
    TwoSided,
}

/// One scene's settings, from its importer settings. Part of the scene's cache key, as every
/// importer setting is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshGiAssetSettings {
    pub mode: MeshGiMode,
    /// The field's samples a metre for this scene; `None` keeps the project's.
    pub voxels_per_m: Option<f32>,
}

impl MeshGiAssetSettings {
    pub fn from_importer(importer: &ImporterMeta) -> Result<Self, BakeError> {
        let mut out = Self::default();
        let bad = |key: &str, value: &SettingValue| {
            BakeError::BadSettings(format!("importer setting {key}: {value:?} is not allowed"))
        };
        if let Some(value) = importer.settings.get(importer_keys::MODE) {
            out.mode = match value.as_str() {
                Some("auto") => MeshGiMode::Auto,
                Some("off") => MeshGiMode::Off,
                Some("two_sided") => MeshGiMode::TwoSided,
                _ => return Err(bad(importer_keys::MODE, value)),
            };
        }
        if let Some(value) = importer.settings.get(importer_keys::VOXELS_PER_M) {
            let (min, max) = VOXELS_PER_M;
            out.voxels_per_m = Some(
                value
                    .as_f64()
                    .filter(|v| (min..=max).contains(v))
                    .map(|v| v as f32)
                    .ok_or_else(|| bad(importer_keys::VOXELS_PER_M, value))?,
            );
        }
        Ok(out)
    }
}

/// Writes a distance field and surface cards beside every static mesh of a cook.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshGiProcessor {
    settings: MeshGiSettings,
}

impl MeshGiProcessor {
    pub fn new(settings: MeshGiSettings) -> Self {
        Self { settings }
    }

    /// The processor with the project's saved `r.gi.mesh_*` values.
    pub fn load(project_root: &Path) -> Result<Self, BakeError> {
        MeshGiSettings::load(project_root).map(Self::new)
    }

    pub fn settings(&self) -> &MeshGiSettings {
        &self.settings
    }

    /// The field settings a scene's meshes get: the step's defaults, the project's density and
    /// cap, the scene's density and sides.
    pub fn sdf_settings(&self, asset: &MeshGiAssetSettings) -> MeshSdfSettings {
        let defaults = MeshSdfSettings::default();
        MeshSdfSettings {
            voxels_per_m: asset.voxels_per_m.unwrap_or(self.settings.sdf_voxels_per_m),
            max_resolution: self.settings.sdf_max_resolution,
            min_resolution: defaults
                .min_resolution
                .min(self.settings.sdf_max_resolution),
            two_sided: asset.mode == MeshGiMode::TwoSided,
            ..defaults
        }
    }

    /// The card settings a scene's meshes get: the step's defaults, the project's density, the
    /// scene's sides.
    pub fn card_settings(&self, asset: &MeshGiAssetSettings) -> SurfaceCardSettings {
        SurfaceCardSettings {
            texels_per_m: self.settings.card_texels_per_m,
            two_sided: asset.mode == MeshGiMode::TwoSided,
            ..SurfaceCardSettings::default()
        }
    }
}

/// True when some triangle of the mesh has area: the bakers refuse a mesh with none.
fn has_area(positions: &[[f32; 3]], indices: &[u32]) -> bool {
    indices.as_chunks::<3>().0.iter().any(|t| {
        let p = |i: u32| positions.get(i as usize).copied().unwrap_or_default();
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        n[0] * n[0] + n[1] * n[1] + n[2] * n[2] > 0.0
    })
}

impl MeshProcessor for MeshGiProcessor {
    fn name(&self) -> &str {
        MESH_GI_PROCESSOR
    }

    fn key(&self) -> Vec<u8> {
        let s = &self.settings;
        let mut key = format!(
            "{MESH_GI_PROCESSOR_VERSION};{MESH_SDF_STEP}@{MESH_SDF_STEP_VERSION};\
             {SURFACE_CARD_STEP}@{SURFACE_CARD_STEP_VERSION};{}",
            s.enabled
        )
        .into_bytes();
        if s.enabled {
            // Every input of both steps that does not come from the mesh or the scene.
            let asset = MeshGiAssetSettings::default();
            key.extend(self.sdf_settings(&asset).encode());
            key.extend(self.card_settings(&asset).encode());
        }
        key
    }

    fn process(
        &self,
        ctx: &MeshProcessorCtx<'_>,
        input: &MeshProcessorInput<'_>,
    ) -> Result<Vec<MeshProcessorOutput>, String> {
        if !self.settings.enabled || input.mesh.is_skinned() || !input.mesh.morph_targets.is_empty()
        {
            return Ok(Vec::new());
        }
        let asset =
            MeshGiAssetSettings::from_importer(input.importer).map_err(|e| e.to_string())?;
        if asset.mode == MeshGiMode::Off {
            return Ok(Vec::new());
        }
        // The bakers read the cooked mesh's positions and triangles, so this does too.
        let mesh = decode_cooked_mesh(input.cooked).map_err(|e| e.to_string())?;
        if !has_area(&mesh.positions, &mesh.indices) {
            ctx.warn("no triangle has area: no distance field or cards");
            return Ok(Vec::new());
        }
        let sdf_settings = self.sdf_settings(&asset);
        let card_settings = self.card_settings(&asset);
        let (sdf, cards) = if ctx.fresh() {
            // The double cook's passes read and write no cache entry: the bakers in this
            // thread, which are the steps bit for bit.
            let sdf = bake_mesh_sdf(&mesh.positions, &mesh.indices, &sdf_settings)
                .map_err(|e| e.to_string())?;
            let cards = place_surface_cards(&mesh.positions, &mesh.indices, &card_settings)
                .map_err(|e| e.to_string())?;
            (sdf, cards)
        } else {
            let runner = ctx.runner();
            let sdf = MeshSdfBaker { runner }
                .bake(input.cooked, &sdf_settings)
                .map_err(|e| e.to_string())?
                .sdf;
            let cards = SurfaceCardBaker { runner }
                .bake(input.cooked, &card_settings)
                .map_err(|e| e.to_string())?
                .cards;
            (sdf, cards)
        };
        if sdf.brick_count() == 0 {
            ctx.warn("no brick of the field is within the band of the surface");
        }
        if cards.sdf_fallback {
            ctx.warn(format!(
                "cards see {:.0}% of the surface, under {:.0}%: its hits are lit from the field",
                cards.coverage * 100.0,
                card_settings.min_coverage * 100.0
            ));
        }
        Ok(vec![
            MeshProcessorOutput {
                kind: SDF_KIND,
                type_id: MESH_SDF_TYPE,
                bytes: sdf.to_bytes(),
            },
            MeshProcessorOutput {
                kind: CARDS_KIND,
                type_id: MESH_CARDS_TYPE,
                bytes: cards.to_bytes(),
            },
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_is_any_triangle_with_some() {
        let p = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        assert!(!has_area(&p, &[]));
        assert!(!has_area(&p, &[0, 1, 2, 0, 0, 3]));
        assert!(has_area(&p, &[0, 1, 2, 0, 1, 3]));
    }
}
