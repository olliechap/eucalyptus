//! `euc_terrain_render`: draws `euc_terrain`'s tiles. The client side of terrain; the
//! shared crate never links a renderer.
//!
//! Built so far (TERR-04): [`TerrainFeature`], a render feature that mirrors a `Terrain`'s
//! resident tiles into a pool of GPU textures and draws them with continuous levels of
//! detail (CDLOD): patches chosen on the CPU ([`select_patches`]), blended between levels in
//! the vertex shader ([`morphed_vertex`] is its CPU twin), into the G-buffer and the shadow
//! depth. Layers (TERR-05): each tile's eight weighted layers are blended per pixel into the
//! G-buffer's colour and roughness ([`blend_layers`] is the shader's CPU twin). Far
//! heightfields are not drawn yet.

#![forbid(unsafe_code)]

mod feature;
mod layers;
mod select;
mod shader;

pub use feature::{
    TerrainDebugView, TerrainFeature, TerrainRenderConfig, KEYS, TERRAIN_PASS, TERRAIN_SHADOW_PASS,
};
pub use layers::{blend_layers, CONTRAST_POWER, UNPAINTED_COLOUR, UNPAINTED_ROUGHNESS};
pub use select::{
    morphed_vertex, select_patches, LodConfig, Patch, PatchSource, LEAF_NODE_SAMPLES,
    MAX_LOD_LEVELS, PATCH_QUADS,
};
pub use shader::{PATCH_VERTICES, TERRAIN_WGSL};
