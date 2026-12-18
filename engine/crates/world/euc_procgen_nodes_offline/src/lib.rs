//! `euc_procgen_nodes_offline`: the heavy nodes that run only in tools and on the cook farm.
//! A game client or server never links this crate, so a graph that uses one of its nodes is
//! `OfflineOnly` and the graph compiler rejects it at runtime.
//!
//! It holds erosion ([`erosion`]): `terrain.erode_thermal@1` and `terrain.erode_hydraulic@1`,
//! the CPU reference implementations, both stencil methods run for a fixed number of
//! iterations, so each has an exact halo and passes the tiling gate like any other tiled node.
//! And hydrology ([`hydrology`]): `terrain.hydrology@1`, a global node that fills lakes,
//! accumulates flow and cuts rivers over the whole domain. And highways ([`highway`]):
//! `road.highway@3`, a global node that routes least-cost roads between anchor points over the
//! height field and returns them as splines.

#![forbid(unsafe_code)]

pub mod city;
pub mod erosion;
pub mod highway;
pub mod hydrology;

use euc_procgen::{NodeRegistry, ProcError, ProcNode};

/// Adds every offline node to `registry`. Call it once, after `euc_procgen::nodes::register`.
pub fn register(registry: &mut NodeRegistry) -> Result<(), ProcError> {
    let nodes: Vec<Box<dyn ProcNode>> = vec![
        Box::new(erosion::ThermalErosion),
        Box::new(erosion::HydraulicErosion),
        Box::new(hydrology::Hydrology),
        Box::new(highway::Highway),
        Box::new(city::CityLayoutNode),
    ];
    for node in nodes {
        registry.register(node)?;
    }
    Ok(())
}
