//! The names a graph is written in: node ids, node type names, pins and edges.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ProcError;

/// A node's identity inside its graph. It survives edits: moving, re-wiring or re-ordering a
/// node keeps its id, and the id seeds the node's random streams, so adding a node never
/// changes another node's randomness. The editor picks a fresh one for each new node.
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct NodeStableId(pub u64);

impl fmt::Display for NodeStableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The index of an edge in [`ProcGraph::edges`](crate::ProcGraph::edges) as the file lists
/// them, for error reports. It is the one part of an error that follows the listing: the same
/// edge has another id when the file lists its edges in another order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct EdgeId(pub u32);

/// A node type and its version, written `name@version`: `terrain.noise@1`. The version is part
/// of every cache key, so a node whose output changes bumps it and no stale result is reused.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NodeTypeName {
    name: String,
    version: u32,
}

impl NodeTypeName {
    /// `name` is lower-case words joined by `.` or `_` (`terrain.erode_hydraulic`).
    pub fn new(name: &str, version: u32) -> Result<Self, ProcError> {
        let well_formed = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_')
            && !name.starts_with('.')
            && !name.ends_with('.')
            && !name.contains("..");
        if !well_formed {
            return Err(ProcError::BadNodeType(format!("{name}@{version}")));
        }
        Ok(Self {
            name: name.to_string(),
            version,
        })
    }

    /// Parses `name@version`.
    pub fn parse(text: &str) -> Result<Self, ProcError> {
        let bad = || ProcError::BadNodeType(text.to_string());
        let (name, version) = text.split_once('@').ok_or_else(bad)?;
        // `u32::from_str` takes a leading `+`, which would give one type two spellings.
        if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let version = version.parse().map_err(|_| bad())?;
        Self::new(name, version).map_err(|_| bad())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    /// The part of the name before the first `.`: `terrain` for `terrain.noise`.
    pub fn namespace(&self) -> &str {
        self.name.split('.').next().unwrap_or(&self.name)
    }
}

impl fmt::Display for NodeTypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.name, self.version)
    }
}

impl TryFrom<String> for NodeTypeName {
    type Error = ProcError;

    fn try_from(text: String) -> Result<Self, ProcError> {
        Self::parse(&text)
    }
}

impl From<NodeTypeName> for String {
    fn from(name: NodeTypeName) -> String {
        name.to_string()
    }
}

/// One pin of one node. In a graph file it is the pair `(node, "pin")`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(from = "(NodeStableId, String)", into = "(NodeStableId, String)")]
pub struct PinRef {
    pub node: NodeStableId,
    pub pin: String,
}

impl PinRef {
    pub fn new(node: NodeStableId, pin: &str) -> Self {
        Self {
            node,
            pin: pin.to_string(),
        }
    }
}

impl From<(NodeStableId, String)> for PinRef {
    fn from((node, pin): (NodeStableId, String)) -> Self {
        Self { node, pin }
    }
}

impl From<PinRef> for (NodeStableId, String) {
    fn from(pin: PinRef) -> Self {
        (pin.node, pin.pin)
    }
}

impl fmt::Display for PinRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.node, self.pin)
    }
}
