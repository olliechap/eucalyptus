//! The graph asset and its file format.
//!
//! A graph is saved as RON in a `.procgraph.ron` file, so people and agents can read and review
//! a change to it:
//!
//! ```text
//! (
//!     version: 1,
//!     mode: OfflineOnly,
//!     params: [(name: "roughness", default: Float(0.5), range: Some((0.0, 1.0)), unit: "")],
//!     nodes: [
//!         (stable_id: 1, node_type: "terrain.noise@1", params: {"gain": Exposed("roughness")}),
//!         (stable_id: 2, node_type: "terrain.terrace@1", params: {"steps": Int(6)}),
//!     ],
//!     edges: [(from: (1, "height"), to: (2, "height"))],
//!     layout: {1: (0.0, 0.0), 2: (240.0, 0.0)},
//! )
//! ```
//!
//! `layout` is where the editor drew each node. It is not part of [`ProcGraph::content_hash`],
//! so moving nodes on the canvas never invalidates a cache.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{EdgeId, NodeStableId, NodeTypeName, ParamKind, ParamValue, Params, PinRef, ProcError};

/// Where a graph may run.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum GraphMode {
    /// Tools and the cook farm only; any node may be used.
    #[default]
    OfflineOnly,
    /// May also run while a game plays, so it may hold only `runtime_allowed` nodes.
    RuntimeAllowed,
}

/// One node in a graph.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeInstance {
    /// Survives edits and seeds the node's random streams.
    pub stable_id: NodeStableId,
    /// `name@version`, as registered: `terrain.erode_hydraulic@3`.
    pub node_type: NodeTypeName,
    /// Values for the node's parameters; one it leaves out takes the node type's default.
    #[serde(default, skip_serializing_if = "Params::is_empty")]
    pub params: Params,
}

/// A connection from an output pin to an input pin.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: PinRef,
    pub to: PinRef,
}

/// A parameter the graph exposes to the editor and to agents. A node parameter written
/// `Exposed("name")` takes its value. The default's kind is the parameter's type.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExposedParam {
    pub name: String,
    pub default: ParamValue,
    /// Inclusive bounds for a number.
    #[serde(default)]
    pub range: Option<(f64, f64)>,
    #[serde(default)]
    pub unit: String,
}

/// A procedural generation graph: the asset artists and agents author.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcGraph {
    /// The file format version, [`ProcGraph::FORMAT_VERSION`] when written by this engine.
    pub version: u32,
    #[serde(default)]
    pub mode: GraphMode,
    #[serde(default)]
    pub params: Vec<ExposedParam>,
    pub nodes: Vec<NodeInstance>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    /// Editor-only: where each node sits on the canvas. Not in the content hash.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layout: BTreeMap<NodeStableId, (f32, f32)>,
}

impl Default for ProcGraph {
    fn default() -> Self {
        Self {
            version: Self::FORMAT_VERSION,
            mode: GraphMode::default(),
            params: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            layout: BTreeMap::new(),
        }
    }
}

/// A graph's content hash (BLAKE3): equal for two graphs that generate the same thing.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GraphHash(pub [u8; 32]);

impl fmt::Display for GraphHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for GraphHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GraphHash({self})")
    }
}

impl ProcGraph {
    /// The format this engine writes. A file with a higher version is refused.
    pub const FORMAT_VERSION: u32 = 1;
    /// The file name ending of a graph asset.
    pub const EXTENSION: &'static str = "procgraph.ron";

    /// Reads a `.procgraph.ron` file and checks its structure ([`ProcGraph::check`]). Bad
    /// input is an error, never a panic.
    pub fn from_ron(text: &str) -> Result<Self, ProcError> {
        let graph: ProcGraph =
            euc_reflect::from_ron(text).map_err(|err| ProcError::Format(err.to_string()))?;
        if graph.version == 0 || graph.version > Self::FORMAT_VERSION {
            return Err(ProcError::Format(format!(
                "version {} is not one this engine reads (it reads 1 to {})",
                graph.version,
                Self::FORMAT_VERSION
            )));
        }
        graph.check()?;
        Ok(graph)
    }

    /// The graph as a `.procgraph.ron` file: the same text for the same graph on every system.
    pub fn to_ron(&self) -> Result<String, ProcError> {
        euc_reflect::to_ron(self).map_err(|err| ProcError::Format(err.to_string()))
    }

