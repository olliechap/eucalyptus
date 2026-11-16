//! `euc_terrain_render`: draws `euc_terrain`'s tiles. The client side of terrain; the
//! shared crate never links a renderer.
//!
//! Built so far (TERR-04): [`TerrainFeature`], a render feature that mirrors a `Terrain`'s
//! resident tiles into a pool of GPU textures and draws them with continuous levels of
//! detail (CDLOD): patches chosen on the CPU ([`select_patches`]), blended between levels in
//! the vertex shader ([`morphed_vertex`] is its CPU twin), into the G-buffer and the shadow
//! depth. The ground is a plain grey until layers are drawn (TERR-05); far terrain from
//! HLOD heightfields comes with the payload kinds (TERR-02).

#![forbid(unsafe_code)]

mod feature;
mod select;
mod shader;

pub use feature::{
    TerrainDebugView, TerrainFeature, TerrainRenderConfig, KEYS, TERRAIN_PASS, TERRAIN_SHADOW_PASS,
};
pub use select::{
    morphed_vertex, select_patches, LodConfig, Patch, PatchSource, LEAF_NODE_SAMPLES,
    MAX_LOD_LEVELS, PATCH_QUADS,
};
pub use shader::{PATCH_VERTICES, TERRAIN_WGSL};
