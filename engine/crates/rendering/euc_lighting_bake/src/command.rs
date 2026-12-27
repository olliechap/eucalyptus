//! The lighting cook command (LGT-22): `eucalyptus-cook light bake` bakes a cooked world's leaf
//! cells through the project's [`Cooker`]: its cache, local and shared, its workers, its
//! double-cook sample and its host tag ([`Cooker::step_runner`]).
//!
//! The world is a directory a cook wrote: `manifest.mwm` and each payload and cooked mesh the
//! manifest names as a file `<asset id, 32 hex digits>.<anything>`. The bake file (RON) gives
//! what a cooked world does not hold yet, the time-of-day keys and each material's bake values;
//! everything else comes from the project's `config/lighting-gi.ron` ([`CellBakeSettings::load`]):
//!
//! ```ron
//! (
//!     keys: [(
//!         sun: Some((direction: (0.0, 0.8, 0.6), illuminance: (100000.0, 100000.0, 100000.0))),
//!         sky_upper: (3000.0, 4000.0, 6000.0),
//!         sky_lower: (500.0, 500.0, 500.0),
//!     )],
//!     // By asset id, hex. The default material (id 0) is a mid grey unless listed.
//!     materials: { "a0001": (albedo: (0.5, 0.4, 0.3)) },  // emission, one_sided optional
//!     lightmaps: true,          // optional
//!     capture_samples: 64,      // optional; 0 bakes no captures
//!     seed: 0,                  // optional
//!     world: "e0c41157",        // the world's asset id, hex; needed for --payloads
//! )
//! ```
//!
//! A key without a sun (a night key) gives `to_sun: Some((x, y, z))`, the direction toward the
//! sun at its time, which names it at run time (LGT-36); a sunlit key may give one too. With
//! `--payloads DIR` the command writes each baked cell's streamed payloads there (LGT-37):
//! `<asset id, 32 hex>.mblc` (the cell's `baked_lighting` index) and `.mblk` (a key's
//! `baked_lighting_key`), and for a cell with baked captures `.mrci` (its `reflection_captures`
//! index) and `.mrcp` (each `reflection_capture` part, LGT-27), for the world cook to list in
//! the manifest.
//!
//! Interiors are baked after the cells (WPART-46): all of them, or with `--cell` those over a
//! listed cell. One with lightmapped meshes gets `interior-<id>.<key>.lightmap` files and its own
//! `.mblc` and `.mblk` payloads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_asset_db::AssetId;
use euc_asset_pipeline::Cooker;
use euc_world::{CellId, PayloadRecord, WorldManifest};
use serde::Deserialize;

use crate::cell::{
    over_footprint, BakeContent, CellBake, CellBakeSettings, CellBaker, InteriorBake, TimeKey,
};
use crate::cell_payloads::{baked_cell_payloads, baked_interior_payloads};
use crate::{BakeMaterial, BakeSun};

/// The manifest's file name in a world directory.
pub const WORLD_MANIFEST_FILE: &str = "manifest.mwm";