    /// Checks what can be checked without the node registry: stable ids are unique, every edge
    /// joins nodes that exist, exposed parameters have unique names and plain values, and a
    /// node parameter that stands for an exposed parameter names one that exists. Pin names,
    /// pin types, cycles and parameter types need the node types and are the compiler's.
    ///
    /// The error is the same however the file lists nodes, edges and parameters. The checks
    /// run in this order and the first failure is returned: a repeated stable id (the lowest
    /// one); an edge to a node that is not there (the first by `(from, to)`, its source end
    /// before its target end); a repeated exposed parameter name (the lowest); an exposed
    /// parameter whose default is not a value (the first by name); node parameters by stable id, then by name. The [`EdgeId`] in
    /// an error is the edge's index in `edges` as listed.
    pub fn check(&self) -> Result<(), ProcError> {
        let mut nodes: Vec<&NodeInstance> = self.nodes.iter().collect();
        nodes.sort_by_key(|node| node.stable_id);
        if let Some(pair) = nodes
            .windows(2)
            .find(|pair| pair[0].stable_id == pair[1].stable_id)
        {
            return Err(ProcError::DuplicateNode(pair[0].stable_id));
        }
        let ids: BTreeSet<NodeStableId> = nodes.iter().map(|node| node.stable_id).collect();
        let mut edges: Vec<(&Edge, usize)> = self.edges.iter().zip(0..).collect();
        edges.sort();
        for (edge, index) in edges {
            for end in [&edge.from, &edge.to] {
                if !ids.contains(&end.node) {
                    return Err(ProcError::DanglingEdge {
                        edge: EdgeId(index as u32),
                        node: end.node,
                    });
                }
            }
        }
        let mut params: Vec<&ExposedParam> = self.params.iter().collect();
        params.sort_by(|a, b| a.name.cmp(&b.name));
        // Every repeated name before any default, so which copy is listed first never decides
        // the error.
        if let Some(pair) = params.windows(2).find(|pair| pair[0].name == pair[1].name) {
            return Err(ProcError::DuplicateParam(pair[0].name.clone()));
        }
        let exposed: BTreeSet<&str> = params.iter().map(|param| param.name.as_str()).collect();
        for param in params {
            if contains_exposed(&param.default) {
                return Err(ProcError::Param {
                    name: param.name.clone(),
                    reason: "an exposed parameter's default must be a value".into(),
                });
            }
        }
        for node in nodes {
            for (name, value) in node.params.iter() {
                check_exposed_refs(name, value, &exposed)?;
            }
        }
        Ok(())
    }

    pub fn node(&self, id: NodeStableId) -> Option<&NodeInstance> {
        self.nodes.iter().find(|node| node.stable_id == id)
    }

    pub fn exposed(&self, name: &str) -> Option<&ExposedParam> {
        self.params.iter().find(|param| param.name == name)
    }

    /// The hash of what the graph generates. The order nodes, edges and exposed parameters are
    /// listed in does not change it, and neither does `layout`; any change to a node, an edge,
    /// a parameter or the mode does.
    pub fn content_hash(&self) -> GraphHash {
        let mut canonical = self.clone();
        canonical.layout.clear();
        canonical.nodes.sort_by_key(|node| node.stable_id);
        canonical.edges.sort();
        canonical.params.sort_by(|a, b| a.name.cmp(&b.name));
        let bytes = euc_reflect::to_binary(&euc_reflect::Reflect::to_value(&canonical));
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"euc.procgraph.content.v1");
        hasher.update(&bytes);
        GraphHash(*hasher.finalize().as_bytes())
    }
}

fn contains_exposed(value: &ParamValue) -> bool {
    match value {
        ParamValue::Exposed(_) => true,
        ParamValue::List(items) => items.iter().any(contains_exposed),
        _ => false,
    }
}

fn check_exposed_refs(
    name: &str,
    value: &ParamValue,
    exposed: &BTreeSet<&str>,
) -> Result<(), ProcError> {
    match value {
        ParamValue::Exposed(target) if !exposed.contains(target.as_str()) => {
            Err(ProcError::Param {
                name: name.to_string(),
                reason: format!("the graph exposes no parameter named `{target}`"),
            })
        }
        ParamValue::List(items) => items
            .iter()
            .try_for_each(|item| check_exposed_refs(name, item, exposed)),
        _ => {
            debug_assert!(value.kind() != ParamKind::List);
            Ok(())
        }
    }
}
