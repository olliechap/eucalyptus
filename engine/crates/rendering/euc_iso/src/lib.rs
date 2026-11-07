//! Isometric and dimetric pixel rendering for 2D games drawn from a fixed projected camera.
//!
//! The ground is still a plane: movement, collision and pathing stay in the top-down crates
//! (`euc_tilemap`, `euc_gameplay_topdown`). This crate projects the world to canvas pixels and
//! back ([`IsoProjection`], [`IsoCamera`]). Module spec: `docs/game-engine/modules/rendering/iso.md`.

#![forbid(unsafe_code)]

mod projection;

pub use projection::{IsoBasis, IsoCamera, IsoProjection, MIN_PITCH};

#[cfg(test)]
mod tests;
