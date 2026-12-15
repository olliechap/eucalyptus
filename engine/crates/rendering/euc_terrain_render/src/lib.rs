//! `euc_terrain_render`: draws `euc_terrain`'s tiles. The client side of terrain; the
//! shared crate never links a renderer.
//!
//! Built so far (TERR-04): [`TerrainFeature`], a render feature that mirrors a `Terrain`'s
//! resident tiles into a pool of GPU textures and draws them with continuous levels of
//! detail (CDLOD): patches chosen on the CPU ([`select_patches`]), blended between levels in
//! the vertex shader ([`morphed_vertex`] is its CPU twin), into the G-buffer and the shadow
//! depth. Layers (TERR-05): each tile's eight weighted layers are blended per pixel into the
//! G-buffer ([`blend_layers`] is the shader's CPU twin for plain layers). The surface of a
//! layer comes from a Terrain-domain material of `euc_materials` (MAT-10): the feature's
//! shader is the stage that domain draws with ([`terrain_stage`]), a world layer can have
//! maps ([`TerrainFeature::set_layer_maps`]), and the ground is drawn with the material
//! instance the feature is given, or with `standard.terrain`. Far heightfields are not drawn
//! yet. Persistent foliage (TERR-18): [`FoliageFeature`] draws each active cell's
//! `FoliageInstances` as one geometry instance batch a type, switching each type that has an
//! impostor to it past `foliage.impostor_distance_m` ([`foliage_cull`], GEOM-24). Debug
//! views as pictures (TERR-24): [`capture_debug_view`] draws a terrain offscreen with a
//! [`TerrainDebugView`] and reads the pixels back. The virtual texture composer (TERR-06):
//! with `terrain.vt` on, the ground is read from three runtime virtual textures
//! ([`TERRAIN_VT_NAMES`]) on the renderer's `VirtualTextureFeature`, whose pages terrain
//! composes on the GPU with the same blend ([`terrain_vt_stages`], [`VtArea`],
//! [`TerrainFeature::set_virtual_textures`]).

#![forbid(unsafe_code)]

mod capture;
mod feature;
mod foliage;
mod ground_cover;
mod ground_cover_mesh;
mod interaction;
mod layers;
mod maps;
mod select;
mod shader;
mod vt;
mod vt_shader;

pub use capture::{
    capture_debug_view, CaptureError, DebugCapture, CAPTURE_POOL_SLOTS, CAPTURE_SIZE,
};
pub use feature::{
    terrain_stage, TerrainDebugView, TerrainFeature, TerrainRenderConfig, TerrainSurface,
    GROUND_WRAP_M, KEYS, MAX_POOL_SLOTS, TERRAIN_PASS, TERRAIN_SHADOW_PASS, TERRAIN_STAGE,
};
pub use foliage::{
    foliage_cull, FoliageCounters, FoliageDraw, FoliageFeature, FoliageTypeDraw,
    DEFAULT_IMPOSTOR_DISTANCE_M, IMPOSTOR_DISTANCE,
};
pub use ground_cover::{
    ground_cover_fade, ground_cover_shadow_reach, ground_cover_stage, ground_cover_sway,
    scatter_wgsl, GroundCoverCounters, GroundCoverFeature, GroundCoverHandle, GroundCoverTypeDraw,
    GroundCoverWind, GroundWindVolume, DEFAULT_GROUND_COVER_DISTANCE_M,
    DEFAULT_GROUND_COVER_SHADOW_DISTANCE_M, GROUND_COVER_DENSITY, GROUND_COVER_DISTANCE,
    GROUND_COVER_PASS, GROUND_COVER_SHADOW_DISTANCE, GROUND_COVER_SHADOW_PASS, GROUND_COVER_STAGE,
    MAX_SCATTERS_PER_FRAME, RING_KEEP_M, RING_MARGIN_M, SCATTER_PASS, SCATTER_WGSL, TUFT_VERTICES,
};
pub use ground_cover_mesh::{
    compact_wgsl, ground_cover_mesh_stage, GroundCoverMesh, GroundCoverShape, COMPACT_WGSL,
    GROUND_COVER_COMPACT_PASS, GROUND_COVER_MESH_STAGE, MAX_GROUND_COVER_MESHES,
    MAX_GROUND_COVER_MESH_INDICES, MAX_GROUND_COVER_MESH_VERTICES,
};
pub use interaction::{
    interaction_wgsl, InteractionField, InteractionStamp, DEFAULT_INTERACTION_DECAY_S,
    DEFAULT_INTERACTION_WINDOW_M, INTERACTION_DECAY, INTERACTION_PASS, INTERACTION_TEXELS,
    INTERACTION_WINDOW, MAX_INTERACTION_DT_S, MAX_INTERACTION_STAMPS,
};
pub use layers::{blend_layers, CONTRAST_POWER, UNPAINTED_COLOUR, UNPAINTED_ROUGHNESS};
pub use maps::{TerrainLayerMaps, TerrainMapError};
pub use select::{
    morphed_vertex, select_patches, LodConfig, Patch, PatchSource, LEAF_NODE_SAMPLES,
    MAX_LOD_LEVELS, PATCH_QUADS,
};
pub use shader::{
    terrain_wgsl, PATCH_VERTICES, TERRAIN_GEOMETRY_WGSL, TERRAIN_LAYERS_WGSL, TERRAIN_SURFACE_WGSL,
};
pub use vt::{
    terrain_vt_stages, TerrainVtStats, VtArea, TERRAIN_COMPOSE_STAGES, TERRAIN_VT_COMPOSE_PASS,
    TERRAIN_VT_FORMATS, TERRAIN_VT_NAMES, TERRAIN_VT_STAGE, VT_TEXELS,
};
pub use vt_shader::{TERRAIN_COMPOSE_WGSL, TERRAIN_VT_SURFACE_WGSL, VT_EDGE};
