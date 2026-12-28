//! The terrain cook command (TERR-43): `eucalyptus-cook terrain shelter` cooks the shelter mask of
//! every terrain cell of a world, and of every data layer that changes one, through the project's
//! cook cache, and lists them in the world's manifest as `shelter` payloads.
//!
//! It takes the world file of `eucalyptus-cook world hlod`, whose static meshes are the roofs, and a
//! terrain file, whose paths are content paths:
//!
//! ```ron
//! (
//!     tiles: "terrain/town",                  // the folder of the saved source tiles
//!     placed: Some("terrain/town.mted"),      // optional: splines, placements, erased zones
//!     seed: 7,                                // the rules' world seed
//!     types: [(id: 0, name: "oak", min_spacing_m: 5.0, scale_range: (0.8, 1.3))],
//!     rules: [(
//!         of: "oak", density_per_m2: 0.01, seed: 1,
//!         layer_weights: [(1, [(0.2, 0.0), (0.6, 1.0)])],
//!         slope_deg: [(20.0, 1.0), (35.0, 0.0)],
//!         spline_distance: Some((Road, [(2.0, 0.0), (6.0, 1.0)])),
//!     )],
//!     canopies: [(of: "oak", radius_m: 4.0, underside_m: 3.0, cover: 0.7)],
//!     states: [(layer: 3, hides: [12, 40])],  // the base objects a data layer takes away
//! )
//! ```
//!
//! `types` is the world's whole foliage table, in any order. A type's `id` is its place in it, which
//! placements and saves name it by ([`FoliageType::id`]), so it is never left out: a new type takes
//! the next number, and one taken out of the world keeps its entry. `tier`, `align_to_normal`, `scale_range`, `altitude_m` and `noise` are optional too.
//! `placed` is an edit log of [`TerrainDocument::placed_edits`](crate::TerrainDocument::placed_edits).
//! Without the parts that are optional the command runs and says what it did without: no crowns
//! shelter anything, and no road's camber sheds water.
//!
//! Run it after `world hlod --out`, with the same folder: it reads the manifest there, refuses one
//! that is not of this world file as it is now, and writes it again with the masks in it. `world
//! hlod` writes a manifest without them, so run this again after it.
//!
//! An object of a data layer stands only in that layer's mask, `shelters: false` leaves one out of
//! every mask, and objects in interiors are left out: the building around them is an object outside.
//!
//! Where the states of two or more layers touch one cell, the command cooks it once more with all of
//! them on, and warns when the running world would make another mask of theirs
//! ([`TerrainCooker::with_shelter_check`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use euc_asset_db::{write_atomic, AssetId};
use euc_asset_pipeline::Cooker;
use euc_terrain::{
    foliage_table, DensityCurve, FoliageTier, FoliageType, ScatterNoise, ScatterRule, SplineKind,
    TerrainLayerId,
};
use euc_weather::SHELTER_KIND;
use euc_world::{
    payload_kind_hash, CellId, DataLayerId, PayloadRecord, WorldManifest, STATIC_MESHES_KIND,
};
use euc_world_cook::{manifest_name, placed_world, ManifestBuilder, PlacedWorld};
use serde::Deserialize;

use crate::source_files::check_content_dir;
use crate::{
    decode_edits, FoliageInputs, ShelterCanopy, ShelterConflict, ShelterInputs, ShelterMesh,
    ShelterState, SourceDir, TerrainCooker, TerrainPlaced,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TerrainFile {
    tiles: String,
    #[serde(default)]
    placed: Option<String>,
    #[serde(default)]
    seed: u64,
    #[serde(default)]
    types: Vec<TypeFile>,
    #[serde(default)]
    rules: Vec<RuleFile>,
    #[serde(default)]
    canopies: Vec<CanopyFile>,
    #[serde(default)]
    states: Vec<StateFile>,
}

#[derive(Clone, Copy, Default, Deserialize)]
enum TierFile {
    #[default]
    Persistent,
    GroundCover,
}

/// What the cook reads of a foliage type; how one is drawn and collides is the game's.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TypeFile {
    /// Required, and refused by name when it is missing: were it the type's place in the list, a
    /// type written in between would renumber the rest.
    #[serde(default, deserialize_with = "written")]
    id: Option<u16>,
    name: String,
    #[serde(default)]
    tier: TierFile,
    min_spacing_m: f32,
    #[serde(default = "unit_range")]
    scale_range: (f32, f32),
    #[serde(default)]
    align_to_normal: f32,
}

