//! The VFX graph model (VFX-03): emitters with stages, modules as typed nodes, user parameters,
//! and the `.mvfx` formats. Version 1 files are module lists ([`VfxSystem`]); version 2 files
//! are graphs ([`VfxGraph`]). [`load_mvfx`] reads either into a graph, and [`system_from_mvfx`]
//! lowers it for the runtime's shared kernel. [`compile_kernel`] fuses an effect's modules into
//! one WGSL kernel (VFX-04). [`Flipbook`] picks a particle's sub-UV frames, the
//! reference the sprite stage's WGSL follows.
//!
//! Shared and GPU-free: the cook, tools and the editor use it without the runtime. `euc_vfx`
//! depends on it; it never depends on `euc_vfx` or on a GPU crate.

#![forbid(unsafe_code)]

mod compile;
mod flipbook;
mod graph;
mod modules;
mod params;
mod v1;

pub use compile::{
    compile_kernel, force_order, lit, lit3, FusedEmitter, FusedKernel, GpuEmitContext, InitSlot,
    VfxCompileError, KERNEL_CONTRACT, PARTICLE_LAYOUT,
};
pub use flipbook::{Flipbook, FlipbookEnd, FlipbookFrame, FlipbookMode};
pub use graph::{
    load_mvfx, system_from_mvfx, GraphEmitter, Input, MvfxResult, Node, ParamDecl, ParamScope,
    ParamType, ParamValue, SimTarget, Stage, VfxGraph, VfxGraphError, GRAPH_VERSION,
};
pub use modules::{InputDesc, ModuleDesc, ModuleRegistry, VfxModule};
pub use params::{ParamId, VfxParamValue, MAX_USER_PARAMS};
pub use v1::{
    CompiledEmitter, CompiledSystem, EmitterDesc, EmitterMedium, EmitterModule, MeshShape,
    SpriteBlend, VfxAssetError, VfxCategory, VfxDeterminism, VfxRenderer, VfxSystem, ASSET_VERSION,
    DEFAULT_BEAM_LENGTH_S, DEFAULT_NORMAL_BEND, EMITTER_PARAMS_BYTES, EXAMPLE_EFFECT,
    MAX_EMITTER_PARTICLES, MAX_FOG_MEDIUM_DENSITY, MAX_KEYS, MAX_MATERIAL_NAME, STEP_HZ,
};
