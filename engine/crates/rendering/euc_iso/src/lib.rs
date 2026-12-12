//! Isometric and dimetric pixel rendering for 2D games drawn from a fixed projected camera.
//!
//! The ground is still a plane: movement, collision and pathing stay in the top-down crates
//! (`euc_tilemap`, `euc_gameplay_topdown`). This crate projects the world to canvas pixels and
//! back ([`IsoProjection`], [`IsoCamera`]) and draws depth-tested primitives into an
//! [`IsoFrame`] on the CPU, the reference every faster path is checked against: ramps and
//! dither ([`Ramp`], [`IsoFrame::shade`]), shadows, edges and ambient occlusion, and figures
//! posed from bones ([`Rig`]), with clips blended over part of a rig ([`blend_poses`]). Baked
//! chunks ([`ChunkCache`]) may sway and take decals; a ground pass ([`IsoFrame::draw_ground`])
//! floors the scene; anchored objects reveal whole through an under layer
//! ([`reveal_anchors`]), and [`IsoFrame::cut_near`] and [`IsoFrame::xray`] see through what
//! stands in front; a ground layer ([`IsoFrame::with_ground_layer`]) keeps the floor under
//! both. Shadows may keep to chosen receivers and bake with their chunks ([`ShadowPass`],
//! [`ChunkCache::with_baked_shadows`]); ramps may carry a surface [`Grain`]; and
//! [`IsoFrame::light`] darkens the picture round pools of [`PointLight`]. Module spec: `docs/game-engine/modules/rendering/iso.md`.

#![forbid(unsafe_code)]

mod bake;
mod figure;
mod frame;
mod gpu;
mod ground;
mod layers;
mod light;
mod passes;
#[cfg(feature = "png")]
pub mod png;
mod projection;
mod props;
mod shade;

pub use bake::{
    draw_explore_mask, BakeReport, ChunkCache, ChunkKey, Decal, DecalShape, FLUTTER_FPS,
    REDUCED_MOTION,
};
pub use figure::{
    blend_poses, rotation_about, Bone, BoneMask, BonePose, ClipPlayer, FigureClip, FigureError,
    FigureKey, FigureNotify, FigurePlacement, FigureTrack, Part, PartShape, Rig, MAX_BONES,
    MAX_LOOPS_PER_TICK,
};
pub use frame::{
    sway_level, sway_offset, Draw, Gust, IsoFrame, IsoImage, Paint, Prim, Rgba8, Sway, SwayShape,
    Texel, BAND_ROWS,
};
pub use gpu::{
    gpu_baked_texel_bytes, gpu_instances, DepthRange, GpuChunkCache, IsoGpu, IsoGpuCanvas,
    IsoGpuFrame, IsoGpuReport, IsoInstance, IsoInstances, SpriteAtlas, CHUNKS_SHADER, COLOR_FORMAT,
    DEPTH_FORMAT, GPU_BAKED_TEXEL_BYTES, INSTANCE_BYTES, ISO_SHADER, MAX_ATLAS_SIDE,
    SURFACE_FORMAT,
};
pub use gpu::{
    GroundPaints, IsoGpuLight, IsoGpuPasses, IsoGpuSunView, GROUND_SHADER, LIGHT_FORMAT,
    PASSES_SHADER,
};
pub use gpu::{IsoGpuLayerPasses, IsoGpuLayers, IsoGpuTexels, LAYERS_SHADER, OBJECT_FORMAT};
pub use ground::{GroundImage, GroundPaint, GroundSample, Tufts};
pub use layers::{reveal_anchors, CutAway, XRay, CUT_AWAY_DENSITY};
pub use light::{light_rgba, IsoLights, PointLight, SceneGrade};
pub use passes::{
    sun_projection, ContactMark, EdgeMode, EdgeStyle, ShadowPass, ShadowReceivers, EDGE_OUTLINES,
    MAX_SHADOW_SIDE,
};
pub use projection::{ClampMode, IsoBasis, IsoCamera, IsoProjection, MIN_PITCH};
pub use props::ChunkProps;
pub use shade::{
    bayer_threshold, dither_threshold, lightness, Bounce, Gloss, Grain, IsoShading, Palette, Ramp,
    RampStep, ShadowTint, StepOffset, Sun, BAYER4, DITHER, DITHER_AMOUNT, GROUND_NORMAL_Z,
    MAX_RAMP_STEPS, MAX_SLOPE,
};

#[cfg(test)]
mod bake_tests;
#[cfg(test)]
mod figure_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod ground_tests;
#[cfg(test)]
mod layers_tests;
#[cfg(test)]
mod light_tests;
#[cfg(test)]
mod passes_tests;
#[cfg(test)]
mod props_tests;
#[cfg(test)]
mod round3_tests;
#[cfg(test)]
mod round4_tests;
#[cfg(test)]
mod round5_shading_tests;
#[cfg(test)]
mod round5_tests;
#[cfg(test)]
mod round6_tests;
#[cfg(test)]
mod shade_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tufts_tests;