/// A field that is written plain, `id: 3`, and is `None` only when it is left out.
fn written<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    u16::deserialize(d).map(Some)
}

impl TypeFile {
    fn id(&self) -> Result<u16, String> {
        self.id.ok_or_else(|| {
            format!(
                "foliage type {:?} has no `id`: its number for the life of the world, from 0 up",
                self.name
            )
        })
    }
}

fn unit_range() -> (f32, f32) {
    (1.0, 1.0)
}

type CurveFile = Vec<(f32, f32)>;

#[derive(Clone, Copy, Deserialize)]
enum SplineFile {
    Road,
    River,
    Path,
    Rail,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoiseFile {
    seed: u64,
    scale_m: f32,
    #[serde(default)]
    curve: CurveFile,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    /// The foliage type's name.
    of: String,
    density_per_m2: f32,
    seed: u64,
    #[serde(default)]
    layer_weights: Vec<(u16, CurveFile)>,
    #[serde(default)]
    slope_deg: CurveFile,
    #[serde(default)]
    altitude_m: CurveFile,
    #[serde(default)]
    spline_distance: Option<(SplineFile, CurveFile)>,
    #[serde(default)]
    noise: Option<NoiseFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CanopyFile {
    /// The foliage type's name.
    of: String,
    radius_m: f32,
    underside_m: f32,
    cover: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateFile {
    layer: u32,
    #[serde(default)]
    hides: Vec<u64>,
}

fn curve(points: &CurveFile) -> Result<DensityCurve, String> {
    DensityCurve::new(points.iter().map(|(x, y)| [*x, *y]).collect()).map_err(|e| e.to_string())
}

impl RuleFile {
    fn rule(&self, type_index: u16) -> Result<ScatterRule, String> {
        let mut rule = ScatterRule::new(type_index, self.density_per_m2, self.seed);
        for (layer, weights) in &self.layer_weights {
            rule.layer_weights
                .push((TerrainLayerId(*layer), curve(weights)?));
        }
        rule.slope_deg = curve(&self.slope_deg)?;
        rule.altitude_m = curve(&self.altitude_m)?;
        if let Some((kind, distance)) = &self.spline_distance {
            let kind = match kind {
                SplineFile::Road => SplineKind::Road,
                SplineFile::River => SplineKind::River,
                SplineFile::Path => SplineKind::Path,
                SplineFile::Rail => SplineKind::Rail,
            };
            rule.spline_distance = Some((kind, curve(distance)?));
        }
        if let Some(noise) = &self.noise {
            rule.noise = Some(ScatterNoise {
                seed: noise.seed,
                scale_m: noise.scale_m,
                curve: curve(&noise.curve)?,
            });
        }
        Ok(rule)
    }
}

impl TerrainFile {
    /// The id of the foliage type `name`; `what` names it in the error.
    fn type_index(&self, what: &str, name: &str) -> Result<u16, String> {
        let mut found = self.types.iter().filter(|of| of.name == name);
        match (found.next(), found.next()) {
            (Some(of), None) => of.id(),
            (None, _) => Err(format!("a {what} is of {name:?}, which is no foliage type")),
            (Some(_), Some(_)) => Err(format!(
                "a {what} is of {name:?}, which two foliage types are called"
            )),
        }
    }

    fn canopies(&self) -> Result<Vec<ShelterCanopy>, String> {
        self.canopies
            .iter()
            .map(|canopy| {
                Ok(ShelterCanopy {
                    type_index: self.type_index("canopy", &canopy.of)?,
                    radius_m: canopy.radius_m,
                    underside_m: canopy.underside_m,
                    cover: canopy.cover,
                })
            })
            .collect()
    }

    /// The foliage of the file and of what is `placed`; `None` when it has no types.
    fn foliage(&self, placed: &TerrainPlaced) -> Result<Option<FoliageInputs>, String> {
        if self.types.is_empty() {
            if !placed.placements.is_empty() || !self.rules.is_empty() {
                return Err("it has placements or rules and no foliage `types`".into());
            }
            return Ok(None);
        }
        let types = self
            .types
            .iter()
            .map(|of| {
                let tier = match of.tier {
                    TierFile::Persistent => FoliageTier::Persistent,
                    TierFile::GroundCover => FoliageTier::GroundCover,
                };
                Ok(FoliageType {
                    scale_range: of.scale_range,
                    align_to_normal: of.align_to_normal,
                    ..FoliageType::new(of.id()?, &of.name, tier, of.min_spacing_m)
                })
            })
            .collect::<Result<_, String>>()?;
        let types = foliage_table(types).map_err(|e| e.to_string())?;
        let rules = self
            .rules
            .iter()
            .map(|rule| {
                rule.rule(self.type_index("rule", &rule.of)?)
                    .map_err(|e| format!("a rule of {:?}: {e}", rule.of))
            })
            .collect::<Result<_, String>>()?;
        Ok(Some(FoliageInputs {
            types,
            rules,
            seed: self.seed,
            placements: placed.placements.clone(),
            exclusions: placed.exclusions.clone(),
        }))
    }
}

/// What `terrain shelter` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerrainShelterReport {
    pub world: AssetId,
    /// The masks written: the cells' own, and the data layers'.
    pub masks: usize,
    pub layer_masks: usize,
    /// The static meshes that shelter, base content and layers' together.
    pub meshes: usize,
    /// Cook steps answered from the cache, cooked again and checked by the double-cook sample:
    /// tiles and foliage lists the masks read as well as the masks.
    pub cached: u32,
    pub rebuilt: usize,
    pub verified: u32,
    /// The parts of the terrain file that it did without.
    pub without: Vec<&'static str>,
    /// The masks of the manifest before that no longer are, whose files were removed.
    pub removed: usize,
    /// The cells where layers' masks do not add up.
    pub conflicts: Vec<ShelterConflict>,
}

impl TerrainShelterReport {
    /// Short lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "world {:x} shelter: {} cell masks, {} layer masks, {} meshes; cache {} hits / {} \
             rebuilt, {} verified",
            self.world.0,
            self.masks,
            self.layer_masks,
            self.meshes,
            self.cached,
            self.rebuilt,
            self.verified,
        )];
        if !self.without.is_empty() {
            out.push(format!(
                "the terrain file has no {}",
                self.without.join(", ")
            ));
        }
        if self.removed > 0 {
            out.push(format!("removed {} masks that no longer are", self.removed));
        }
        out
    }

    /// A line for each cell where the masks of active layers do not add up.
    pub fn warnings(&self) -> Vec<String> {
        self.conflicts
            .iter()
            .map(|conflict| {
                let layers: Vec<String> = conflict.layers.iter().map(|l| l.0.to_string()).collect();
                format!(
                    "warning: cell {}: if data layers {} can be active together, {} of its texels \
                     are not as wet or dry as with all of them cooked at once; give the state they \
                     make together a layer of its own",
                    conflict.cell,
                    layers.join(", "),
                    conflict.texels
                )
            })
            .collect()
    }
}

