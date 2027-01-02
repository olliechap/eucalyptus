//! The lighting cook command (LGT-22): `eucalyptus-cook light bake` bakes a cooked world's leaf
//! cells through the project's [`Cooker`]: its cache, local and shared, its workers, its
//! double-cook sample and its host tag ([`Cooker::step_runner`]).
//!
//! The world is a folder `eucalyptus-cook world hlod --out` wrote (LGT-66): `<world>.manifest`,
//! whose name gives the world's asset id, and each payload and cooked mesh the manifest names as
//! a file `<asset id, 32 hex digits>.<anything>`. Its static lamps, its reflection captures and
//! each material's one colour (`<material>.bake_material`) are there too (LGT-68). The bake file
//! (RON) gives the time-of-day keys, and in `materials` a colour set by hand, which goes before the
//! folder's; everything else comes from the project's `config/lighting-gi.ron` ([`CellBakeSettings::load`]):
//!
//! ```ron
//! (
//!     keys: [(
//!         sun: Some((direction: (0.0, 0.8, 0.6), illuminance: (100000.0, 100000.0, 100000.0))),
//!         sky_upper: (3000.0, 4000.0, 6000.0),
//!         sky_lower: (500.0, 500.0, 500.0),
//!     )],
//!     // Optional, by asset id, hex. The default material (id 0) is a mid grey unless listed.
//!     materials: { "a0001": (albedo: (0.5, 0.4, 0.3)) },  // emission, one_sided optional
//!     lightmaps: true,          // optional
//!     capture_samples: 64,      // optional; 0 bakes no captures
//!     seed: 0,                  // optional
//!     world: "e0c41157",        // optional: which world, hex, of a folder that holds several
//! )
//! ```
//!
//! A key without a sun (a night key) gives `to_sun: Some((x, y, z))`, the direction toward the
//! sun at its time, which names it at run time (LGT-36); a sunlit key may give one too. With
//! `--payloads DIR` the command writes each baked cell's streamed payloads there (LGT-37):
//! `<asset id, 32 hex>.mblc` (the cell's `baked_lighting` index) and `.mblk` (a key's
//! `baked_lighting_key`), and for a cell with baked captures `.mrci` (its `reflection_captures`
//! index) and `.mrcp` (each `reflection_capture` part, LGT-27), and lists them nowhere.
//!
//! `--list` writes the same payloads into the world's folder and lists them in its manifest, so
//! the running world streams them. The payloads are written first and the manifest last, each
//! whole or not at all; then the files of baked lighting that is listed no more are removed.
//! With `--cell` only the baked cells' and interiors' payloads are replaced. A new `world hlod`
//! leaves the baked lighting out of its manifest, and `terrain shelter` keeps it, so the order is
//! `world hlod`, `terrain shelter`, `light bake --list`.
//!
//! Interiors are baked after the cells (WPART-46): all of them, or with `--cell` those over a
//! listed cell. One with lightmapped meshes gets `interior-<id>.<key>.lightmap` files and its own
//! `.mblc` and `.mblk` payloads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_asset_db::{write_atomic, AssetId};
use euc_asset_pipeline::Cooker;
use euc_world::{
    payload_kind_hash, CellId, InteriorId, PayloadRecord, WorldManifest, STATIC_MESHES_KIND,
};
use euc_world_cook::{manifest_name, ManifestBuilder, BAKE_MATERIAL_EXTENSION};
use serde::Deserialize;

use crate::cell::{
    over_footprint, BakeContent, CellBake, CellBakeSettings, CellBaker, InteriorBake, TimeKey,
};
use crate::cell_payloads::{
    baked_cell_payloads, baked_interior_payloads, CellPayload, InteriorPayload,
};
use crate::lightmap::LightmapCook;
use crate::{BakeMaterial, BakeSun, STATIC_LIGHTING_KIND};

/// The manifest's name before LGT-66, which is no longer read.
const OLD_MANIFEST_FILE: &str = "manifest.mwm";

/// How to mend a folder that lacks what its manifest names.
const COOK_AGAIN: &str = "run `eucalyptus-cook world hlod --out` with this folder again";

/// Each payload kind a bake makes, and its files' extension.
const PAYLOAD_KINDS: [(&str, &str); 4] = [
    (euc_lighting::BAKED_LIGHTING_NAME, "mblc"),
    (euc_lighting::BAKED_LIGHTING_KEY_NAME, "mblk"),
    (euc_lighting::REFLECTION_CAPTURES_NAME, "mrci"),
    (euc_lighting::REFLECTION_CAPTURE_NAME, "mrcp"),
];