type V3 = (f32, f32, f32);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BakeFile {
    keys: Vec<KeyFile>,
    #[serde(default)]
    materials: BTreeMap<String, MaterialFile>,
    #[serde(default = "yes")]
    lightmaps: bool,
    #[serde(default = "capture_samples")]
    capture_samples: u32,
    #[serde(default)]
    seed: u32,
    #[serde(default)]
    world: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    #[serde(default)]
    sun: Option<SunFile>,
    sky_upper: V3,
    sky_lower: V3,
    #[serde(default)]
    to_sun: Option<V3>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SunFile {
    direction: V3,
    illuminance: V3,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MaterialFile {
    albedo: V3,
    #[serde(default)]
    emission: Option<V3>,
    #[serde(default)]
    one_sided: bool,
}

fn yes() -> bool {
    true
}

fn capture_samples() -> u32 {
    CellBakeSettings::new(Vec::new()).capture_samples
}

fn v3(v: V3) -> [f32; 3] {
    [v.0, v.1, v.2]
}

fn hex_id(text: &str) -> Option<AssetId> {
    u128::from_str_radix(text.trim_start_matches("0x"), 16)
        .ok()
        .map(AssetId)
}

/// A world directory and a bake file's materials, as [`BakeContent`].
struct DirContent {
    files: BTreeMap<AssetId, PathBuf>,
    materials: BTreeMap<AssetId, BakeMaterial>,
}

impl DirContent {
    fn read(&self, asset: AssetId) -> Result<Vec<u8>, String> {
        let path = self
            .files
            .get(&asset)
            .ok_or_else(|| format!("no file for asset {:032x}", asset.0))?;
        std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

impl BakeContent for DirContent {
    fn payload(&self, asset: AssetId) -> Result<Vec<u8>, String> {
        self.read(asset)
    }
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.read(mesh)
    }
    fn material(&self, material: AssetId) -> Result<BakeMaterial, String> {
        match self.materials.get(&material) {
            Some(m) => Ok(*m),
            None if material == AssetId::NONE => Ok(BakeMaterial::diffuse([0.5; 3])),
            None => Err("not in the bake file's materials".into()),
        }
    }
}

/// What `light bake` did.
#[derive(Clone, Debug)]
pub struct LightBakeReport {
    pub cells: Vec<CellBake>,
    /// The interiors baked, those with nothing to bake included (WPART-46).
    pub interiors: Vec<InteriorBake>,
}

impl LightBakeReport {
    /// Short lines for a terminal: one a cell, one an interior with a lightmap, then the totals.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.cells.len() + 1);
        let (mut steps, mut hits, mut bad) = (0, 0, 0);
        for cell in &self.cells {
            steps += cell.steps();
            hits += cell.cache_hits();
            bad += cell.mismatches();
            out.push(format!(
                "cell {}: {} probe volumes, {} lightmaps, {} captures; {} of {} steps cached",
                cell.cell,
                cell.probes.len(),
                cell.lightmaps.len(),
                cell.captures.len(),
                cell.cache_hits(),
                cell.steps()
            ));
        }
        let mut rooms = 0;
        for room in self.interiors.iter().filter(|r| r.steps() > 0) {
            rooms += 1;
            steps += room.steps();
            hits += room.cache_hits();
            bad += room.mismatches();
            out.push(format!(
                "interior {}: {} lightmaps; {} of {} steps cached",
                room.interior.0,
                room.lightmaps.len(),
                room.cache_hits(),
                room.steps()
            ));
        }
        let rooms = match rooms {
            0 => String::new(),
            n => format!(", {n} interiors"),
        };
        out.push(format!(
            "light bake: {} cells{rooms}, {steps} steps, {hits} cached, {} baked, {bad} double-cook mismatches",
            self.cells.len(),
            steps - hits
        ));
        out
    }
}

/// Bakes the leaf cells `cells` (every leaf cell when empty) of the world in `world_dir` for the
/// project at `project`, whose content is at `content`, with `bake_file`'s keys and materials.
/// With `out`, writes each result there: `<cell bits, 16 hex>.<key>.probes` (`MPRB`),
/// `.<key>.lightmap` (the cooked lightmap) and `.<n>.capture` (`MRCP`), and for an interior
/// `interior-<id>.<key>.lightmap`. With `payloads`, writes
/// each cell's streamed payloads there (LGT-37): `<asset id, 32 hex>.mblc` and `.mblk`, and its
/// streamed reflection captures (LGT-27): `.mrci` (the index) and `.mrcp` (each part).
pub fn cook_light_bake(
    project: &Path,
    content: &Path,
    world_dir: &Path,
    bake_file: &Path,
    cells: &[CellId],
    out: Option<&Path>,
    payloads: Option<&Path>,
) -> Result<LightBakeReport, String> {
    cook_light_bake_at(
        project,
        content,
        world_dir,
        bake_file,
        cells,
        out,
        payloads,
        BakeQuality::Project,
    )
}

/// A bake's quality preset (LGT-35): how many paths the probes, the lightmap texels and the
/// captures trace. [`BakeQuality::Project`] keeps the project's values and the bake file's,
/// as `eucalyptus-cook light bake` bakes; the others set all three over them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BakeQuality {
    /// The project's `r.gi.bake_rays_per_probe` and the bake file's samples.
    #[default]
    Project,
    /// A quick look: 128 rays a probe, 16 samples a lightmap texel, 8 a capture texel.
    Preview,
    /// The shipping bake's defaults: 1,024 rays a probe, 256 samples a texel, 64 a capture texel.
    Standard,
    /// Less noise for a final bake: 4,096 rays a probe, 1,024 samples a texel, 256 a capture texel.
    High,
}

impl BakeQuality {
    pub const ALL: [BakeQuality; 4] = [
        BakeQuality::Project,
        BakeQuality::Preview,
        BakeQuality::Standard,
        BakeQuality::High,
    ];

    /// The name tools take: `project`, `preview`, `standard` or `high`.
    pub const fn as_str(self) -> &'static str {
        match self {
            BakeQuality::Project => "project",
            BakeQuality::Preview => "preview",
            BakeQuality::Standard => "standard",
            BakeQuality::High => "high",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.as_str() == name)
    }

    /// Rays a probe, samples a lightmap texel and samples a capture texel; `None` for
    /// [`BakeQuality::Project`], which changes nothing.
    pub const fn samples(self) -> Option<(u32, u32, u32)> {
        match self {
            BakeQuality::Project => None,
            BakeQuality::Preview => Some((128, 16, 8)),
            BakeQuality::Standard => Some((1024, 256, 64)),
            BakeQuality::High => Some((4096, 1024, 256)),
        }
    }

    /// Sets `settings`' rays and samples to the preset's. A bake that bakes no captures
    /// (`capture_samples` 0) or no lightmaps keeps baking none.
    pub fn apply(self, settings: &mut CellBakeSettings) {
        let Some((rays, texel, capture)) = self.samples() else {
            return;
        };
        settings.rays_per_probe = rays;
        if let Some(lightmap) = &mut settings.lightmap {
            lightmap.samples_per_texel = texel;
        }
        if settings.capture_samples > 0 {
            settings.capture_samples = capture;
        }
    }
}

