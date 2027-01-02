//! Lightmap UVs laid out by a mesh's own cook (LGT-71).
//!
//! A source whose `.meta` sets `lightmap_uvs` gets a second UV set on each of its static meshes:
//! geometry's chart layout ([`euc_geometry_build::charts`]), which no two triangles share. It is
//! made from the imported mesh, before its vertices are welded and sorted, by one function that the
//! cook and a loose content folder both call, so a mesh drawn from either has the same UV at every
//! corner. The cooked mesh says which size they were laid out for
//! ([`MeshIr::lightmap_resolution`]), and the light bake reads it.

use std::borrow::Cow;

use euc_asset_db::ImporterMeta;
use euc_geometry_build::charts::{layout_charts, ChartSettings};
use euc_reflect::settings::SettingValue;

use crate::{AssetError, MeshIr};

/// The importer setting's name in a source's `.meta`.
pub const LIGHTMAP_UVS_SETTING: &str = "lightmap_uvs";
/// Part of a scene's cache key where its source asks for lightmap UVs: bump it whenever the same
/// mesh and setting would give another layout.
pub const LIGHTMAP_UVS_VERSION: u32 = 1;
/// The density `lightmap_uvs: true` lays out for, in texels a metre.
pub const DEFAULT_LIGHTMAP_TEXELS_PER_M: f32 = 4.0;

/// Texels kept clear round a chart, and the largest layout, as the light bake's own layouts have
/// them (`LightmapSettings::uv_settings`).
const PADDING: u32 = 2;
const MAX_RESOLUTION: u32 = 1024;

/// A source's importer setting `lightmap_uvs`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightmapUvSettings {
    /// Texels a metre the layout is made for, in the mesh's own metres; `None` lays out none.
    pub texels_per_m: Option<f32>,
}

impl LightmapUvSettings {
    /// Reads `lightmap_uvs`: `false` or absent lays out none, `true` is
    /// [`DEFAULT_LIGHTMAP_TEXELS_PER_M`], a number from 0.25 to 64 is the density. Anything else
    /// is an error naming the key.
    pub fn from_importer(importer: Option<&ImporterMeta>) -> Result<Self, AssetError> {
        let value = importer.and_then(|i| i.settings.get(LIGHTMAP_UVS_SETTING));
        let texels_per_m = match value {
            None | Some(SettingValue::Bool(false)) => None,
            Some(SettingValue::Bool(true)) => Some(DEFAULT_LIGHTMAP_TEXELS_PER_M),
            Some(value) => Some(
                value
                    .as_f64()
                    .filter(|v| (0.25..=64.0).contains(v))
                    .ok_or_else(|| {
                        AssetError::Format(format!(
                            "mesh setting {LIGHTMAP_UVS_SETTING}: {value:?} is not true, false or \
                             a density from 0.25 to 64 texels a metre"
                        ))
                    })? as f32,
            ),
        };
        Ok(Self { texels_per_m })
    }
}

/// `mesh` with lightmap UVs in its second UV set, its vertices split where two charts meet. As it
/// is when none are asked for, when it has a second set already, and when it has joints or morph
/// targets, which do not stand still. A mesh that cannot be laid out is an error that names it and
/// the setting.
pub fn with_lightmap_uvs<'a>(
    mesh: &'a MeshIr,
    settings: &LightmapUvSettings,
) -> Result<Cow<'a, MeshIr>, AssetError> {
    let Some(texels_per_m) = settings.texels_per_m else {
        return Ok(Cow::Borrowed(mesh));
    };
    if !mesh.uv1.is_empty() || mesh.is_skinned() || !mesh.morph_targets.is_empty() {
        return Ok(Cow::Borrowed(mesh));
    }
    let settings = ChartSettings {
        texels_per_m,
        padding: PADDING,
        max_resolution: MAX_RESOLUTION,
    };
    let layout = layout_charts(&mesh.positions, &mesh.indices, &settings).map_err(|e| {
        AssetError::Mesh(format!(
            "{}: no lightmap UVs could be laid out for `{LIGHTMAP_UVS_SETTING}`: {e}",
            mesh.name
        ))
    })?;
    mesh.split_for_uv1(
        &layout.remap,
        &layout.indices,
        &layout.uvs,
        layout.resolution,
    )
    .map(Cow::Owned)
}

#[cfg(test)]
#[path = "lightmap_uvs_tests.rs"]
mod tests;