/// The asset id of a cell's `shelter` payload: the sub-asset `shelter/<cell>` of `world` for base
/// content and `shelter/<cell>/layer/<id>` for a data layer.
pub fn shelter_asset_id(world: AssetId, cell: CellId, layer: Option<DataLayerId>) -> AssetId {
    let name = match layer {
        None => format!("shelter/{cell}"),
        Some(layer) => format!("shelter/{cell}/layer/{}", layer.0),
    };
    AssetId::derive(world, &name)
}

fn mask_name(asset: AssetId) -> String {
    format!("{:032x}.{SHELTER_KIND}", asset.0)
}

/// Cooks the shelter masks of the world `world_file` describes, on the terrain `terrain_file`
/// describes, for the project at `project`, whose content is at `content`. Writes each as
/// `<asset>.shelter` in `out` and lists them in the manifest there, which `eucalyptus-cook world
/// hlod --out` of the same world file wrote.
pub fn cook_terrain_shelter(
    project: &Path,
    content: &Path,
    world_file: &Path,
    terrain_file: &Path,
    out: &Path,
) -> Result<TerrainShelterReport, String> {
    let in_file = |e: String| format!("{}: {e}", terrain_file.display());
    let text = std::fs::read_to_string(terrain_file).map_err(|e| in_file(e.to_string()))?;
    let file: TerrainFile = ron::from_str(&text).map_err(|e| in_file(e.to_string()))?;
    let canopies = file.canopies().map_err(in_file)?;
    let placed = match &file.placed {
        None => TerrainPlaced::default(),
        Some(path) => {
            let log = content.join(path);
            check_content_dir(content, &log).map_err(|e| in_file(e.to_string()))?;
            std::fs::read(&log)
                .map_err(|e| e.to_string())
                .and_then(|bytes| decode_edits(&bytes).map_err(|e| e.to_string()))
                .and_then(|edits| TerrainPlaced::replay(edits).map_err(|e| e.to_string()))
                .map_err(|e| format!("{}: {e}", log.display()))?
        }
    };
    let foliage = file.foliage(&placed).map_err(in_file)?;
    let tiles = content.join(&file.tiles);
    check_content_dir(content, &tiles).map_err(|e| in_file(e.to_string()))?;

    let cooker = Cooker::new(project, content).map_err(|e| e.to_string())?;
    let world = placed_world(&cooker, project, content, world_file)?;
    let states = states(&file, &world).map_err(in_file)?;
    let manifest_path = out.join(manifest_name(world.world));
    let old = read_manifest(&manifest_path, out, &world)?;

    let shelters = world.meshes.iter().filter(|mesh| mesh.shelters);
    let inputs = ShelterInputs::of_world(
        &canopies,
        &states,
        shelters.clone().map(|mesh| {
            let shelter = ShelterMesh {
                id: mesh.guid,
                positions: mesh.positions.clone(),
                indices: mesh.indices.clone(),
            };
            (mesh.layer, shelter)
        }),
    );
    let sources = SourceDir::open(&tiles, world.grid).map_err(|e| e.to_string())?;
    let runner = cooker.step_runner();
    let priorities = world.layers.iter().map(|l| (l.id, l.priority)).collect();
    let cook = TerrainCooker::new(&sources, &placed.splines, foliage.as_ref(), &runner)
        .and_then(|cook| cook.with_shelter(&inputs))
        .and_then(|cook| {
            cook.with_shelter_check(priorities)
                .with_workers(cooker.settings().workers())
                .cook(None)
        })
        .map_err(|e| e.to_string())?;

    let mut builder = ManifestBuilder::from_manifest(&old);
    let gone = builder.take_payloads(payload_kind_hash(SHELTER_KIND));
    let base = cook.shelter.iter().map(|(cell, mask)| (*cell, None, mask));
    let layered = cook
        .shelter_layers
        .iter()
        .map(|(layer, cell, mask)| (*cell, Some(*layer), mask));
    let mut masks: BTreeMap<AssetId, &Vec<u8>> = BTreeMap::new();
    for (cell, layer, mask) in base.chain(layered) {
        let asset = shelter_asset_id(world.world, cell, layer);
        let bytes = mask.len() as u32;
        let record = PayloadRecord {
            kind: payload_kind_hash(SHELTER_KIND),
            layer,
            asset,
            level: 0,
            stored_bytes: bytes,
            raw_bytes: bytes,
        };
        builder.add_payload(cell, record);
        masks.insert(asset, mask);
    }
    let manifest = builder.finish().map_err(|e| e.to_string())?;
    // The masks first: a manifest never lists one that is not there.
    for (asset, mask) in &masks {
        write_atomic(&out.join(mask_name(*asset)), mask).map_err(|e| e.to_string())?;
    }
    write_atomic(&manifest_path, &manifest).map_err(|e| e.to_string())?;
    let gone: BTreeSet<AssetId> = gone.iter().map(|(_, payload)| payload.asset).collect();
    let mut removed = 0;
    for asset in gone.iter().filter(|asset| !masks.contains_key(asset)) {
        match std::fs::remove_file(out.join(mask_name(*asset))) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", mask_name(*asset))),
        }
    }

    let absent = [
        (placed.splines.is_empty(), "splines"),
        (foliage.is_none(), "foliage types"),
        (canopies.is_empty(), "canopies"),
        (states.is_empty(), "layer states"),
    ];
    Ok(TerrainShelterReport {
        world: world.world,
        masks: cook.shelter.len(),
        layer_masks: cook.shelter_layers.len(),
        meshes: shelters.count(),
        cached: cook.cached,
        rebuilt: cook.rebuilt.len(),
        verified: cook.verified,
        without: absent
            .into_iter()
            .filter_map(|(absent, what)| absent.then_some(what))
            .collect(),
        removed,
        conflicts: cook.shelter_conflicts,
    })
}

