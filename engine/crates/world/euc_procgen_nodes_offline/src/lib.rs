//! `euc_procgen_nodes_offline`: the heavy nodes that run only in tools and on the cook farm.
//! A game client or server never links this crate, so a graph that uses one of its nodes is
//! `OfflineOnly` and the graph compiler rejects it at runtime.
//!
//! So far it holds erosion ([`erosion`]): `terrain.erode_thermal@1` and
//! `terrain.erode_hydraulic@1`, the CPU reference implementations. Both are stencil methods
//! run for a fixed number of iterations, so each has an exact halo and passes the tiling gate
//! like any other tiled node.

#![forbid(unsafe_code)]

pub mod erosion;

use euc_procgen::{NodeRegistry, ProcError, ProcNode};

/// Adds every offline node to `registry`. Call it once, after `euc_procgen::nodes::register`.
pub fn register(registry: &mut NodeRegistry) -> Result<(), ProcError> {
    let nodes: Vec<Box<dyn ProcNode>> = vec![
        Box::new(erosion::ThermalErosion),
        Box::new(erosion::HydraulicErosion),
    ];
    for node in nodes {
        registry.register(node)?;
    }
    Ok(())
}
