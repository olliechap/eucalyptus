//! The collider step (APIPE-15): a scene's meshes cook to `.mphys` colliders through
//! `euc_physics_cook` when their importer settings ask for one. The importer setting
//! `collision` picks `none` (the default), `hull`, `decompose` or `trimesh`, and `max_hulls`
//! asks a decomposition for fewer parts than the project allows. The project's
//! `physics.cook_*` settings are the defaults and the budgets.

use std::path::Path;
use std::sync::OnceLock;

use euc_asset_db::ImporterMeta;
use euc_physics_cook::{
    cook_convex, cook_fingerprint, cook_trimesh, setting_keys as keys, ConvexMode, CookBudgets,
    DecompositionSettings, MeshInput, ShapeKind, FORMAT_VERSION,
};
use euc_reflect::settings::{SettingValue, Values};

use crate::audio_cook::host_triple;
use crate::ir::MeshIr;
use crate::AssetError;

/// The collider a mesh asks for (the importer setting `collision`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollisionMode {
    #[default]
    None,
    /// One convex hull of every vertex.
    Hull,
    /// V-HACD, then the merge, sliver absorption and vertex limit.
    Decompose,
    /// The triangles as they are, for static level geometry.
    TriMesh,
}

/// One scene's collider settings, from its importer settings. Part of the source's cache key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColliderAssetSettings {
    pub mode: CollisionMode,
    /// The parts a decomposition keeps; `None` keeps the project's `physics.cook_max_hulls`.
    /// More than the project allows fails the cook on the `max_hulls` rule.
    pub max_hulls: Option<u16>,
}

impl ColliderAssetSettings {
    pub fn from_importer(importer: Option<&ImporterMeta>) -> Result<Self, AssetError> {
        let mut out = Self::default();
        let Some(importer) = importer else {
            return Ok(out);
        };
        let bad = |key: &str, value: &SettingValue| {
            AssetError::Format(format!("collider setting {key}: {value:?} is not allowed"))
        };
        for (key, value) in &importer.settings {
            match key.as_str() {
                "collision" => {
                    out.mode = match value.as_str() {
                        Some("none") => CollisionMode::None,
                        Some("hull") => CollisionMode::Hull,
                        Some("decompose") => CollisionMode::Decompose,
                        Some("trimesh") => CollisionMode::TriMesh,
                        _ => return Err(bad(key, value)),
                    }
                }
                "max_hulls" => {
                    out.max_hulls = Some(
                        value
                            .as_f64()
                            .filter(|v| v.fract() == 0.0 && (1.0..=256.0).contains(v))
                            .map(|v| v as u16)
                            .ok_or_else(|| bad(key, value))?,
                    )
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

/// The project's `physics.cook_*` settings (`physics.settings.ron`, "Cooking").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderCookSettings {
    pub max_hulls: u16,
    pub max_hull_vertices: u16,
    pub max_triangles: u32,
    pub min_part_fraction: f32,
    pub max_part_ratio: f32,
    pub vhacd_resolution: u32,
    pub vhacd_concavity: f32,
}

impl Default for ColliderCookSettings {
    fn default() -> Self {
        let budgets = CookBudgets::default();
        let decomposition = DecompositionSettings::default();
        Self {
            max_hulls: budgets.max_hulls,
            max_hull_vertices: budgets.max_hull_vertices,
            max_triangles: budgets.max_triangles,
            min_part_fraction: budgets.min_part_volume_fraction,
            max_part_ratio: budgets.max_part_volume_ratio,
            vhacd_resolution: decomposition.resolution,
            vhacd_concavity: decomposition.concavity,
        }
    }
}

impl ColliderCookSettings {
    /// The project's saved values for the physics module, relative to the project.
    pub const CONFIG_PATH: &'static str = "config/physics.ron";

    /// Each value clamped to its declared range; unset keys keep the defaults.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        let num = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        if let Some(v) = num(keys::MAX_HULLS, 1.0, 256.0) {
            out.max_hulls = v as u16;
        }
        if let Some(v) = num(keys::MAX_HULL_VERTICES, 8.0, 255.0) {
            out.max_hull_vertices = v as u16;
        }
        if let Some(v) = num(keys::MAX_TRIANGLES, 1000.0, 4_000_000.0) {
            out.max_triangles = v as u32;
        }
        if let Some(v) = num(keys::MIN_PART_FRACTION, 0.0, 0.1) {
            out.min_part_fraction = v as f32;
        }
        if let Some(v) = num(keys::MAX_PART_RATIO, 1.0, 1_000_000.0) {
            out.max_part_ratio = v as f32;
        }
        if let Some(v) = num(keys::VHACD_RESOLUTION, 16.0, 256.0) {
            out.vhacd_resolution = v as u32;
        }
        if let Some(v) = num(keys::VHACD_CONCAVITY, 0.0001, 0.1) {
            out.vhacd_concavity = v as f32;
        }
        out
    }

    /// The project's values; unset keys and a missing file keep the defaults.
    pub fn load(project_root: &Path) -> Result<Self, AssetError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| AssetError::Ron(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AssetError::Cook(format!("{}: {e}", path.display()))),
        }
    }

