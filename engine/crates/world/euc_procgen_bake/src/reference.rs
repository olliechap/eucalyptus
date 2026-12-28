//! The P4 reference world (PROC-11): engine test content that runs every P4 open-world feature
//! of procedural generation end to end, from a graph to streamed cell payloads, with golden
//! hashes of every stage.
//!
//! The content lives in `engine/content/world/reference/` and is built into this crate: a
//! graph ([`REFERENCE_GRAPH`], `pg_valley`), a bake of 1 km² of it at 1 m over 8 × 8 leaf
//! cells of the default world grid ([`REFERENCE_BAKE`], `pg_valley_1km`), a small override
//! file ([`REFERENCE_OVERRIDES`]) and the goldens ([`REFERENCE_GOLDEN`]). It names nothing of
//! any game. Nothing baked is checked in; the goldens pin it.
//!
//! [`ReferenceWorld::bake`] runs the bake as PROC-10's cook step, so a caller that keeps its
//! derived-data cache pays for a cold bake once. [`ReferenceWorld::cook`] writes the result
//! into an empty world's terrain sources and cooks it with terrain's own functions: tiles,
//! far tiles, roads, junctions, road data and foliage. [`ReferenceCook::payloads`] are the
//! world partition payloads of every cell. Benches and gates of other modules load this world
//! rather than building their own.

use euc_ddc::StepRunner;
use euc_procgen::{NodeRegistry, ProcGraph};
use euc_terrain::{
    DensityCurve, FoliageCellData, FoliageTier, FoliageType, HeightfieldTile, RoadCellData,
    ScatterRule, SplineKind, Terrain, TerrainLayerId, FOLIAGE_KIND, TERRAIN_HLOD_KIND,
    TERRAIN_KIND, TILE_RESOLUTION,
};
use euc_terrain_cook::{
    cook_road_data, find_junctions, FoliageScatter, Junction, JunctionParams, RoadCurve,
    RoadMeshParams, SourceSet,
};
use euc_world::{CellId, GridDesc};

use crate::{BakeError, BakeResult, BakeSpec, Baker, OverrideSet, TerrainBake, TerrainWrite};

/// The graph's content path, relative to `engine/content/`.
pub const REFERENCE_GRAPH: &str = "world/reference/pg_valley.procgraph.ron";
/// The bake file's content path.
pub const REFERENCE_BAKE: &str = "world/reference/pg_valley_1km.procbake.ron";
/// The override file's content path.
pub const REFERENCE_OVERRIDES: &str = "world/reference/pg_valley_1km.procoverrides.ron";
/// The goldens' content path: [`golden_text`] of the bake and its cook.
pub const REFERENCE_GOLDEN: &str = "world/reference/pg_valley_1km.golden.ron";

/// The node types the graph uses that live in `euc_procgen_nodes_offline`: a caller registers
/// that crate's nodes beside `euc_procgen::nodes` before baking.
pub const OFFLINE_NODE_TYPES: [&str; 4] = [
    "road.highway@3",
    "terrain.erode_hydraulic@1",
    "terrain.erode_thermal@1",
    "terrain.hydrology@1",
];

const GRAPH_TEXT: &str =
    include_str!("../../../../content/world/reference/pg_valley.procgraph.ron");
const BAKE_TEXT: &str =
    include_str!("../../../../content/world/reference/pg_valley_1km.procbake.ron");
const OVERRIDES_TEXT: &str =
    include_str!("../../../../content/world/reference/pg_valley_1km.procoverrides.ron");
const GOLDEN_TEXT: &str =
    include_str!("../../../../content/world/reference/pg_valley_1km.golden.ron");

/// The terrain layer ids the bake writes: the five biome weights, then the road surface and
/// shoulder its highway style paints.
pub const LAYER_MEADOW: TerrainLayerId = TerrainLayerId(1);
pub const LAYER_FOREST: TerrainLayerId = TerrainLayerId(2);
pub const LAYER_ALPINE: TerrainLayerId = TerrainLayerId(3);
pub const LAYER_ROCK: TerrainLayerId = TerrainLayerId(4);
pub const LAYER_WATER: TerrainLayerId = TerrainLayerId(5);
pub const LAYER_ROAD: TerrainLayerId = TerrainLayerId(6);
pub const LAYER_SHOULDER: TerrainLayerId = TerrainLayerId(7);

