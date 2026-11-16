//! `euc_terrain`: terrain and foliage. The ground is a heightfield cut into **tiles**, one per
//! leaf cell of the world partition's grid, cooked to quantised heights and sampled without
//! physics.
//!
//! Built so far: the cooked tile ([`HeightfieldTile`]), its payload format
//! ([`HeightfieldTile::encode`], [`HeightfieldTile::decode`]; magic `MTRT`), and the
//! [`Terrain`] resource that holds resident tiles and answers [`Terrain::sample`] and
//! [`Terrain::sample_batch`] (TERR-01); terrain splines as data ([`SplineRoad`], its lanes and
//! profile) and the per-cell road data the cook writes for navigation ([`RoadCellData`];
//! magic `MTRD`) (TERR-07). The plain-data types the rest of the module is written against
//! are here too: [`TerrainLayerId`], [`FoliageInstanceId`], [`FoliageTier`],
//! [`CollisionClass`], [`ShadowMode`], [`SplineKind`], [`SplinePoint`] and [`TerrainError`].
//! Nothing streams or draws yet: cell payload kinds, colliders, the render features, layers as
//! assets, foliage and editing are later work packages, and the types that need them
//! (`TerrainLayer`, `FoliageType`, `ScatterRule`, `TerrainEditor`, `TerrainPlugin`) arrive
//! with them.
//!
//! Axes follow the world partition: world Y is up, a tile's `x` runs along world X and its `z`
//! along world Z. Sample `(i, j)` of a tile is `i` steps along X and `j` along Z from the
//! cell's minimum corner; arrays are row-major with Z as the row.
//!
//! The surface between samples is two triangles per quad, split along the diagonal from
//! `(i + 1, j)` to `(i, j + 1)`. Sampling, the physics collider and the rendered LOD-0 mesh
//! all use that split, so they agree exactly (module invariant 1).

#![forbid(unsafe_code)]

mod format;
mod road;
mod terrain;
mod tile;
mod types;

pub use format::{payload_len, TILE_MAGIC, TILE_VERSION};
pub use road::{
    JunctionArmRecord, JunctionRecord, LaneDesc, LaneDirection, LaneKind, LaneRecord, ProfilePoint,
    RoadCellData, RoadProfile, SplineRoad, MAX_SPLINE_BANK_RAD, MAX_SPLINE_POINTS,
    MAX_SPLINE_WIDTH_M, ROAD_DATA_MAGIC, ROAD_DATA_VERSION,
};
pub use terrain::Terrain;
pub use tile::{
    HeightfieldTile, LocalSample, TileParts, HERO_TILE_RESOLUTION, MAX_HEIGHT_SCALE_LOG2,
    MAX_TILE_LAYERS, MIN_HEIGHT_SCALE_LOG2, TILE_RESOLUTION,
};
pub use types::{
    CollisionClass, FoliageInstanceId, FoliageTier, SamplePrecision, ShadowMode, SplineKind,
    SplinePoint, TerrainError, TerrainLayerId, TerrainSample,
};