/// The layer states of the file, each checked against the world: a state takes away base objects
/// outside interiors. One that shelters nothing is taken away for nothing.
fn states(file: &TerrainFile, world: &PlacedWorld) -> Result<Vec<ShelterState>, String> {
    let meshes: BTreeMap<u64, _> = world.meshes.iter().map(|mesh| (mesh.guid, mesh)).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(file.states.len());
    for state in &file.states {
        let layer = DataLayerId(state.layer);
        let name = state.layer;
        if !world.layers.iter().any(|l| l.id == layer) {
            return Err(format!(
                "a state is of data layer {name}, which the world has not"
            ));
        }
        if !seen.insert(layer) {
            return Err(format!("two states for data layer {name}"));
        }
        let mut hides = BTreeSet::new();
        for guid in &state.hides {
            let no =
                |why| format!("the state of data layer {name} hides object {guid}, which {why}");
            if world.inside.contains(guid) {
                return Err(no("is in an interior and shelters nothing outside"));
            }
            let mesh = meshes.get(guid).ok_or_else(|| no("the world has not"))?;
            if mesh.layer.is_some() {
                return Err(no("belongs to a data layer and not to the base content"));
            }
            if mesh.shelters {
                hides.insert(*guid);
            }
        }
        out.push(ShelterState { layer, hides });
    }
    Ok(out)
}

