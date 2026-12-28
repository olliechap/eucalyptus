//! `forest_dense`, the module's worst-case foliage test world (terrain spec, "Test terrains"):
//! rolling forested hills from fixed seeds, three ground layers and a road, five persistent
//! foliage types and a ground-cover grass, about 8,000 persistent instances per 128 m cell
//! (the spec's dense forest cell). At 16 × 16 cells it is the spec's 4 km² and about 2M
//! instances, the scene of the "visible persistent foliage instances" budget (TERR-18).
//!
//! It is a fixture of the engine's own tests and benches, generated from numbers, not content:
//! the types have names and spacings but no meshes.

use euc_math::{DVec3, Noise, Vec2, WorldPos};
use euc_terrain::{
    CollisionClass, DensityCurve, FoliageCellData, FoliagePlacement, FoliageTier, FoliageType,
    HeightfieldTile, RoadProfile, ScatterNoise, ScatterRule, ShadowMode, SplineKind, SplinePoint,
    SplineRoad, Terrain, TerrainLayer, TerrainLayerId,
};
use euc_world::{CellId, GridDesc};

use crate::{
    FoliageInputs, FoliageScatter, RoadCurve, ScatterExclusion, SourceLayer, SourceSet, SourceTile,
    TerrainCookError, TerrainDocument,
};

/// The world seed of `forest_dense`.
pub const FOREST_SEED: u64 = 0xF0E5_7D5E_0000_0001;

/// The cells of the spec's 4 km² `forest_dense`: 16 × 16 leaf cells of 128 m.
pub const FOREST_DENSE_CELLS_PER_SIDE: u32 = 16;

/// The forest's layers.
pub const FOREST_FLOOR: TerrainLayerId = TerrainLayerId(0);
pub const FOREST_ROCK: TerrainLayerId = TerrainLayerId(1);
pub const FOREST_MEADOW: TerrainLayerId = TerrainLayerId(2);
pub const FOREST_ROAD: TerrainLayerId = TerrainLayerId(3);

/// The forest's foliage types, by index in `ForestDense::types`. `GRASS` is ground cover,
/// which the cook leaves to the GPU (TERR-09).
pub const CONIFER: u16 = 0;
pub const BROADLEAF: u16 = 1;
pub const BUSH: u16 = 2;
pub const FERN: u16 = 3;
pub const ROCK: u16 = 4;
pub const GRASS: u16 = 5;

/// The forest's cooked ground and its foliage inputs.
#[derive(Clone, Debug)]
pub struct ForestDense {
    pub grid: GridDesc,
    /// The leaf cells, ascending.
    pub cells: Vec<CellId>,
    pub layers: Vec<TerrainLayer>,
    /// One cooked tile a cell, the road conformed and painted in.
    pub tiles: Vec<HeightfieldTile>,
    pub roads: Vec<RoadCurve>,
    /// The foliage cook: types, rules, a clearing and a few hand placements.
    pub scatter: FoliageScatter,
}

impl ForestDense {
    /// A `Terrain` holding every tile and the layer table.
    pub fn terrain(&self) -> Terrain {
        let mut terrain = Terrain::new(self.grid);
        terrain
            .set_layers(self.layers.clone())
            .expect("the forest's layers are valid");
        for tile in &self.tiles {
            terrain
                .insert_tile(tile.clone())
                .expect("the forest's tiles fit its grid");
        }
        terrain
    }

    /// Every cell's instance list.
    pub fn cook_foliage(&self) -> Result<Vec<FoliageCellData>, TerrainCookError> {
        self.scatter.cook_all(&self.terrain())
    }

    /// The world X and Z of the forest's near corner.
    pub fn origin(&self) -> [f64; 2] {
        let b = self.cells[0].bounds(&self.grid);
        [b.min.0.x, b.min.0.z]
    }

    /// The forest's side in metres.
    pub fn side_m(&self) -> f64 {
        let n = (self.cells.len() as f64).sqrt();
        n * self.grid.leaf_size_m
    }
}