/// [`cook_light_bake`] at a quality preset (LGT-35's `light_bake` tool).
#[allow(clippy::too_many_arguments)]
pub fn cook_light_bake_at(
    project: &Path,
    content: &Path,
    world_dir: &Path,
    bake_file: &Path,
    cells: &[CellId],
    out: Option<&Path>,
    payloads: Option<&Path>,
    quality: BakeQuality,
) -> Result<LightBakeReport, String> {
    let text =
        std::fs::read_to_string(bake_file).map_err(|e| format!("{}: {e}", bake_file.display()))?;
    let file: BakeFile =
        euc_reflect::from_ron(&text).map_err(|e| format!("{}: {e}", bake_file.display()))?;
    let keys: Vec<TimeKey> = file
        .keys
        .iter()
        .map(|k| TimeKey {
            sun: k.sun.as_ref().map(|s| BakeSun {
                direction: v3(s.direction),
                illuminance: v3(s.illuminance),
            }),
            sky_upper: v3(k.sky_upper),
            sky_lower: v3(k.sky_lower),
        })
        .collect();
    let mut materials = BTreeMap::new();
    for (id, m) in &file.materials {
        let id = hex_id(id).ok_or_else(|| format!("material {id:?} is not a hex asset id"))?;
        materials.insert(
            id,
            BakeMaterial {
                albedo: v3(m.albedo),
                emission: m.emission.map_or([0.0; 3], v3),
                one_sided: m.one_sided,
            },
        );
    }
    let to_sun: Vec<Option<euc_math::Vec3>> = file
        .keys
        .iter()
        .map(|k| k.to_sun.map(|(x, y, z)| euc_math::Vec3::new(x, y, z)))
        .collect();
    let world_id = match (Some(&file.world).filter(|w| !w.is_empty()), payloads) {
        (Some(w), _) => {
            Some(hex_id(w).ok_or_else(|| format!("world {w:?} is not a hex asset id"))?)
        }
        (None, Some(_)) => {
            return Err("--payloads needs the bake file's `world`, the world's asset id".into())
        }
        (None, None) => None,
    };
    let directions = payloads
        .map(|_| crate::cell_payloads::key_directions(&keys, &to_sun))
        .transpose()
        .map_err(|e| e.to_string())?;
    let mut settings = CellBakeSettings::load(keys, project).map_err(|e| e.to_string())?;
    if !file.lightmaps {
        settings.lightmap = None;
    }
    settings.capture_samples = file.capture_samples;
    settings.seed = file.seed;
    quality.apply(&mut settings);

    // The world: its manifest and every file named by an asset id.
    let manifest_path = world_dir.join(WORLD_MANIFEST_FILE);
    let bytes =
        std::fs::read(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let manifest =
        WorldManifest::open(bytes).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let mut files = BTreeMap::new();
    let entries =
        std::fs::read_dir(world_dir).map_err(|e| format!("{}: {e}", world_dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let stem = name.split('.').next().unwrap_or("");
        if stem.len() != 32 {
            continue;
        }
        if let Some(id) = hex_id(stem)
            && let Some(other) = files.insert(id, path.clone())
        {
            return Err(format!(
                "asset {:032x} has two files: {} and {}",
                id.0,
                other.display(),
                path.display()
            ));
        }
    }
    let content_files = DirContent { files, materials };

    let cooker = Cooker::new(project, content).map_err(|e| e.to_string())?;
    let runner = cooker.step_runner();
    let baker = CellBaker {
        runner: &runner,
        content: &content_files,
    };
    let baked = if cells.is_empty() {
        baker.bake_world(&manifest, &settings)
    } else {
        cells
            .iter()
            .map(|cell| baker.bake_cell(&manifest, *cell, &settings))
            .collect()
    }
    .map_err(|e| e.to_string())?;
    let interiors = manifest
        .interiors()
        .filter(|room| {
            let over = |cell: &CellId| over_footprint(room, cell.bounds(manifest.grid()));
            cells.is_empty() || cells.iter().any(over)
        })
        .map(|room| baker.bake_interior(&manifest, room.id, &settings))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    if let Some(out) = out {
        std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
        let write = |name: String, bytes: &[u8]| {
            let path = out.join(name);
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
        };
        for cell in &baked {
            let bits = cell.cell.to_bits();
            for (k, probes) in cell.probes.iter().enumerate() {
                write(format!("{bits:016x}.{k}.probes"), &probes.bytes)?;
            }
            for (k, lightmap) in cell.lightmaps.iter().enumerate() {
                write(format!("{bits:016x}.{k}.lightmap"), &lightmap.bytes)?;
            }
            for (n, capture) in cell.captures.iter().enumerate() {
                write(format!("{bits:016x}.{n}.capture"), &capture.bytes)?;
            }
        }
        for room in &interiors {
            for (k, lightmap) in room.lightmaps.iter().enumerate() {
                let name = format!("interior-{}.{k}.lightmap", room.interior.0);
                write(name, &lightmap.bytes)?;
            }
        }
    }
    if let (Some(dir), Some(world), Some(directions)) = (payloads, world_id, &directions) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let write = |record: &PayloadRecord, bytes: &[u8]| {
            let kind = |name: &str| record.kind == euc_world::payload_kind_hash(name);
            let ext = if kind(euc_lighting::BAKED_LIGHTING_NAME) {
                "mblc"
            } else if kind(euc_lighting::REFLECTION_CAPTURES_NAME) {
                "mrci"
            } else if kind(euc_lighting::REFLECTION_CAPTURE_NAME) {
                "mrcp"
            } else {
                "mblk"
            };
            let path = dir.join(format!("{:032x}.{ext}", record.asset.0));
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
        };
        for cell in &baked {
            let payloads = baked_cell_payloads(world, cell, directions);
            for p in payloads.map_err(|e| e.to_string())? {
                write(&p.record, &p.bytes)?;
            }
        }
        for room in &interiors {
            let payloads = baked_interior_payloads(world, room, directions);
            for p in payloads.map_err(|e| e.to_string())? {
                write(&p.record, &p.bytes)?;
            }
        }
    }
    Ok(LightBakeReport {
        cells: baked,
        interiors,
    })
}

/// Reads `L/X/Y/S` (level, x, y, slab) as a cell.
pub fn parse_cell(text: &str) -> Option<CellId> {
    let parts: Vec<&str> = text.split('/').collect();
    let [l, x, y, s] = parts.as_slice() else {
        return None;
    };
    CellId::new(
        l.parse().ok()?,
        x.parse().ok()?,
        y.parse().ok()?,
        s.parse().ok()?,
    )
}
