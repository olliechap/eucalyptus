//! `euc_terrain`: terrain and foliage. The ground is a heightfield cut into **tiles**, one per
//! leaf cell of the world partition's grid, cooked to quantised heights and sampled without
//! physics.
//!
//! Built so far: the cooked tile ([`HeightfieldTile`]), its payload format
//! ([`HeightfieldTile::encode`], [`HeightfieldTile::decode`]; magic `MTRT`), and the
//! [`Terrain`] resource that holds resident tiles and answers [`Terrain::sample`] and
//! [`Terrain::sample_batch`] (TERR-01); terrain splines as data ([`SplineRoad`], its lanes and
//! profile) and the per-cell road data the cook writes for navigation ([`RoadCellData`];
//! magic `MTRD`) (TERR-07); the cell payload kinds `"terrain"`, `"terrain_hlod"` and
//! `"foliage"` ([`register_payload_kinds`]), far heightfields that sampling falls back to,
//! and persistent foliage instances as data ([`FoliageCellData`]; magic `MTFL`;
//! [`FoliageInstances`]) (TERR-02); a world's layer table ([`TerrainLayer`],
//! [`Terrain::set_layers`]) (TERR-05); the nav and surface exports ([`TerrainNavGrid`],
//! [`Terrain::nav_grid`], [`Terrain::surface_at`]) (TERR-11); foliage types, scatter rules and
//! hand placements as data ([`FoliageType`], [`ScatterRule`], [`DensityCurve`],
//! [`FoliagePlacement`]), which `euc_terrain_cook::FoliageScatter` cooks into instance lists
//! (TERR-08); ground cover's scatter in integers ([`GroundCoverRules`], [`GroundCoverTile`],
//! [`scatter_ground_cover`]), the CPU twin of `euc_terrain_render`'s GPU pass (TERR-09); debug
//! views of the resident tiles and foliage as numbers ([`Terrain::debug_grid`]) and lines
//! ([`draw_tiles`]) (TERR-12); foliage removal as a deterministic event ([`FoliageRemoved`],
//! keyed by [`FoliageKey`]) kept through world partition's cell deltas ([`remove_foliage`])
//! (TERR-10); and with the `physics` feature, the ground's colliders
//! (`register_payload_kinds_with_colliders`): each leaf tile is a height field in the
//! session's `PhysicsWorld` while its cell is active (TERR-03), and so are the trees and rocks whose
//! types the game gave a shape (`FoliageColliders`, TERR-44). The plain-data types the rest of
//! the module is written against are here too: [`TerrainLayerId`], [`FoliageInstanceId`],
//! [`FoliageTier`], [`CollisionClass`], [`ShadowMode`], [`SplineKind`], [`SplinePoint`] and
//! [`TerrainError`]. Layers as assets are a later work package, and the type that needs them
//! (`TerrainPlugin`) arrives with them; editing is `euc_terrain_cook`'s `TerrainDocument`
//! (TERR-12). Drawing is `euc_terrain_render`'s.
//!
//! Axes follow the world partition: world Y is up, a tile's `x` runs along world X and its `z`
//! along world Z. Sample `(i, j)` of a tile is `i` steps along X and `j` along Z from the
//! cell's minimum corner; arrays are row-major with Z as the row.
//!
//! The surface between samples is two triangles per quad, split along the diagonal from
//! `(i + 1, j)` to `(i, j + 1)`. Sampling, the physics collider and the rendered LOD-0 mesh
//! all use that split, so they agree exactly (module invariant 1).

#![forbid(unsafe_code)]

#[cfg(feature = "physics")]
mod collider;
mod debug;
mod foliage;
#[cfg(feature = "physics")]
mod foliage_collider;
#[cfg(feature = "physics")]
mod foliage_nav;
mod foliage_removal;
mod foliage_type;
mod format;
mod ground_cover;
mod layer;
mod nav;
mod payload;
#[cfg(feature = "physics")]
mod prepare;
mod road;
mod terrain;
mod tile;
mod types;

#[cfg(feature = "physics")]
pub use collider::{StreamedGround, TerrainColliders};
pub use debug::{draw_tiles, DebugGrid, TerrainDataView, MAX_DEBUG_GRID_POINTS};
/// A hull to write out for [`FoliageShape::Hull`].
#[cfg(feature = "physics")]
pub use euc_physics_format::ConvexHull;
pub use foliage::{
    encode_scale, FoliageCellData, FoliageInstance, FoliageInstances, FOLIAGE_MAGIC,
    FOLIAGE_VERSION,
};
#[cfg(feature = "physics")]
pub use foliage_collider::{FoliageColliders, FoliageShape, StreamedFoliage};
#[cfg(feature = "physics")]
pub use foliage_nav::{FoliageFootprint, FoliageNavAgent, FootprintOutline};
pub use foliage_removal::{
    apply_foliage_removals, foliage_removals_guid, register_foliage_removals, remove_foliage,
    FoliageKey, FoliageRemoval, FoliageRemovals, FoliageRemoved,
};
pub use foliage_type::{
    check_foliage_table, foliage_rotation, foliage_table, DensityCurve, FoliagePlacement,
    FoliageType, ScatterNoise, ScatterRule, FOLIAGE_FLAG_PLACED, MAX_CURVE_POINTS,
    MAX_FOLIAGE_SCALE, MAX_FOLIAGE_SPACING_M, MIN_FOLIAGE_SCALE, MIN_FOLIAGE_SPACING_M,
};
pub use format::{payload_len, TILE_MAGIC, TILE_VERSION};
pub use ground_cover::{
    scatter_ground_cover, GroundCoverChunk, GroundCoverInstance, GroundCoverPoints,
    GroundCoverRules, GroundCoverSpline, GroundCoverSplines, GroundCoverTile, GROUND_COVER_CHUNK_M,
    GROUND_COVER_FIXED, GROUND_COVER_RULES_HEADER, GROUND_COVER_RULE_WORDS, MAX_GROUND_COVER_RULES,
    MAX_GROUND_COVER_RULE_LAYERS, MAX_GROUND_COVER_SPLINE_M,
};
pub use layer::{TerrainLayer, MAX_WORLD_LAYERS};
pub use nav::{NavQuad, TerrainNavArea, TerrainNavConfig, TerrainNavGrid};
#[cfg(feature = "physics")]
pub use payload::register_payload_kinds_with_colliders;
pub use payload::{
    register_payload_kinds, FoliageKind, TerrainMemory, TerrainTileKind, FOLIAGE_KIND,
    TERRAIN_HLOD_KIND, TERRAIN_KIND,
};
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