/// The forest's ground height at world `(x, z)`: three octaves of gradient noise from a fixed
/// seed, 30 to 110 m.
fn ground(noise: &Noise, x: f64, z: f64) -> f64 {
    let octave = |scale: f64, amp: f64, shift: f32| {
        let p = Vec2::new((x / scale) as f32 + shift, (z / scale) as f32 - shift);
        amp * f64::from(noise.perlin2(p))
    };
    70.0 + octave(420.0, 30.0, 0.0) + octave(110.0, 8.0, 17.3) + octave(31.0, 2.0, -5.1)
}

/// `forest_dense` over `cells_per_side` × `cells_per_side` leaf cells of the default grid,
/// from the world origin towards +X and +Z. 16 is the spec's 4 km².
pub fn forest_dense(cells_per_side: u32) -> ForestDense {
    let document = forest_document(cells_per_side);
    let grid = *document.grid();
    ForestDense {
        grid,
        cells: document.sources().cells().collect(),
        layers: document.layers().to_vec(),
        tiles: document.cook_all_tiles().expect("the forest cooks"),
        roads: document.road_curves().expect("the forest's road is valid"),
        scatter: document
            .foliage_scatter()
            .expect("the forest's foliage is valid")
            .expect("the forest has foliage"),
    }
}

/// `forest_dense` as an editable [`TerrainDocument`]: its sources before the road, its layers,
/// its road and its foliage inputs. [`forest_dense`] is this document cooked.
pub fn forest_document(cells_per_side: u32) -> TerrainDocument {
    assert!(
        (1..=64).contains(&cells_per_side),
        "forest_dense is 1 to 64 cells a side"
    );
    let grid = GridDesc::default();
    let noise = Noise::new(FOREST_SEED);
    let patches = Noise::new(FOREST_SEED ^ 0x9E37);
    let leaf = grid.leaf_size_m;
    let corner = CellId::from_world(WorldPos(DVec3::new(0.0, 0.0, 0.0)), 0, &grid);
    let mut sources = Vec::new();
    for cy in 0..cells_per_side {
        for cx in 0..cells_per_side {
            let cell = CellId::new(0, corner.x() + cx, corner.y() + cy, 0).expect("in the grid");
            let min = cell.bounds(&grid).min.0;
            let at = |i: usize, j: usize| (min.x + i as f64, min.z + j as f64);
            let mut tile = SourceTile::from_fn(cell, 129, |i, j| {
                let (x, z) = at(i, j);
                ground(&noise, x, z) as f32
            });
            // Rock above 88 m, meadow in noise patches below 60 m, forest floor elsewhere.
            let mut floor = Vec::with_capacity(129 * 129);
            let mut rock = Vec::with_capacity(129 * 129);
            let mut meadow = Vec::with_capacity(129 * 129);
            for j in 0..129 {
                for i in 0..129 {
                    let (x, z) = at(i, j);
                    let h = ground(&noise, x, z);
                    let r = ((h - 84.0) / 8.0).clamp(0.0, 1.0);
                    let p = f64::from(
                        patches.perlin2(Vec2::new((x / 150.0) as f32, (z / 150.0) as f32)),
                    );
                    let m = (((p - 0.25) / 0.2).clamp(0.0, 1.0)
                        * ((64.0 - h) / 8.0).clamp(0.0, 1.0))
                        * (1.0 - r);
                    let w = |v: f64| (v * 255.0).round() as u8;
                    rock.push(w(r));
                    meadow.push(w(m));
                    floor.push(255 - w(r) - w(m).min(255 - w(r)));
                }
            }
            tile.layers = vec![
                SourceLayer {
                    id: FOREST_FLOOR,
                    weights: floor,
                },
                SourceLayer {
                    id: FOREST_ROCK,
                    weights: rock,
                },
                SourceLayer {
                    id: FOREST_MEADOW,
                    weights: meadow,
                },
            ];
            sources.push(tile);
        }
    }
    let set = SourceSet::new(grid, sources).expect("the forest's sources are valid");

    // A road along X through the middle, wandering a little, on the ground.
    let side = f64::from(cells_per_side) * leaf;
    let origin = corner.bounds(&grid).min.0;
    let mut points = Vec::new();
    let stops = (cells_per_side * 2).max(2);
    for k in 0..=stops {
        let x = origin.x + 4.0 + (side - 8.0) * f64::from(k) / f64::from(stops);
        let z = origin.z
            + side * 0.5
            + 12.0 * f64::from(noise.perlin2(Vec2::new(k as f32 * 0.37, 3.3)));
        points.push(SplinePoint {
            pos: WorldPos(DVec3::new(x, ground(&noise, x, z), z)),
            width_m: 7.0,
            bank_rad: 0.0,
        });
    }
    let road = SplineRoad {
        id: 1,
        kind: SplineKind::Road,
        points,
        profile: RoadProfile::flat(0.0),
        lanes: Vec::new(),
        surface_layer: FOREST_ROAD,
        shoulder_layer: None,
        flatten_falloff_m: 6.0,
        priority: 0,
    };

    let layers = vec![
        TerrainLayer::new(FOREST_FLOOR, "forest floor", [0.18, 0.14, 0.08]),
        TerrainLayer::new(FOREST_ROCK, "rock", [0.35, 0.34, 0.33]),
        TerrainLayer::new(FOREST_MEADOW, "meadow", [0.2, 0.32, 0.1]),
        TerrainLayer::new(FOREST_ROAD, "road", [0.08, 0.08, 0.08]),
    ];

    let ty =
        |id: u16, name: &str, spacing: f32, scale: (f32, f32), align: f32, collision, shadows| {
            FoliageType {
                scale_range: scale,
                align_to_normal: align,
                collision,
                shadows,
                ..FoliageType::new(id, name, FoliageTier::Persistent, spacing)
            }
        };
    let types = vec![
        ty(
            CONIFER,
            "conifer",
            4.0,
            (0.8, 1.3),
            0.0,
            CollisionClass::Solid,
            ShadowMode::All,
        ),
        ty(
            BROADLEAF,
            "broadleaf",
            5.0,
            (0.8, 1.2),
            0.0,
            CollisionClass::Solid,
            ShadowMode::All,
        ),
        ty(
            BUSH,
            "bush",
            1.5,
            (0.6, 1.2),
            0.3,
            CollisionClass::Soft,
            ShadowMode::Near,
        ),
        ty(
            FERN,
            "fern",
            0.8,
            (0.6, 1.1),
            0.8,
            CollisionClass::None,
            ShadowMode::None,
        ),
        ty(
            ROCK,
            "rock",
            1.2,
            (0.4, 2.0),
            1.0,
            CollisionClass::Solid,
            ShadowMode::All,
        ),
        FoliageType {
            collision: CollisionClass::None,
            shadows: ShadowMode::None,
            ..FoliageType::new(GRASS, "grass", FoliageTier::GroundCover, 0.25)
        },
    ];
    let curve = |points: Vec<[f32; 2]>| DensityCurve::new(points).expect("a valid curve");
    let off_road = |near: f32, far: f32| {
        Some((
            SplineKind::Road,
            DensityCurve::rising(near, far).expect("a valid curve"),
        ))
    };
    let floor = |lo: f32, hi: f32| {
        vec![(
            FOREST_FLOOR,
            DensityCurve::rising(lo, hi).expect("a valid curve"),
        )]
    };
    let rules = vec![
        ScatterRule {
            altitude_m: DensityCurve::falling(86.0, 96.0).expect("a valid curve"),
            slope_deg: DensityCurve::falling(30.0, 40.0).expect("a valid curve"),
            spline_distance: off_road(3.0, 8.0),
            layer_weights: floor(0.2, 0.6),
            noise: Some(ScatterNoise {
                seed: FOREST_SEED ^ 1,
                scale_m: 90.0,
                curve: curve(vec![[-0.3, 0.4], [0.3, 1.0]]),
            }),
            ..ScatterRule::new(CONIFER, 0.05, 11)
        },
        ScatterRule {
            altitude_m: DensityCurve::falling(70.0, 85.0).expect("a valid curve"),
            spline_distance: off_road(3.0, 8.0),
            layer_weights: floor(0.2, 0.6),
            noise: Some(ScatterNoise {
                seed: FOREST_SEED ^ 2,
                scale_m: 90.0,
                curve: curve(vec![[-0.3, 1.0], [0.3, 0.4]]),
            }),
            ..ScatterRule::new(BROADLEAF, 0.03, 12)
        },
        ScatterRule {
            spline_distance: off_road(1.0, 3.0),
            layer_weights: vec![
                (
                    FOREST_FLOOR,
                    DensityCurve::rising(0.1, 0.5).expect("a valid curve"),
                ),
                (FOREST_MEADOW, curve(vec![[0.0, 0.0], [1.0, 0.5]])),
            ],
            ..ScatterRule::new(BUSH, 0.12, 13)
        },
        ScatterRule {
            spline_distance: off_road(0.5, 2.0),
            layer_weights: floor(0.3, 0.8),
            slope_deg: DensityCurve::falling(35.0, 45.0).expect("a valid curve"),
            ..ScatterRule::new(FERN, 1.2, 14)
        },
        ScatterRule {
            spline_distance: off_road(0.0, 1.0),
            slope_deg: curve(vec![[0.0, 0.3], [25.0, 1.0]]),
            layer_weights: vec![
                (FOREST_ROCK, curve(vec![[0.0, 0.0], [0.5, 1.0]])),
                (FOREST_FLOOR, curve(vec![[0.0, 0.0], [1.0, 0.25]])),
            ],
            ..ScatterRule::new(ROCK, 0.1, 15)
        },
        ScatterRule::new(GRASS, 8.0, 16),
    ];
    // A clearing near the forest's corner, with a landmark tree in it.
    let c = [origin.x + leaf * 0.5, origin.z + leaf * 0.5];
    let clearing = ScatterExclusion {
        min: [c[0] - 15.0, c[1] - 15.0],
        max: [c[0] + 15.0, c[1] + 15.0],
    };
    let landmark = FoliagePlacement {
        type_index: BROADLEAF,
        position: WorldPos(DVec3::new(c[0], ground(&noise, c[0], c[1]), c[1])),
        rotation: euc_math::Quat::IDENTITY,
        scale: 2.0,
    };
    let foliage = FoliageInputs {
        types,
        rules,
        seed: FOREST_SEED,
        placements: vec![landmark],
        exclusions: vec![clearing],
    };
    TerrainDocument::new(set, layers, vec![road], Some(foliage))
        .expect("the forest's inputs are valid")
}

