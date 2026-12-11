//! `euc_nav_world`: navigation in a streamed world. A cell's nav tiles are cooked as one
//! `"nav"` payload; world partition streams it with the cell, and the tiles go into the
//! world's navmesh when the cell activates and leave when it goes (NAV-07).
//!
//! - [`NavCellLayout`] says how a world's leaf cells divide into nav tiles: which tile keys a
//!   cell owns and where its bake starts. Keys count from the world's corner, so the tiles
//!   of neighbouring cells are neighbours in the [`euc_nav::NavMesh`], which stitches them
//!   like any two tiles.
//! - [`NavCellData`] is a cell's cooked tiles and their payload format (magic `MNVC`).
//! - [`NavTileKind`] is the payload kind, and [`StreamedNavMesh`] the world resource it
//!   keeps: the navmesh and the tiles each active cell put in it. [`NavMemory`] reads
//!   navigation's resident CPU bytes: the kind's arena bytes and its heap charge (NAV-20).
//!
//! - [`LaneChunkKind`] is the `"lane"` payload kind (NAV-16): a cell's `.mlane` chunk goes
//!   into the world's [`StreamedLaneGraph`] while the cell is active, joined by lane key to
//!   the chunks of the cells around it, and a data layer's chunk (a road closure) stands in
//!   for the cell's while the layer is on. [`LaneCellLayout`] names a cell's chunk and the
//!   cells its cook reads (`euc_nav_build::cook_lane_cell`).
//!
//! This crate exists so that `euc_nav` stays free of the world crates: 2D games use its grid
//! paths and link no 3D world. It never bakes. A world's cook gathers a cell's geometry with
//! [`NavCellLayout::bake_bounds`], bakes it with `euc_nav_build::bake_block` from
//! [`NavCellLayout::cell_origin`] and [`NavCellLayout::key_base`], and writes
//! [`NavCellData::encode`].

#![forbid(unsafe_code)]

mod kind;
mod lane;
mod layout;
mod payload;

pub use kind::{register_payload_kind, NavMemory, NavTileKind, StreamedNavMesh, NAV_KIND};
pub use lane::{
    register_lane_payload_kind, LaneCellLayout, LaneChunkKind, StreamedLaneGraph, LANE_KIND,
};
pub use layout::NavCellLayout;
pub use payload::{NavCellData, NAV_CELL_MAGIC, NAV_CELL_VERSION};