    pub fn budgets(&self) -> CookBudgets {
        CookBudgets {
            max_hulls: self.max_hulls,
            max_hull_vertices: self.max_hull_vertices,
            max_triangles: self.max_triangles,
            min_part_volume_fraction: self.min_part_fraction,
            max_part_volume_ratio: self.max_part_ratio,
            ..CookBudgets::default()
        }
    }

    /// The decomposition an asset gets: the project's detail and concavity, and the asset's
    /// own part count when it gives one.
    pub fn decomposition(&self, asset: &ColliderAssetSettings) -> DecompositionSettings {
        DecompositionSettings {
            max_hulls: asset.max_hulls.unwrap_or(self.max_hulls),
            resolution: self.vhacd_resolution,
            concavity: self.vhacd_concavity,
            ..DecompositionSettings::default()
        }
    }
}

/// Cooks one mesh's collider, or `None` when the asset asks for none. Budget failures are cook
/// errors naming the rule.
pub fn cook_collider(
    mesh: &MeshIr,
    asset: &ColliderAssetSettings,
    project: &ColliderCookSettings,
) -> Result<Option<Vec<u8>>, AssetError> {
    let input = MeshInput {
        positions: &mesh.positions,
        triangles: mesh.indices.as_chunks::<3>().0,
        materials: None,
    };
    let budgets = project.budgets();
    let cooked = match asset.mode {
        CollisionMode::None => return Ok(None),
        CollisionMode::Hull => cook_convex(&input, &ConvexMode::Hull, &budgets),
        CollisionMode::Decompose => cook_convex(
            &input,
            &ConvexMode::Decompose(project.decomposition(asset)),
            &budgets,
        ),
        CollisionMode::TriMesh => cook_trimesh(&input, &budgets),
    };
    cooked
        .map(|c| Some(c.bytes))
        .map_err(|e| AssetError::Cook(format!("collider {}: {e}", mesh.name)))
}

/// What a collider step's output depends on beyond its mesh: the mode and the settings it
/// cooks with in canonical form, the kinds' cook fingerprints and the format version, and for
/// the per-host kinds (hull and decompose) the target triple and this host's maths. Empty
/// when the asset asks for no collider.
pub fn collider_key(asset: &ColliderAssetSettings, project: &ColliderCookSettings) -> String {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let kinds: &[ShapeKind] = match asset.mode {
        CollisionMode::None => return String::new(),
        CollisionMode::Hull => &[ShapeKind::Convex],
        CollisionMode::Decompose => &[ShapeKind::Convex, ShapeKind::Compound],
        CollisionMode::TriMesh => &[ShapeKind::TriMesh],
    };
    let mut key = format!(
        "{:?}; {:?}; {:?}; format {FORMAT_VERSION}",
        asset.mode,
        project.decomposition(asset),
        project.budgets()
    );
    for kind in kinds {
        key.push_str(&format!("; {kind:?} {}", hex(&cook_fingerprint(*kind))));
    }
    if asset.mode != CollisionMode::TriMesh {
        key.push_str(&format!(
            "; {}; math {}",
            host_triple(),
            collider_host_math_hex()
        ));
    }
    key
}

/// `euc_physics_cook::host_math_fingerprint` in hex, computed once per process: the
/// `host_math_collider` of the cook report and `manifest.ron`.
pub fn collider_host_math_hex() -> &'static str {
    static HEX: OnceLock<String> = OnceLock::new();
    HEX.get_or_init(|| {
        euc_physics_cook::host_math_fingerprint()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    })
}