/// The file name of a baked lighting payload.
fn payload_name(record: &PayloadRecord) -> Result<String, String> {
    PAYLOAD_KINDS
        .iter()
        .find(|(name, _)| payload_kind_hash(name) == record.kind)
        .map(|(_, extension)| format!("{:032x}.{extension}", record.asset.0))
        .ok_or_else(|| format!("payload {:032x} is not baked lighting", record.asset.0))
}

/// Where a bake's streamed payloads go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BakePayloads<'a> {
    /// Nowhere.
    #[default]
    None,
    /// To this folder, listed in no manifest (`--payloads`).
    Folder(&'a Path),
    /// To the world's own folder, listed in its manifest (`--list`).
    World,
}

/// What `--list` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListedPayloads {
    /// Baked lighting payloads written and listed by this run.
    pub listed: usize,
    /// Files of payloads that are listed no more, removed.
    pub removed: usize,
}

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

impl MaterialFile {
    fn material(&self) -> BakeMaterial {
        BakeMaterial {
            albedo: v3(self.albedo),
            emission: self.emission.map_or([0.0; 3], v3),
            one_sided: self.one_sided,
        }
    }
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
            .ok_or_else(|| format!("no file for asset {:032x}; {COOK_AGAIN}", asset.0))?;
        std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

impl DirContent {
    /// The colour the world cook gave a material (LGT-68).
    fn cooked_material(&self, material: AssetId) -> Result<BakeMaterial, String> {
        let path = self
            .files
            .get(&material)
            .filter(|path| {
                path.extension()
                    .is_some_and(|e| e == BAKE_MATERIAL_EXTENSION)
            })
            .ok_or(
                "not in the bake file's materials, and the world's folder has no colour for it",
            )?;
        let shown = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| shown(&e))?;
        let file: MaterialFile = euc_reflect::from_ron(&text).map_err(|e| shown(&e))?;
        Ok(file.material())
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
            None => self.cooked_material(material),
        }
    }
}

/// What `light bake` did.
#[derive(Clone, Debug)]
pub struct LightBakeReport {
    pub cells: Vec<CellBake>,
    /// The interiors baked, those with nothing to bake included (WPART-46).
    pub interiors: Vec<InteriorBake>,
    /// With `--list`, what it listed and removed (LGT-66).
    pub listed: Option<ListedPayloads>,
}

/// What a cell's or a room's lightmap holds and what its bake warned of, once whatever its time
/// keys: every key's atlas has the same rects.
fn lightmap_lines(lightmaps: &[LightmapCook]) -> Vec<String> {
    let Some(map) = lightmaps.first().map(|l| &l.lightmap) else {
        return Vec::new();
    };
    let texels: u64 = map
        .rects
        .iter()
        .map(|[_, _, side]| u64::from(*side) * u64::from(*side))
        .sum();
    let mut out = vec![format!(
        "  lightmap: {} objects, {texels} texels, atlas {} x {}",
        map.rects.len(),
        map.width,
        map.height
    )];
    // Each key's warnings once: the same rects give the same ones.
    let mut told = BTreeSet::new();
    for warning in lightmaps.iter().flat_map(|l| &l.warnings) {
        if told.insert(warning) {
            out.push(format!("  lightmap: {warning}"));
        }
    }
    out
}

impl LightBakeReport {
    /// Whether there were objects to light and none of them has lightmap UVs (LGT-71).
    fn without_lightmap_uvs(&self) -> bool {
        let receivers = self
            .cells
            .iter()
            .map(|c| c.receiver_instances.len())
            .chain(self.interiors.iter().map(|r| r.receiver_instances.len()))
            .sum::<usize>();
        let casters = self
            .cells
            .iter()
            .map(|c| c.caster_instances.len())
            .chain(self.interiors.iter().map(|r| r.caster_instances.len()))
            .sum::<usize>();
        receivers == 0 && casters > 0
    }

