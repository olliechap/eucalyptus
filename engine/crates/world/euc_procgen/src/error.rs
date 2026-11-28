//! Every way a graph, a node or a run can fail.

use crate::{EdgeId, NodeStableId, NodeTypeName, OutputElementId, PinRef, PinType};

#[derive(thiserror::Error, Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ProcError {
    #[error("node {0} not registered")]
    UnknownNode(NodeTypeName),
    #[error("type mismatch on edge {edge:?}: {expected:?} vs {found:?}")]
    PinType {
        edge: EdgeId,
        expected: PinType,
        found: PinType,
    },
    #[error("offline-only node {0} in runtime graph")]
    OfflineNodeAtRuntime(NodeTypeName),
    #[error("runtime budget exceeded after {0} us")]
    Budget(u32),
    #[error("node {node} failed: {reason}")]
    NodeFailed { node: NodeTypeName, reason: String },
    /// An anchor no road can end at (PROC-26): `anchor` is its id, `x` and `z` where it is in
    /// world metres.
    #[error("node {node}: the anchor {} at ({x}, {z}) {problem}", anchor.0)]
    Anchor {
        node: NodeTypeName,
        anchor: OutputElementId,
        x: f64,
        z: f64,
        problem: AnchorProblem,
    },
    /// The graph file is not RON this crate can read, or is from a newer engine.
    #[error("graph file: {0}")]
    Format(String),
    #[error("`{0}` is not a node type name (want `name@version`, like `terrain.noise@1`)")]
    BadNodeType(String),
    #[error("two nodes have the stable id {0}")]
    DuplicateNode(NodeStableId),
    #[error("edge {edge:?} names node {node}, which is not in the graph")]
    DanglingEdge { edge: EdgeId, node: NodeStableId },
    #[error("two exposed parameters are named `{0}`")]
    DuplicateParam(String),
    #[error("node type {0} is already registered")]
    DuplicateType(NodeTypeName),
    #[error("node type {node} declares the {what} `{name}` twice")]
    BadNodeDesc {
        node: NodeTypeName,
        what: &'static str,
        name: String,
    },
    #[error("parameter `{name}`: {reason}")]
    Param { name: String, reason: String },
    #[error("pin `{pin}`: {reason}")]
    Pin { pin: String, reason: String },
    #[error("node {node}, parameter `{name}`: {reason}")]
    NodeParam {
        node: NodeStableId,
        name: String,
        reason: String,
    },
    #[error("edge {edge:?}: node {} has no {} pin named `{}`", pin.node, if *output { "output" } else { "input" }, pin.pin)]
    UnknownPin {
        edge: EdgeId,
        pin: PinRef,
        /// True when the edge's source end is at fault, false for its target end.
        output: bool,
    },
    #[error("edge {edge:?}: input {pin} already has a source")]
    InputTaken { edge: EdgeId, pin: PinRef },
    #[error("node {node}: required input `{pin}` is not connected")]
    MissingInput { node: NodeStableId, pin: String },
    #[error("the graph has a cycle through nodes {nodes:?}")]
    Cycle { nodes: Vec<NodeStableId> },
    #[error("an offline-only graph cannot run in a game")]
    OfflineGraphAtRuntime,
    #[error("a resolution of {0} m is not a positive finite number")]
    BadResolution(f32),
    #[error("field: {0}")]
    Field(String),
    #[error("node {node} would need {samples} samples in one piece; use smaller tiles, a smaller region or a coarser resolution")]
    TooLarge { node: NodeStableId, samples: u64 },
    #[error("the requested region is empty")]
    EmptyRegion,
    #[error("the run was cancelled")]
    Cancelled,
}

/// Why a road cannot end at an anchor ([`ProcError::Anchor`]).
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AnchorProblem {
    /// The anchor stands where the avoid mask is 1.
    #[error("stands where the avoid mask is 1")]
    OnBlockedGround,
    /// No routing cell within two steps of the anchor is reached from it by a straight stretch
    /// that stays off blocked ground.
    #[error(
        "has no routing cell within two steps that a straight stretch off blocked ground reaches"
    )]
    Walled,
}
