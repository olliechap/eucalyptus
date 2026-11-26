//! The built-in node library. Every node here may run in a game as well as in a bake; the
//! heavy cook-only nodes are in `euc_procgen_nodes_offline`.
//!
//! | Node | Inputs | Output | What it does |
//! |---|---|---|---|
//! | `terrain.noise@1`, `mask.noise@1` | — | height, mask | fBm, ridged or billow noise, optionally domain-warped |
//! | `terrain.constant@1`, `mask.constant@1` | — | height, mask | One value everywhere |
//! | `terrain.remap@1`, `mask.remap@1`, `mask.from_height@1`, `terrain.from_mask@1` | one field | height or mask | Maps an input range to an output range |
//! | `terrain.blend@1`, `mask.blend@1` | `a`, `b`, optional `mask` | height, mask | Lerp, add, subtract, multiply, min or max |
//! | `terrain.terrace@1` | height | height | Steps of a fixed height |
//! | `mask.slope@1` | height | mask | Steepness between two angles |
//! | `mask.curvature@1` | height | mask | Ridges and valleys |
//! | `mask.distance@1` | mask | mask | Falloff with distance from where a mask is set |
//! | `climate.temperature@1` | height | mask | Temperature from altitude and latitude |
//! | `climate.moisture@1` | optional `water`, `rain`, `height` | mask | Moisture from nearby water, rain and altitude |
//! | `biome.classify@1` | `temperature`, `moisture`, optional `slope`, `water` | `biome` | A biome index per sample from a Whittaker-style table |
//! | `biome.weight@1` | `biome` | mask | 1 where the biome map holds one index |
//! | `scatter.poisson@1` | optional `density`, `exclude` masks, `avoid` points | `points` | Points no closer than a spacing, thinned by masks |
//! | `scatter.filter@1` | `points`, `mask` | `points` | Keeps the points a mask allows |
//! | `scatter.exclude@1` | `points`, `other` | `points` | Drops points near another set's |
//! | `scatter.merge@1` | `a`, `b` | `points` | Two sets as one |
//! | `scatter.place@1` | `points`, optional `height` | `placements` | Points as named things on the ground |
//! | `points.anchors@1` | — | `points` | Points a designer places by hand, such as the towns highways join |
//! | `source.height@1`, `source.mask@1` | — | height, mask | An authored raster (a painted mask, a stamp) read from the run's sources by content path and hash |
//! | `mask.splines@1` | `splines` | mask | 1 under roads, rivers or rail, with a falloff beside them |

pub mod climate;
mod fieldops;
mod masks;
mod noise;
pub mod roads;
pub mod scatter;
mod source;

use std::sync::Arc;

use crate::{
    Field, NodeOutputs, NodeRegistry, NodeTypeName, PinData, PinType, ProcError, ProcNode,
};

/// Adds every built-in node to `registry`.
pub fn register(registry: &mut NodeRegistry) -> Result<(), ProcError> {
    let nodes: Vec<Box<dyn ProcNode>> = vec![
        Box::new(noise::Noise { mask: false }),
        Box::new(noise::Noise { mask: true }),
        Box::new(fieldops::Constant { mask: false }),
        Box::new(fieldops::Constant { mask: true }),
        Box::new(fieldops::Remap::TERRAIN),
        Box::new(fieldops::Remap::MASK),
        Box::new(fieldops::Remap::FROM_HEIGHT),
        Box::new(fieldops::Remap::FROM_MASK),
        Box::new(fieldops::Blend { mask: false }),
        Box::new(fieldops::Blend { mask: true }),
        Box::new(fieldops::Terrace),
        Box::new(masks::Slope),
        Box::new(masks::Curvature),
        Box::new(masks::Distance),
        Box::new(climate::Temperature),
        Box::new(climate::Moisture),
        Box::new(climate::Classify),
        Box::new(climate::Weight),
        Box::new(scatter::Poisson),
        Box::new(scatter::Filter),
        Box::new(scatter::Exclude),
        Box::new(scatter::Merge),
        Box::new(scatter::Place),
        Box::new(roads::Anchors),
        Box::new(roads::SplineMask),
        Box::new(source::Source { mask: false }),
        Box::new(source::Source { mask: true }),
    ];
    for node in nodes {
        registry.register(node)?;
    }
    Ok(())
}

/// The name of a built-in node type; the names in this module are all well formed.
pub(crate) fn type_name(name: &str, version: u32) -> NodeTypeName {
    NodeTypeName::new(name, version).expect("built-in node names are well formed")
}

/// The pin name and type of a field of one kind: `height` or `mask`.
pub(crate) fn field_pin(mask: bool) -> (&'static str, PinType) {
    if mask {
        ("mask", PinType::Mask)
    } else {
        ("height", PinType::Heightfield)
    }
}

/// One output pin holding `field` as a height field or a mask.
pub(crate) fn field_output(mask: bool, field: Field) -> NodeOutputs {
    let field = Arc::new(field);
    let (pin, _) = field_pin(mask);
    NodeOutputs::new().with(
        pin,
        if mask {
            PinData::Mask(field)
        } else {
            PinData::Heightfield(field)
        },
    )
}

/// A text parameter that must be one of `options`; returns its index.
pub(crate) fn choice(name: &str, value: &str, options: &[&str]) -> Result<usize, ProcError> {
    options
        .iter()
        .position(|option| *option == value)
        .ok_or_else(|| ProcError::Param {
            name: name.to_string(),
            reason: format!("`{value}` is not one of {}", options.join(", ")),
        })
}