/// [`forest_document`] of 3 × 3 cells whose centre cell is a 513² hero-detail tile (TERR-26):
/// the editor benchmarks' world. The hero tile takes each of its samples' heights and weights
/// from the standard sample at or below it, so it cooks to the same kind of ground; its road
/// and foliage are the forest's.
pub fn forest_hero_document() -> TerrainDocument {
    let forest = forest_document(3);
    let sources = forest.sources();
    let cells: Vec<CellId> = sources.cells().collect();
    let centre = cells[4];
    let mut tiles = Vec::with_capacity(cells.len());
    for cell in &cells {
        let tile = sources.tile(*cell).expect("a forest tile").clone();
        if *cell != centre {
            tiles.push(tile);
            continue;
        }
        let n = usize::from(tile.resolution);
        let at = |i: usize, j: usize| (j / 4).min(n - 1) * n + (i / 4).min(n - 1);
        let mut hero = SourceTile::from_fn(*cell, 513, |i, j| tile.heights[at(i, j)]);
        hero.layers = tile
            .layers
            .iter()
            .map(|l| SourceLayer {
                id: l.id,
                weights: (0..513 * 513)
                    .map(|k| l.weights[at(k % 513, k / 513)])
                    .collect(),
            })
            .collect();
        tiles.push(hero);
    }
    TerrainDocument::new(
        SourceSet::new(*sources.grid(), tiles).expect("the hero forest's sources"),
        forest.layers().to_vec(),
        forest.splines().cloned().collect(),
        forest.foliage().cloned(),
    )
    .expect("the hero forest is valid")
}
