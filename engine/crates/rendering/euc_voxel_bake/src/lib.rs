//! `euc_voxel_bake`: the voxel module's bake side (VOX-06).
//!
//! A bake file ([`VoxelBakeSpec`], `<name>.voxbake.ron`) names a colour image, where the heights
//! come from (the image's alpha, or a channel of a second image) and how the field is cut and
//! meshed. The bake turns it into one baked file, `<name>.voxbaked` beside the bake file: every
//! chunk's meshes at every LOD level, the atlas with the field's texels and each level's
//! averages, and the heights ([`euc_voxel::BakedVoxels`], `MVXB`), which a game loads with
//! `euc_voxel` alone and no meshing, and then edits and paints as any chunked field.
//!
//! The bake is a Strict cook step ([`BAKE_STEP`]): keyed on the bake file in its canonical form
//! and the images' bytes, cached in the derived-data cache, with the chunks meshed on the cook's
//! workers and joined in order, so the bytes are the same on every machine and worker count.
//! [`VoxelBaker`] runs it on a step runner; [`VoxelBakeGenerator`] is one of the asset
//! pipeline's source generators (PROC-22), so every cook bakes every bake file first, writes the
//! baked file only when its bytes changed, and records each version with its provenance.
//!
//! Tools and the cook farm link this crate; a game never does.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod bake;
mod generator;
mod spec;

#[cfg(feature = "tools")]
pub use agent_surface::{VoxelSurface, MAX_JSON_EDITS, MAX_PREVIEW_BYTES, MAX_VOXEL_FILE_BYTES};
pub use bake::{BakedFile, VoxelBaker, BAKE_STEP, BAKE_STEP_VERSION};
pub use generator::{VoxelBakeGenerator, BAKED_TYPE, GENERATOR_NAME, NO_LICENCE};
pub use spec::{Channel, HeightSource, VoxelBakeSpec, BAKED_EXTENSION, BAKE_EXTENSION};

/// Why a bake was refused.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum VoxelBakeError {
    /// The bake file does not read, or names something impossible.
    #[error("bake file: {0}")]
    Spec(String),
    /// A file the bake reads is missing.
    #[error("input file: {0}")]
    Input(String),
    /// The cook step failed: a content error with its reason (an image that does not decode or
    /// fit), a cache error, or two cooks that did not agree.
    #[error("bake step: {0}")]
    Step(String),
}