/// The manifest at `path`, refused unless `world hlod` wrote it for `world` as it is now.
fn read_manifest(path: &Path, out: &Path, world: &PlacedWorld) -> Result<WorldManifest, String> {
    let stale = |why: &str| {
        format!(
            "{}: {why}; run `eucalyptus-cook world hlod --out` with this world file and folder first",
            path.display()
        )
    };
    let bytes = std::fs::read(path).map_err(|e| stale(&e.to_string()))?;
    let manifest = WorldManifest::open(bytes).map_err(|e| stale(&e.to_string()))?;
    if *manifest.grid() != world.grid {
        return Err(stale("its grid is not the world file's"));
    }
    let mut layers = world.layers.clone();
    layers.sort_by_key(|layer| layer.id);
    layers.dedup();
    if !manifest.layers().eq(layers) {
        return Err(stale("its data layers are not the world file's"));
    }
    let listed = |mut builder: ManifestBuilder| {
        let mut payloads = builder.take_payloads(STATIC_MESHES_KIND);
        payloads.sort_unstable();
        payloads
    };
    let mut now = ManifestBuilder::new(world.grid);
    world.statics.add_to_manifest(&mut now);
    let same = |name: String, bytes: &[u8]| std::fs::read(out.join(name)).is_ok_and(|b| b == bytes);
    // Their ids and lengths stay when an object moves, so the files are read too.
    if listed(ManifestBuilder::from_manifest(&manifest)) != listed(now)
        || !world
            .statics
            .payloads
            .iter()
            .all(|p| same(format!("{:032x}.static_meshes", p.asset.0), &p.bytes))
    {
        return Err(stale("its static meshes are not the world file's"));
    }
    Ok(manifest)
}