/// The text of each content file as built into this crate: (content path, text), in the
/// order graph, bake, overrides, goldens.
pub fn reference_files() -> [(&'static str, &'static str); 4] {
    [
        (REFERENCE_GRAPH, GRAPH_TEXT),
        (REFERENCE_BAKE, BAKE_TEXT),
        (REFERENCE_OVERRIDES, OVERRIDES_TEXT),
        (REFERENCE_GOLDEN, GOLDEN_TEXT),
    ]
}

/// The reference world: its graph, bake and overrides, and the terrain-side data its cook
/// needs (the world grid, the foliage types the baked templates name, and terrain's own
/// ground scatter rule).
#[derive(Clone, Debug)]
pub struct ReferenceWorld {
    pub graph: ProcGraph,
    pub spec: BakeSpec,
    pub overrides: OverrideSet,
    /// `GridDesc::default()`: 128 m leaf cells, so the bake's 1 m lattice lands on terrain's
    /// 129-sample tiles.
    pub grid: GridDesc,
    /// `broadleaf`, `conifer` and `boulder` (the templates the graph places) and `shrub`
    /// (terrain's own scatter).
    pub foliage_types: Vec<FoliageType>,
    /// Shrubs on meadow, off steep ground and clear of the highways: TERR-08's scatter beside
    /// the baked placements.
    pub foliage_rules: Vec<ScatterRule>,
}

impl ReferenceWorld {
    /// The world from the content built into this crate.
    pub fn load() -> Result<ReferenceWorld, BakeError> {
        let graph = ProcGraph::from_ron(GRAPH_TEXT)?;
        let spec = BakeSpec::from_ron(BAKE_TEXT)?;
        let overrides = OverrideSet::from_ron(OVERRIDES_TEXT)?;
        if spec.graph != REFERENCE_GRAPH {
            return Err(BakeError::Spec(format!(
                "the reference bake names `{}`, not `{REFERENCE_GRAPH}`",
                spec.graph
            )));
        }
        let terrain = |e: euc_terrain::TerrainError| BakeError::Terrain(e.to_string());
        let mut broadleaf = FoliageType::new(0, "broadleaf", FoliageTier::Persistent, 3.0);
        broadleaf.scale_range = (0.8, 1.3);
        let mut conifer = FoliageType::new(1, "conifer", FoliageTier::Persistent, 3.0);
        conifer.scale_range = (0.8, 1.3);
        let mut boulder = FoliageType::new(2, "boulder", FoliageTier::Persistent, 2.0);
        boulder.scale_range = (0.5, 1.5);
        boulder.align_to_normal = 1.0;
        let mut shrub = FoliageType::new(3, "shrub", FoliageTier::Persistent, 4.0);
        shrub.scale_range = (0.7, 1.2);
        let mut rule = ScatterRule::new(3, 0.02, 0x0073_6872_7562);
        rule.layer_weights = vec![(
            LAYER_MEADOW,
            DensityCurve::rising(0.3, 0.8).map_err(terrain)?,
        )];
        rule.slope_deg = DensityCurve::falling(15.0, 25.0).map_err(terrain)?;
        rule.spline_distance = Some((
            SplineKind::Road,
            DensityCurve::rising(2.0, 6.0).map_err(terrain)?,
        ));
        Ok(ReferenceWorld {
            graph,
            spec,
            overrides,
            grid: GridDesc::default(),
            foliage_types: vec![broadleaf, conifer, boulder, shrub],
            foliage_rules: vec![rule],
        })
    }

    /// Bakes the world on `runner`'s cache and workers. `registry` must hold
    /// `euc_procgen::nodes` and `euc_procgen_nodes_offline` ([`OFFLINE_NODE_TYPES`]).
    pub fn bake(
        &self,
        runner: &StepRunner,
        registry: &NodeRegistry,
    ) -> Result<BakeResult, BakeError> {
        Baker::new(runner, registry).bake(&self.spec, &self.graph, &self.overrides)
    }

