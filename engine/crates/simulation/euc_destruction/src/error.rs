//! Errors (destruction spec, Public API sketch).

use crate::types::{BondId, NodeId};

/// What can go wrong with destruction data.
///
/// The spec's `UnknownInstance`, `NotResident` and `StateMismatch` join with the code that can
/// first report them: the runtime (DEST-04) and the log and cell state (DEST-08 and v2).
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum DestructionError {
    /// A bond id past the end of the graph's bond table.
    #[error("bond {0:?} out of range for asset")]
    BadBond(BondId),
    /// A node id past the end of the graph's node table.
    #[error("node {0:?} out of range for support graph")]
    BadNode(NodeId),
    /// A support graph that cannot be used. The text names the node or bond and what is wrong.
    #[error("invalid support graph: {0}")]
    InvalidGraph(String),
    /// A broken-bond set sized for a graph with a different number of bonds.
    #[error("broken-bond set holds {found} bonds, graph has {expected}")]
    BondSetMismatch {
        /// The graph's bond count.
        expected: u32,
        /// The set's bond count.
        found: u32,
    },
}
