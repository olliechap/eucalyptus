//! Ids and the descriptions later WPs fill (destruction spec, Public API sketch).

/// The most hierarchy levels a fracture asset has: L0 intact, L1 large chunks, L2 small chunks,
/// with one spare level for a recipe that asks for more.
pub const MAX_FRACTURE_LEVELS: u8 = 4;

/// The largest level-local chunk index a [`ChunkId`] holds (24 bits).
pub const MAX_CHUNK_INDEX: u32 = (1 << 24) - 1;

/// A chunk of a fracture asset: its level and its index within that level, packed in 32 bits
/// (level in the top 8, index in the low 24).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ChunkId(u32);

impl ChunkId {
    /// The chunk at `index` of `level`, or `None` when the level is past
    /// [`MAX_FRACTURE_LEVELS`] or the index past [`MAX_CHUNK_INDEX`].
    pub const fn new(level: u8, index: u32) -> Option<Self> {
        if level >= MAX_FRACTURE_LEVELS || index > MAX_CHUNK_INDEX {
            return None;
        }
        Some(Self(((level as u32) << 24) | index))
    }

    /// The hierarchy level: 0 intact, 1 large chunks, 2 small chunks.
    pub const fn level(self) -> u8 {
        (self.0 >> 24) as u8
    }

    /// The index within the level.
    pub const fn index(self) -> u32 {
        self.0 & MAX_CHUNK_INDEX
    }

    /// The packed form, as the cooked asset and the log store it.
    pub const fn to_bits(self) -> u32 {
        self.0
    }

    /// A chunk from its packed form, or `None` for a level past [`MAX_FRACTURE_LEVELS`].
    pub const fn from_bits(bits: u32) -> Option<Self> {
        if (bits >> 24) >= MAX_FRACTURE_LEVELS as u32 {
            return None;
        }
        Some(Self(bits))
    }
}

/// A node of a [`SupportGraph`](crate::SupportGraph): a chunk in an asset-level graph, an
/// instance in an assembly-level one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct NodeId(pub u32);

/// A bond of a [`SupportGraph`](crate::SupportGraph), by its index in the bond table.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct BondId(pub u32);

/// A building assembly: many fracture assets placed as one level instance, joined by an
/// assembly-level support graph.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct AssemblyId(pub u32);

/// A row of the destruction material table (glass, brick, concrete and so on).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct DestructionMaterialId(pub u16);

/// Whether a chunk matters to play.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Relevance {
    /// Affects cover, line of sight or navigation: decided by the server, logged and replayed
    /// identically everywhere.
    #[default]
    Relevant,
    /// Small debris: simulated by each machine on its own and never used for hits or cover.
    Cosmetic,
}

/// The kind of damage a hit does; the material table scales each kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DamageKind {
    /// A bullet: hits the chunk under the ray only.
    Ballistic,
    /// A blast: falls off with distance and is shielded by walls.
    Explosive,
    /// A collision above the material's threshold.
    Impact,
    /// Burning.
    Fire,
    /// A close hit.
    Melee,
}

/// Who decides what breaks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum DestructionMode {
    /// A server: decides breaks and writes the log.
    Authoritative,
    /// A networked client: applies the server's log and never decides a relevant break.
    Replica,
    /// One machine, no network: decides breaks itself (v1, P5).
    #[default]
    SinglePlayer,
}

/// How a mesh is cut into chunks. Authored as data in a [`FractureRecipe`].
#[derive(Clone, Debug, PartialEq)]
pub enum FracturePattern {
    /// Uniform Voronoi cells.
    Voronoi {
        /// Cells at level 1.
        cells: u32,
    },
    /// Voronoi cells clustered toward an impact point.
    Clustered {
        /// Cells at level 1.
        cells: u32,
        /// 0 is uniform, 1 puts every cell near the impact.
        bias: f32,
    },
    /// Parallel planar cuts, for planks and beams.
    Slice {
        /// Number of cutting planes.
        planes: u32,
    },
    /// Rings and spokes from a centre, for glass.
    Radial {
        /// Concentric rings.
        rings: u32,
        /// Spokes from the centre.
        spokes: u32,
    },
    /// A brick or block layout grid.
    Masonry {
        /// Bricks along a course.
        columns: u32,
        /// Courses.
        rows: u32,
    },
}

/// How to fracture one source mesh. The fracture cook (DEST-02) reads it; the interior material
/// joins it there, with the cook that needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct FractureRecipe {
    /// How the mesh is cut.
    pub pattern: FracturePattern,
    /// Hierarchy levels below the intact mesh, at most [`MAX_FRACTURE_LEVELS`] − 1.
    pub levels: u8,
    /// Chunks smaller than this, in metres, are [`Relevance::Cosmetic`].
    pub cosmetic_below_m: f32,
    /// The cook's seed: the same source, recipe and seed give the same asset.
    pub seed: u64,
}

/// One chunk of a fracture asset. The cook (DEST-02) fills it; the collider and render range
/// join it there.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkDesc {
    /// The chunk's id.
    pub id: ChunkId,
    /// The chunk it splits from, one level up; `None` at level 0.
    pub parent: Option<ChunkId>,
    /// Mass in kilograms.
    pub mass_kg: f32,
    /// Centre of the bounding sphere, in the asset's space.
    pub bounds_center: [f32; 3],
    /// Radius of the bounding sphere, in metres.
    pub bounds_radius: f32,
    /// Whether it matters to play.
    pub relevance: Relevance,
    /// Damage it takes before passing damage on to its bonds.
    pub toughness: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_ids_pack_level_and_index() {
        let id = ChunkId::new(2, 12_345).unwrap();
        assert_eq!(id.level(), 2);
        assert_eq!(id.index(), 12_345);
        assert_eq!(ChunkId::from_bits(id.to_bits()), Some(id));
        let last = ChunkId::new(MAX_FRACTURE_LEVELS - 1, MAX_CHUNK_INDEX).unwrap();
        assert_eq!(last.index(), MAX_CHUNK_INDEX);
        assert_eq!(ChunkId::new(MAX_FRACTURE_LEVELS, 0), None);
        assert_eq!(ChunkId::new(0, MAX_CHUNK_INDEX + 1), None);
        assert_eq!(
            ChunkId::from_bits(u32::from(MAX_FRACTURE_LEVELS) << 24),
            None
        );
    }

    #[test]
    fn chunk_ids_order_by_level_then_index() {
        let a = ChunkId::new(1, 900).unwrap();
        let b = ChunkId::new(2, 0).unwrap();
        assert!(a < b);
    }
}
