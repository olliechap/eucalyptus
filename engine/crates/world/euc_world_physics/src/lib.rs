//! `euc_world_physics`: static colliders in a streamed world (PHYS-06c). A cell's static
//! colliders are cooked as one `"static_colliders"` payload (`euc_world_cook`); world partition
//! streams it with the cell, and the colliders are in the session's
//! [`PhysicsWorld`](euc_physics::PhysicsWorld) while the cell is active.
//!
//! - [`StaticCollidersKind`] is the payload kind; [`register_static_colliders`] registers it.
//!   It decodes and prepares a payload on a background job, so the tick thread only inserts.
//! - [`grid_for`] is the physics region grid that fits a world's cells, and
//!   [`align_regions`] puts it in a [`PhysicsWorldDesc`].
//! - [`StreamedColliders`] is the world resource that says what each active cell has in physics.
//!
//! This crate exists so that physics stays free of the world crates and `euc_world` of physics.
//! It never cooks.

#![forbid(unsafe_code)]

mod kind;
mod split;

pub use euc_world::STATIC_COLLIDERS_KIND;
pub use kind::{register_static_colliders, StaticCollidersKind, StreamedColliders};
pub use split::MAX_REGION_M;

use euc_physics::{PhysicsError, PhysicsWorldDesc, RegionGrid};
use euc_world::GridDesc;

/// Why a world's cells and physics regions do not fit.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum WorldPhysicsError {
    #[error(
        "a physics region of {region_size_m} m is not a whole number of {leaf_size_m} m cells"
    )]
    RegionNotWholeCells {
        region_size_m: f64,
        leaf_size_m: f64,
    },
    #[error(
        "a physics region of {0} m is too wide for streamed colliders; the most is {MAX_REGION_M} m"
    )]
    RegionTooWide(f64),
    #[error(transparent)]
    Physics(#[from] PhysicsError),
}

/// The physics region grid for a world laid out as `grid`: regions `region_size_m` wide,
/// counted from the world's low corner, so every leaf cell lies in exactly one region. A size
/// that is not a whole number of leaf cells is refused, as is one over
/// [`MAX_REGION_M`], which is less than a world with nothing streamed may use.
///
/// A cell of a higher level can be larger than a region. Its colliders then go to the region
/// each one's middle is in.
pub fn grid_for(grid: &GridDesc, region_size_m: f64) -> Result<RegionGrid, WorldPhysicsError> {
    let cells = region_size_m / grid.leaf_size_m;
    // Whole both ways: the division alone could round to a whole number.
    if !(cells >= 1.0 && cells.fract() == 0.0 && cells * grid.leaf_size_m == region_size_m) {
        return Err(WorldPhysicsError::RegionNotWholeCells {
            region_size_m,
            leaf_size_m: grid.leaf_size_m,
        });
    }
    if region_size_m > MAX_REGION_M {
        return Err(WorldPhysicsError::RegionTooWide(region_size_m));
    }
    let mut anchor = grid.world_bounds().min;
    // A region's frame is at its anchor's height: the ground's, not the bottom of the world.
    anchor.0.y = 0.0;
    Ok(RegionGrid::new(anchor, region_size_m)?)
}

/// Gives `desc` the region grid that fits `grid`, at its own `region_size_m`
/// (`physics.region_size_m`): what a session whose world is partitioned does before it makes
/// its physics world.
pub fn align_regions(
    desc: &mut PhysicsWorldDesc,
    grid: &GridDesc,
) -> Result<(), WorldPhysicsError> {
    desc.regions = Some(grid_for(grid, desc.region_size_m)?);
    Ok(())
}