    /// Short lines for a terminal: one a cell, one an interior that baked anything, one for what was
    /// listed, then the totals.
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
            out.extend(lightmap_lines(&cell.lightmaps));
        }
        let mut rooms = 0;
        for room in self.interiors.iter().filter(|r| r.steps() > 0) {
            rooms += 1;
            steps += room.steps();
            hits += room.cache_hits();
            bad += room.mismatches();
            out.push(format!(
                "interior {}: {} probe volumes, {} lightmaps; {} of {} steps cached",
                room.interior.0,
                room.probes.len(),
                room.lightmaps.len(),
                room.cache_hits(),
                room.steps()
            ));
            out.extend(lightmap_lines(&room.lightmaps));
        }
        if self.without_lightmap_uvs() {
            out.push(
                "no object baked has lightmap UVs, so there is no lightmap: a mesh gets them with \
                 `lightmap_uvs: true` among its source's importer settings, then cook again"
                    .into(),
            );
        }
        if let Some(ListedPayloads { listed, removed }) = self.listed {
            out.push(format!(
                "listed {listed} payloads in the world's manifest, removed {removed} files"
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
/// `interior-<id>.<key>.probes` and `.lightmap`. `payloads` says where each cell's and interior's streamed
/// payloads go (LGT-37): `<asset id, 32 hex>.mblc` and `.mblk`, and streamed reflection captures
/// (LGT-27): `.mrci` (the index) and `.mrcp` (each part). A bake that fails before it writes its
/// payloads changes nothing in `world_dir`; one that fails while it writes them is repaired by
/// running it again.
pub fn cook_light_bake(
    project: &Path,
    content: &Path,
    world_dir: &Path,
    bake_file: &Path,
    cells: &[CellId],
    out: Option<&Path>,
    payloads: BakePayloads<'_>,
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
    payloads: BakePayloads<'_>,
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
        materials.insert(id, m.material());
    }
    let to_sun: Vec<Option<euc_math::Vec3>> = file
        .keys
        .iter()
        .map(|k| k.to_sun.map(|(x, y, z)| euc_math::Vec3::new(x, y, z)))
        .collect();
    let named = Some(&file.world).filter(|w| !w.is_empty());
    let named = named
        .map(|w| hex_id(w).ok_or_else(|| format!("world {w:?} is not a hex asset id")))
        .transpose()?;
    let directions = (payloads != BakePayloads::None)
        .then(|| crate::cell_payloads::key_directions(&keys, &to_sun))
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
    let (world, manifest_path) = find_world(world_dir, named)?;
    let bytes =
        std::fs::read(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let manifest = WorldManifest::open(bytes.as_slice())
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let files = files_by_id(world_dir)?;
    check_folder(&manifest, &files)?;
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
            for (k, probes) in room.probes.iter().enumerate() {
                let name = format!("interior-{}.{k}.probes", room.interior.0);
                write(name, &probes.bytes)?;
            }
            for (k, lightmap) in room.lightmaps.iter().enumerate() {
                let name = format!("interior-{}.{k}.lightmap", room.interior.0);
                write(name, &lightmap.bytes)?;
            }
        }
    }
    let mut listed = None;
    if let Some(directions) = &directions {
        let mut made = MadePayloads::default();
        for cell in &baked {
            made.cells.insert(cell.cell);
            let payloads = baked_cell_payloads(world, cell, directions);
            made.of_cells.extend(payloads.map_err(|e| e.to_string())?);
        }
        for room in &interiors {
            made.interiors.insert(room.interior);
            let payloads = baked_interior_payloads(world, room, directions);
            made.of_interiors
                .extend(payloads.map_err(|e| e.to_string())?);
        }
        match payloads {
            BakePayloads::None => {}
            BakePayloads::Folder(dir) => made.write(dir)?,
            BakePayloads::World => listed = Some(made.list(world_dir, &manifest_path, &bytes)?),
        }
    }
    Ok(LightBakeReport {
        cells: baked,
        interiors,
        listed,
    })
}

/// The manifest in `dir` and its world's id: `named`'s, or the only one there.
fn find_world(dir: &Path, named: Option<AssetId>) -> Result<(AssetId, PathBuf), String> {
    let mut worlds = BTreeMap::new();
    let mut old = false;
    for name in names(dir)? {
        old |= name == OLD_MANIFEST_FILE;
        if let Some(id) = name.strip_suffix(".manifest").and_then(file_id) {
            worlds.insert(id, name);
        }
    }
    let shown = dir.display();
    let list = || worlds.values().cloned().collect::<Vec<_>>().join(", ");
    match (named, worlds.len()) {
        (_, 0) => {
            let rename = if old {
                format!(
                    "; `{OLD_MANIFEST_FILE}` is no longer read: rename it `<world id>.manifest`"
                )
            } else {
                String::new()
            };
            Err(format!(
                "no world manifest in {shown}: `eucalyptus-cook world hlod --out` writes \
                 `<world>.manifest`{rename}"
            ))
        }
        (Some(world), _) => match worlds.get(&world) {
            Some(name) => Ok((world, dir.join(name))),
            None => Err(format!(
                "no {} in {shown}, which the bake file's `world` names; it holds {}",
                manifest_name(world),
                list()
            )),
        },
        (None, 1) => {
            let (world, name) = worlds.pop_first().expect("one world");
            Ok((world, dir.join(name)))
        }
        (None, _) => Err(format!(
            "{shown} holds {} world manifests: {}; the bake file's `world` picks one",
            worlds.len(),
            list()
        )),
    }
}

/// The names of the files in `dir`, in order.
fn names(dir: &Path) -> Result<Vec<String>, String> {
    let shown = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(shown)? {
        if let Ok(name) = entry.map_err(shown)?.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// 32 hex digits, as a cook writes an asset's id in a file name.
fn file_id(digits: &str) -> Option<AssetId> {
    let hex = digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    hex.then(|| hex_id(digits)).flatten()
}

/// Every file of `dir` named by an asset id, but for the manifests and what a stopped
/// [`write_atomic`] left.
fn files_by_id(dir: &Path) -> Result<BTreeMap<AssetId, PathBuf>, String> {
    let mut files: BTreeMap<AssetId, PathBuf> = BTreeMap::new();
    for name in names(dir)? {
        let mut parts = name.split('.');
        let Some(id) = parts.next().and_then(file_id) else {
            continue;
        };
        let extension = parts.next_back().unwrap_or("");
        let unfinished = extension.strip_prefix("tmp").and_then(file_id).is_some();
        if extension == "manifest" || unfinished {
            continue;
        }
        let path = dir.join(&name);
        if let Some(other) = files.insert(id, path.clone()) {
            return Err(format!(
                "asset {:032x} has two files: {} and {}",
                id.0,
                other.display(),
                path.display()
            ));
        }
    }
    Ok(files)
}

/// Refuses a folder that lacks a payload the bake reads, or has another length of it than the
/// manifest says.
fn check_folder<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>,
    files: &BTreeMap<AssetId, PathBuf>,
) -> Result<(), String> {
    let check = |place: String, payload: PayloadRecord| {
        if payload.layer.is_some()
            || ![STATIC_MESHES_KIND, STATIC_LIGHTING_KIND].contains(&payload.kind)
        {
            return Ok(());
        }
        let Some(path) = files.get(&payload.asset) else {
            return Err(format!(
                "{place}: no file for its payload {:032x}; {COOK_AGAIN}",
                payload.asset.0
            ));
        };
        let length = std::fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        if length != u64::from(payload.stored_bytes) {
            return Err(format!(
                "{place}: {} has {length} bytes and the manifest says {}; {COOK_AGAIN}",
                path.display(),
                payload.stored_bytes
            ));
        }
        Ok(())
    };
    for cell in manifest.cells() {
        for payload in manifest.payloads(&cell) {
            check(format!("cell {}", cell.id), payload)?;
        }
    }
    for room in manifest.interiors() {
        for payload in manifest.interior_payloads(&room) {
            check(format!("interior {}", room.id.0), payload)?;
        }
    }
    Ok(())
}

/// The streamed payloads of one run, and what it baked, those without a payload included.
#[derive(Default)]
struct MadePayloads {
    cells: BTreeSet<CellId>,
    interiors: BTreeSet<InteriorId>,
    of_cells: Vec<CellPayload>,
    of_interiors: Vec<InteriorPayload>,
}

impl MadePayloads {
    fn files(&self) -> impl Iterator<Item = (&PayloadRecord, &Vec<u8>)> {
        let cells = self.of_cells.iter().map(|p| (&p.record, &p.bytes));
        cells.chain(self.of_interiors.iter().map(|p| (&p.record, &p.bytes)))
    }

    /// Writes each payload to `dir`, whole or not at all.
    fn write(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (record, bytes) in self.files() {
            write_atomic(&dir.join(payload_name(record)?), bytes).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Writes the payloads to the world's folder `dir` and lists them in its manifest at `path`,
    /// in place of what the same cells and interiors had. `read` is the manifest the bake read:
    /// another one there now is a newer cook's, and nothing is written over it.
    fn list(&self, dir: &Path, path: &Path, read: &[u8]) -> Result<ListedPayloads, String> {
        let in_file = |e: String| format!("{}: {e}", path.display());
        if std::fs::read(path).map_err(|e| in_file(e.to_string()))? != read {
            return Err(in_file(
                "the world was cooked again while this bake ran: run it again".into(),
            ));
        }
        let manifest = WorldManifest::open(read).map_err(|e| in_file(e.to_string()))?;
        let mut builder = ManifestBuilder::from_manifest(&manifest);
        let mut gone = Vec::new();
        for (kind, _) in PAYLOAD_KINDS {
            let kind = payload_kind_hash(kind);
            for (cell, record) in builder.take_payloads(kind) {
                if self.cells.contains(&cell) {
                    gone.push(record);
                } else {
                    builder.add_payload(cell, record);
                }
            }
            for (interior, record) in builder.take_interior_payloads(kind) {
                if self.interiors.contains(&interior) {
                    gone.push(record);
                } else {
                    builder.add_interior_payload(interior, record);
                }
            }
        }
        for payload in &self.of_cells {
            builder.add_payload(payload.cell, payload.record);
        }
        for payload in &self.of_interiors {
            builder.add_interior_payload(payload.interior, payload.record);
        }
        let bytes = builder.finish().map_err(|e| in_file(e.to_string()))?;

        // The payloads first: a manifest never lists one that is not there.
        self.write(dir)?;
        write_atomic(path, &bytes).map_err(|e| e.to_string())?;

        let listed: BTreeSet<AssetId> = self.files().map(|(record, _)| record.asset).collect();
        let mut removed = 0;
        for record in gone.iter().filter(|r| !listed.contains(&r.asset)) {
            let old = dir.join(payload_name(record)?);
            match std::fs::remove_file(&old) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", old.display())),
            }
        }
        Ok(ListedPayloads {
            listed: listed.len(),
            removed,
        })
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: &str, asset: u128, bytes: u32) -> PayloadRecord {
        PayloadRecord {
            kind: payload_kind_hash(kind),
            layer: None,
            asset: AssetId(asset),
            level: 0,
            stored_bytes: bytes,
            raw_bytes: bytes,
        }
    }

    /// A new index for `cell`, as asset 9.
    fn made(cell: CellId) -> MadePayloads {
        MadePayloads {
            cells: BTreeSet::from([cell]),
            of_cells: vec![CellPayload {
                cell,
                record: record(euc_lighting::BAKED_LIGHTING_NAME, 9, 3),
                bytes: vec![1, 2, 3],
            }],
            ..MadePayloads::default()
        }
    }

    /// Each lighting kind, captures' too, is taken out and loses its file.
    #[test]
    fn every_kind_that_is_listed_no_more_loses_its_file() {
        let dir = std::env::temp_dir().join(format!("euc-light-kinds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(manifest_name(AssetId(7)));
        let grid = euc_world::GridDesc::new(16.0, 2, 4, 64.0).unwrap();
        let cell = CellId::new(0, 8, 8, 0).unwrap();
        let mut builder = ManifestBuilder::new(grid);
        for (i, (kind, extension)) in PAYLOAD_KINDS.iter().enumerate() {
            let asset = 0x20 + i as u128;
            builder.add_payload(cell, record(kind, asset, 1));
            std::fs::write(dir.join(format!("{asset:032x}.{extension}")), b"x").unwrap();
        }
        let read = builder.finish().unwrap();
        std::fs::write(&path, &read).unwrap();
        assert_eq!(names(&dir).unwrap().len(), 5);

        let listed = made(cell).list(&dir, &path, &read).unwrap();
        assert_eq!((listed.listed, listed.removed), (1, 4));
        assert_eq!(
            names(&dir).unwrap(),
            [manifest_name(AssetId(7)), format!("{:032x}.mblc", 9)]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A bake can take hours: a manifest that is not the one it read is a newer cook's.
    #[test]
    fn a_world_cooked_again_meanwhile_is_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("euc-light-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let world = AssetId(7);
        let path = dir.join(manifest_name(world));
        let grid = euc_world::GridDesc::new(16.0, 2, 4, 64.0).unwrap();
        let cell = CellId::new(0, 8, 8, 0).unwrap();
        let mut builder = ManifestBuilder::new(grid);
        builder.include_height(cell, 0.0, 1.0);
        let read = builder.finish().unwrap();
        builder.include_height(cell, 0.0, 2.0);
        let newer = builder.finish().unwrap();
        std::fs::write(&path, &newer).unwrap();

        let made = made(cell);
        let err = made.list(&dir, &path, &read).unwrap_err();
        assert!(err.contains("cooked again while this bake ran"), "{err}");
        assert_eq!(names(&dir).unwrap(), [manifest_name(world)]);
        assert_eq!(std::fs::read(&path).unwrap(), newer);

        // Control: the manifest it read takes the payload.
        let listed = made.list(&dir, &path, &newer).unwrap();
        assert_eq!((listed.listed, listed.removed), (1, 0));
        assert_eq!(names(&dir).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