    /// The bake written into an empty world (PROC-20, PROC-21) and cooked by terrain: the
    /// ground conformed to the roads, tiles and one far level, junctions and road data, and
    /// foliage from the baked placements and the shrub rule.
    pub fn cook(&self, bake: &BakeResult) -> Result<ReferenceCook, BakeError> {
        let cook = |e: euc_terrain_cook::TerrainCookError| BakeError::Terrain(e.to_string());
        let empty = SourceSet::new(self.grid, vec![]).map_err(cook)?;
        let meta = std::collections::BTreeMap::new();
        let terrain = bake.write_terrain(
            &self.spec,
            &TerrainWrite {
                grid: self.grid,
                tile_resolution: TILE_RESOLUTION,
                sources: &empty,
                meta: &meta,
                foliage_types: &self.foliage_types,
                splines: &[],
                previous: None,
            },
        )?;
        let roads = terrain
            .splines
            .iter()
            .cloned()
            .map(RoadCurve::new)
            .collect::<Result<Vec<_>, _>>()
            .map_err(cook)?;
        let mut sources = terrain.sources.clone();
        sources.apply_roads(&roads);
        let tiles = sources.cook_all().map_err(cook)?;
        let far = sources.cook_far(1).map_err(cook)?;
        let junctions = find_junctions(&roads, &JunctionParams::default());
        let road_data = cook_road_data(&self.grid, &roads, &junctions, &RoadMeshParams::default());
        let mut ground = Terrain::new(self.grid);
        for tile in &tiles {
            ground
                .insert_tile(tile.clone())
                .map_err(|e| BakeError::Terrain(e.to_string()))?;
        }
        let foliage = FoliageScatter::new(
            self.grid,
            self.foliage_types.clone(),
            self.foliage_rules.clone(),
            self.spec.seed,
        )
        .map_err(cook)?
        .with_placements(terrain.foliage.clone())
        .map_err(cook)?
        .with_roads(&roads)
        .cook_all(&ground)
        .map_err(cook)?;
        Ok(ReferenceCook {
            terrain,
            sources,
            tiles,
            far,
            roads,
            junctions,
            road_data,
            foliage,
        })
    }
}

/// What [`ReferenceWorld::cook`] made.
#[derive(Clone, Debug)]
pub struct ReferenceCook {
    /// The terrain write: sources before the roads, the record, placements, roads, reports.
    pub terrain: TerrainBake,
    /// The sources with the ground conformed to the roads, as the tiles were cooked from.
    pub sources: SourceSet,
    /// One cooked tile per leaf cell, ascending by cell.
    pub tiles: Vec<HeightfieldTile>,
    /// Far heightfields one level up.
    pub far: Vec<HeightfieldTile>,
    pub roads: Vec<RoadCurve>,
    pub junctions: Vec<Junction>,
    pub road_data: Vec<RoadCellData>,
    /// Foliage instance lists, ascending by cell; cells with none are left out.
    pub foliage: Vec<FoliageCellData>,
}

