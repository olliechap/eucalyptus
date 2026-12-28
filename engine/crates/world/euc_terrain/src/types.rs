//! Plain-data types of the terrain module's public API. Those that nothing drives yet name the
//! work package that will.

use euc_math::{Vec3, WorldPos};
use euc_world::CellId;

/// A terrain material layer of a world (grass, rock, asphalt). At most 16 per world and 8 per
/// tile. The `TerrainLayer` asset it names comes with TERR-05.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TerrainLayerId(pub u16);

impl TerrainLayerId {
    /// Marks an unused layer slot in a cooked tile. Never a real layer.
    pub const NONE: TerrainLayerId = TerrainLayerId(u16::MAX);
}

/// What a [`TerrainSample`] was read from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SamplePrecision {
    /// A resident cooked tile: the exact LOD-0 surface.
    Tile,
    /// A merged far heightfield with this sample spacing in metres (TERR-02 produces it).
    Hlod(f32),
    /// No terrain data is resident for the position, or the position is outside the world.
    Missing,
}

/// The ground under a world position.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TerrainSample {
    /// World height of the surface. 0 when `precision` is `Missing`.
    pub height_m: f64,
    /// Unit normal of the surface triangle under the position. Up when `Missing`.
    pub normal: Vec3,
    /// The dominant layer of the quad under the position, if the tile has layers.
    pub layer: Option<TerrainLayerId>,
    pub precision: SamplePrecision,
    /// The quad under the position is cut out (a cave mouth). `height_m` is still the surface
    /// the hole was cut from.
    pub hole: bool,
}

impl TerrainSample {
    /// The sample of a position with no terrain data.
    pub const MISSING: TerrainSample = TerrainSample {
        height_m: 0.0,
        normal: Vec3::Y,
        layer: None,
        precision: SamplePrecision::Missing,
        hole: false,
    };
}

/// A persistent foliage instance (a tree, bush or rock): its cell and its index in the cell's
/// cooked instance list (TERR-08).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct FoliageInstanceId {
    pub cell: CellId,
    pub index: u32,
}

/// The two foliage tiers (TERRAIN-D4; TERR-08 and TERR-09).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FoliageTier {
    /// Grass, flowers and small stones: scattered at run time, never stored.
    GroundCover,
    /// Trees, bushes and rocks: cooked per cell with stable ids.
    Persistent,
}

/// How a foliage type collides (TERR-08).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CollisionClass {
    None,
    /// Slows but does not stop (bushes).
    Soft,
    /// A solid collider (trunks, rocks).
    Solid,
}

/// Whether a foliage type casts shadows (TERR-08).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ShadowMode {
    None,
    /// Shadows only near the camera.
    Near,
    All,
}

/// What a terrain spline is (TERR-07). Not `euc_math::SplineKind`, which is the curve type.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SplineKind {
    Road,
    River,
    Path,
    Rail,
}

/// One control point of a terrain spline (TERR-07).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SplinePoint {
    pub pos: WorldPos,
    pub width_m: f32,
    pub bank_rad: f32,
}

#[derive(thiserror::Error, Clone, PartialEq, Eq, Debug)]
pub enum TerrainError {
    #[error("tile for cell {0} not resident or not editable")]
    TileUnavailable(CellId),
    #[error("too many layers in tile {cell}: {count} > 8")]
    TooManyLayers { cell: CellId, count: usize },
    /// A tile's parts do not make a valid tile, or the tile does not fit the terrain's grid.
    #[error("bad tile: {0}")]
    BadTile(&'static str),
    /// A terrain layer, or a world's table of them, that cannot be used.
    #[error("bad terrain layer: {0}")]
    BadLayer(&'static str),
    /// A spline the cook cannot use.
    #[error("invalid spline {id}: {reason}")]
    BadSpline { id: u32, reason: &'static str },
    /// A foliage type, scatter rule or placement that cannot be used (TERR-08).
    #[error("bad foliage: {0}")]
    BadFoliage(&'static str),
    /// A world's table of foliage types whose ids are not their places in it (TERR-42).
    #[error("bad foliage type table: {0}")]
    BadFoliageTable(String),
    /// A layer's surface type is no physics material's (TERR-03).
    #[error("terrain layer {layer:?} has surface {surface}, and no physics material has it")]
    NoSurfaceMaterial { layer: String, surface: u16 },
    /// A shape that no tree or rock can have, or one that does not go with its type (TERR-44).
    #[error("bad foliage collider: {0}")]
    BadFoliageCollider(String),
    /// Bytes that are not a cooked tile payload this build reads.
    #[error("terrain payload does not decode: {0}")]
    PayloadDecode(&'static str),
}
