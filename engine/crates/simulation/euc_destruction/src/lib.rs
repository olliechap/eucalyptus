//! Destruction: breakable props, cover and structures (destruction spec).
//!
//! DEST-01 is the API skeleton and the support graph. It declares the ids, the chunk and recipe
//! descriptions the fracture cook will fill, the damage and relevance kinds, the run mode and
//! [`DestructionError`], and builds the one part that is pure logic today: the [`SupportGraph`]
//! of chunks joined by bonds, the [`BrokenBonds`] set and [`Connectivity`], which finds the
//! islands left after bonds break and whether each still reaches an anchor.
//!
//! Nothing simulates yet. The fracture cook and the cooked asset (DEST-02, DEST-03), the
//! `DestructibleComponent` and the render sink (DEST-04), `DamageEvent` and bond breaking
//! (DEST-05), the stress pass (DEST-06), debris (DEST-07) and events and persistence (DEST-08)
//! each add their types with the code that fills them.
//!
//! This is a shared crate: a dedicated server links it. It has no ECS, rendering or physics
//! dependency yet, reads no wall clock and iterates no hash map.

mod connectivity;
mod error;
mod graph;
mod types;

pub use connectivity::{Connectivity, IslandId, IslandInfo};
pub use error::DestructionError;
pub use graph::{Bond, BrokenBonds, SupportGraph, SupportNode, MAX_SUPPORT_NODES};
pub use types::{
    AssemblyId, BondId, ChunkDesc, ChunkId, DamageKind, DestructionMaterialId, DestructionMode,
    FracturePattern, FractureRecipe, NodeId, Relevance, MAX_CHUNK_INDEX, MAX_FRACTURE_LEVELS,
};
