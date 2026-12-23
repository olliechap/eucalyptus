//! The tiling gate, as a function: the check every node must pass, for this crate's tests and
//! for anyone who writes a node.
//!
//! A tiled node's output at a sample must not depend on how the region was cut into tiles.
//! [`check_tiling`] runs a graph over one region with several tile sizes, each with a fresh
//! cache, and compares every requested output bit for bit.

use euc_kernel::JobSystem;

use crate::{
    compile, CompileOptions, EvalConfig, EvalRequest, Evaluator, GenOutput, NodeRegistry, PinData,
    ProcCache, ProcError, ProcGraph,
};

/// Why a graph failed the gate.
#[derive(Debug, Clone, PartialEq)]
pub enum GateFailure {
    /// The graph did not compile or a run failed.
    Run { tile_size_m: f32, error: ProcError },
    /// An output differs between two tile sizes.
    Differs {
        pin: String,
        tile_size_m: f32,
        reference_tile_size_m: f32,
    },
}

impl std::fmt::Display for GateFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GateFailure::Run { tile_size_m, error } => {
                write!(f, "the run with {tile_size_m} m tiles failed: {error}")
            }
            GateFailure::Differs {
                pin,
                tile_size_m,
                reference_tile_size_m,
            } => write!(
                f,
                "output {pin} differs between {tile_size_m} m tiles and {reference_tile_size_m} m tiles: a node on its way depends on the tiling (a missing halo, or a per-tile random stream)"
            ),
        }
    }
}

/// True when two pin values are the same to the bit.
pub fn same_bits(a: &PinData, b: &PinData) -> bool {
    match (a, b) {
        (PinData::Scalar(x), PinData::Scalar(y)) => x.to_bits() == y.to_bits(),
        (PinData::Heightfield(x), PinData::Heightfield(y))
        | (PinData::Mask(x), PinData::Mask(y)) => x.same_bits(y),
        (PinData::PointSet(x), PinData::PointSet(y)) => x.same_bits(y),
        (PinData::Placements(x), PinData::Placements(y)) => x.same_bits(y),
        (PinData::SplineSet(x), PinData::SplineSet(y)) => x.same_bits(y),
        (PinData::CityLayout(x), PinData::CityLayout(y)) => x.same_bits(y),
        (x, y) => x == y,
    }
}

/// Runs `graph` over `request` once per entry of `tile_sizes_m`, each with a fresh cache, and
/// checks that every output of every run equals the first run's, bit for bit. Returns the
/// first run's output. Give at least two sizes, one of them larger than the region.
pub fn check_tiling(
    registry: &NodeRegistry,
    jobs: &JobSystem,
    graph: &ProcGraph,
    options: &CompileOptions,
    request: &EvalRequest,
    tile_sizes_m: &[f32],
) -> Result<GenOutput, GateFailure> {
    let mut reference: Option<(f32, GenOutput)> = None;
    for &tile_size_m in tile_sizes_m {
        let run = compile(graph, registry, options).and_then(|compiled| {
            Evaluator::new(registry, ProcCache::new(), EvalConfig { tile_size_m })
                .evaluate(jobs, &compiled, request)
        });
        let output = run.map_err(|error| GateFailure::Run { tile_size_m, error })?;
        match &reference {
            None => reference = Some((tile_size_m, output)),
            Some((reference_tile_size_m, first)) => {
                for ((pin, a), (_, b)) in first.outputs.iter().zip(&output.outputs) {
                    if !same_bits(a, b) {
                        return Err(GateFailure::Differs {
                            pin: pin.to_string(),
                            tile_size_m,
                            reference_tile_size_m: *reference_tile_size_m,
                        });
                    }
                }
            }
        }
    }
    reference.map(|(_, output)| output).ok_or(GateFailure::Run {
        tile_size_m: 0.0,
        error: ProcError::EmptyRegion,
    })
}