impl ReferenceCook {
    /// Every cell payload world partition streams: (cell, payload kind name, bytes), ascending
    /// by cell, then kind name.
    pub fn payloads(&self) -> Vec<(CellId, &'static str, Vec<u8>)> {
        let mut out: Vec<(CellId, &'static str, Vec<u8>)> = Vec::new();
        out.extend(
            self.tiles
                .iter()
                .map(|t| (t.cell(), TERRAIN_KIND, t.encode())),
        );
        out.extend(
            self.far
                .iter()
                .map(|t| (t.cell(), TERRAIN_HLOD_KIND, t.encode())),
        );
        out.extend(
            self.foliage
                .iter()
                .map(|f| (f.cell, FOLIAGE_KIND, f.encode())),
        );
        out.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        out
    }

    /// Every foliage instance, over all cells.
    pub fn foliage_instances(&self) -> usize {
        self.foliage.iter().map(|f| f.instances.len()).sum()
    }
}

/// BLAKE3 over a list of (cell, bytes), each framed by its cell and length.
fn stage_hash<'a>(parts: impl IntoIterator<Item = (CellId, &'a [u8])>) -> String {
    let mut hasher = blake3::Hasher::new();
    for (cell, bytes) in parts {
        hasher.update(&cell.to_bits().to_le_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hasher.finalize().to_hex().to_string()
}

/// The goldens of a bake and its cook, as [`REFERENCE_GOLDEN`] holds them: each baked file's
/// BLAKE3 (the manifest among them), the terrain record's, and one BLAKE3 per cooked stage
/// with its counts. A change needs a person's approval (module spec, "Human review required").
pub fn golden_text(bake: &BakeResult, cook: &ReferenceCook) -> String {
    let mut t = String::new();
    t.push_str(
        "// Golden hashes of the reference world pg_valley_1km (PROC-11). A change needs a\n\
         // person's approval: review what moved, then rewrite this file with\n\
         // `EUC_BLESS=1 cargo test -p euc_procgen_bake --test reference`.\n(\n",
    );
    t.push_str("    files: [\n");
    for file in &bake.files {
        t.push_str(&format!(
            "        (\"{}\", \"{}\"),\n",
            file.path,
            blake3::Hash::from(file.hash).to_hex()
        ));
    }
    t.push_str("    ],\n");
    let record = cook.terrain.record.to_ron();
    t.push_str(&format!(
        "    terrain_record: \"{}\",\n",
        blake3::hash(record.as_bytes()).to_hex()
    ));
    let encoded: Vec<(CellId, Vec<u8>)> =
        cook.tiles.iter().map(|x| (x.cell(), x.encode())).collect();
    t.push_str(&format!(
        "    tiles: (cells: {}, hash: \"{}\"),\n",
        encoded.len(),
        stage_hash(encoded.iter().map(|(c, b)| (*c, b.as_slice())))
    ));
    let encoded: Vec<(CellId, Vec<u8>)> = cook.far.iter().map(|x| (x.cell(), x.encode())).collect();
    t.push_str(&format!(
        "    far: (cells: {}, hash: \"{}\"),\n",
        encoded.len(),
        stage_hash(encoded.iter().map(|(c, b)| (*c, b.as_slice())))
    ));
    let encoded: Vec<(CellId, Vec<u8>)> = cook
        .road_data
        .iter()
        .map(|x| (x.cell, x.encode()))
        .collect();
    t.push_str(&format!(
        "    roads: (splines: {}, junctions: {}, cells: {}, hash: \"{}\"),\n",
        cook.roads.len(),
        cook.junctions.len(),
        encoded.len(),
        stage_hash(encoded.iter().map(|(c, b)| (*c, b.as_slice())))
    ));
    let encoded: Vec<(CellId, Vec<u8>)> =
        cook.foliage.iter().map(|x| (x.cell, x.encode())).collect();
    t.push_str(&format!(
        "    foliage: (cells: {}, instances: {}, hash: \"{}\"),\n",
        encoded.len(),
        cook.foliage_instances(),
        stage_hash(encoded.iter().map(|(c, b)| (*c, b.as_slice())))
    ));
    t.push_str(")\n");
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_content_loads() {
        let world = ReferenceWorld::load().expect("loads");
        assert_eq!(world.spec.name, "pg_valley_1km");
        assert_eq!(world.overrides.bake, world.spec.name);
        world.spec.check().expect("a good bake file");
        for (path, text) in reference_files() {
            assert!(path.starts_with("world/reference/"));
            assert!(!text.is_empty(), "{path}");
        }
    }

    #[test]
    fn the_offline_node_list_is_every_type_the_built_in_nodes_lack() {
        let world = ReferenceWorld::load().expect("loads");
        let mut built_in = NodeRegistry::new();
        euc_procgen::nodes::register(&mut built_in).expect("registers");
        let mut missing: Vec<String> = world
            .graph
            .nodes
            .iter()
            .filter(|n| built_in.get(&n.node_type).is_none())
            .map(|n| n.node_type.to_string())
            .collect();
        missing.sort();
        missing.dedup();
        assert_eq!(missing, OFFLINE_NODE_TYPES);
    }
}
