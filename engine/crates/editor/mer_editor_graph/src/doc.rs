//! The common graph form every domain maps to, and its reflected [`Value`] codec.
//!
//! An open graph asset lives in the shell's store as one [`Value`] in this form, so every edit
//! is a [`mer_reflect::Patch`] at a fixed path (`/nodes/3/params/alpha`) inside a transaction.
//! The form follows the spec's common header: `graph_version`, `domain`, `nodes` (`id`, `kind`,
//! `pos`, `params`, `defaults`, `comment`, `graph`), `links`, `comments`, `subgraphs`, and the
//! domain's own sections in `extra`.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use mer_reflect::{Path, Value};

use crate::json::empty;
use crate::types::{GraphDomain, GraphError, Link, NodeId, PinRef};

/// The common form's version.
pub const GRAPH_VERSION: u32 = 1;

/// The id of the top graph. Subgraphs (state machines) have their own ids.
pub const TOP: &str = "";

/// The editor's reroute node kind. Domains never see it: exporting folds reroutes into
/// direct links and the reroutes are kept in the file's `editor` section.
pub const REROUTE: &str = "graph.reroute";

/// Ids are below this, so JSON readers keep them exact.
pub const MAX_ID: u64 = (1 << 53) - 1;

/// One node.
#[derive(Clone, Debug, PartialEq)]
pub struct DocNode {
    pub id: NodeId,
    pub kind: String,
    pub pos: [f32; 2],
    /// The node's settings, edited inline: a struct, or `Unit` for none.
    pub params: Value,
    /// Values for unlinked input pins, by pin name: a struct.
    pub defaults: Value,
    pub comment: String,
    /// The subgraph it is in; [`TOP`] for the top graph.
    pub graph: String,
}

impl DocNode {
    pub fn new(id: NodeId, kind: impl Into<String>, pos: [f32; 2]) -> Self {
        Self {
            id,
            kind: kind.into(),
            pos,
            params: Value::Unit,
            defaults: empty(),
            comment: String::new(),
            graph: TOP.into(),
        }
    }

    pub fn with_params(mut self, params: Value) -> Self {
        self.params = params;
        self
    }

    pub fn in_graph(mut self, graph: impl Into<String>) -> Self {
        self.graph = graph.into();
        self
    }

    /// A parameter field by name.
    pub fn param(&self, name: &str) -> Option<&Value> {
        self.params.field(name)
    }
}

/// One link. Links are identified by their four ends; `params` holds data some domains keep on
/// a link, such as a state machine transition's duration and conditions.
#[derive(Clone, Debug, PartialEq)]
pub struct DocLink {
    pub from: NodeId,
    pub from_pin: String,
    pub to: NodeId,
    pub to_pin: String,
    pub params: Value,
}

impl DocLink {
    pub fn new(from: NodeId, from_pin: &str, to: NodeId, to_pin: &str) -> Self {
        Self {
            from,
            from_pin: from_pin.into(),
            to,
            to_pin: to_pin.into(),
            params: Value::Unit,
        }
    }

    pub fn link(&self) -> Link {
        Link::new(self.from, &self.from_pin, self.to, &self.to_pin)
    }

    pub fn matches(&self, link: &Link) -> bool {
        self.from == link.from.node
            && self.from_pin == link.from.pin
            && self.to == link.to.node
            && self.to_pin == link.to.pin
    }
}

/// A comment box drawn behind nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct DocComment {
    pub id: NodeId,
    pub text: String,
    /// `[x, y, width, height]` in graph space.
    pub rect: [f32; 4],
    pub graph: String,
}

/// A subgraph, such as one state machine inside an animation graph.
#[derive(Clone, Debug, PartialEq)]
pub struct Subgraph {
    pub id: String,
    pub title: String,
    pub domain: GraphDomain,
}

/// A graph in the common form.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphDoc {
    pub graph_version: u32,
    pub domain: GraphDomain,
    pub nodes: Vec<DocNode>,
    pub links: Vec<DocLink>,
    pub comments: Vec<DocComment>,
    pub subgraphs: Vec<Subgraph>,
    /// The domain's own sections, such as a material's parameters.
    pub extra: Value,
}

fn bad(what: impl Into<String>) -> GraphError {
    GraphError::Format(what.into())
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value, GraphError> {
    value.field(name).ok_or_else(|| bad(format!("no `{name}`")))
}

fn text(value: &Value, name: &str) -> Result<String, GraphError> {
    match field(value, name)? {
        Value::Str(text) => Ok(text.clone()),
        other => Err(bad(format!("`{name}` is {}", other.kind_name()))),
    }
}

fn id(value: &Value, name: &str) -> Result<NodeId, GraphError> {
    match field(value, name)? {
        Value::I64(v) => Ok(NodeId(*v as u64)),
        Value::I32(v) => Ok(NodeId(*v as u64)),
        other => Err(bad(format!("`{name}` is {}", other.kind_name()))),
    }
}

fn floats<const N: usize>(value: &Value, name: &str) -> Result<[f32; N], GraphError> {
    let Value::List(items) = field(value, name)? else {
        return Err(bad(format!("`{name}` is not a list")));
    };
    if items.len() != N {
        return Err(bad(format!("`{name}` needs {N} numbers")));
    }
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item
            .as_f64()
            .ok_or_else(|| bad(format!("`{name}` holds {}", item.kind_name())))?
            as f32;
    }
    Ok(out)
}

fn list<'a>(value: &'a Value, name: &str) -> Result<&'a [Value], GraphError> {
    match field(value, name)? {
        Value::List(items) => Ok(items),
        other => Err(bad(format!("`{name}` is {}", other.kind_name()))),
    }
}

fn st(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Struct {
        name: name.into(),
        fields: fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    }
}

fn float_list(values: &[f32]) -> Value {
    Value::List(values.iter().map(|v| Value::F32(*v)).collect())
}

pub(crate) fn id_value(id: NodeId) -> Value {
    Value::I64(id.0 as i64)
}

impl DocNode {
    pub fn to_value(&self) -> Value {
        st(
            "Node",
            vec![
                ("id", id_value(self.id)),
                ("kind", Value::Str(self.kind.clone())),
                ("pos", float_list(&self.pos)),
                ("params", self.params.clone()),
                ("defaults", self.defaults.clone()),
                ("comment", Value::Str(self.comment.clone())),
                ("graph", Value::Str(self.graph.clone())),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Result<Self, GraphError> {
        Ok(Self {
            id: id(value, "id")?,
            kind: text(value, "kind")?,
            pos: floats(value, "pos")?,
            params: field(value, "params")?.clone(),
            defaults: value.field("defaults").cloned().unwrap_or_else(empty),
            comment: value
                .field("comment")
                .and_then(|v| match v {
                    Value::Str(text) => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
            graph: value
                .field("graph")
                .and_then(|v| match v {
                    Value::Str(text) => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
        })
    }
}

impl DocLink {
    pub fn to_value(&self) -> Value {
        st(
            "Link",
            vec![
                ("from", id_value(self.from)),
                ("from_pin", Value::Str(self.from_pin.clone())),
                ("to", id_value(self.to)),
                ("to_pin", Value::Str(self.to_pin.clone())),
                ("params", self.params.clone()),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Result<Self, GraphError> {
        Ok(Self {
            from: id(value, "from")?,
            from_pin: text(value, "from_pin")?,
            to: id(value, "to")?,
            to_pin: text(value, "to_pin")?,
            params: value.field("params").cloned().unwrap_or(Value::Unit),
        })
    }
}

impl DocComment {
    pub fn to_value(&self) -> Value {
        st(
            "Comment",
            vec![
                ("id", id_value(self.id)),
                ("text", Value::Str(self.text.clone())),
                ("rect", float_list(&self.rect)),
                ("graph", Value::Str(self.graph.clone())),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Result<Self, GraphError> {
        Ok(Self {
            id: id(value, "id")?,
            text: text(value, "text")?,
            rect: floats(value, "rect")?,
            graph: text(value, "graph").unwrap_or_default(),
        })
    }
}

impl Subgraph {
    pub fn to_value(&self) -> Value {
        st(
            "Subgraph",
            vec![
                ("id", Value::Str(self.id.clone())),
                ("title", Value::Str(self.title.clone())),
                ("domain", Value::Str(self.domain.as_str().into())),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Result<Self, GraphError> {
        let domain = text(value, "domain")?;
        Ok(Self {
            id: text(value, "id")?,
            title: text(value, "title")?,
            domain: GraphDomain::parse(&domain).ok_or(GraphError::UnknownDomain(domain))?,
        })
    }
}

impl GraphDoc {
    pub fn new(domain: GraphDomain) -> Self {
        Self {
            graph_version: GRAPH_VERSION,
            domain,
            nodes: Vec::new(),
            links: Vec::new(),
            comments: Vec::new(),
            subgraphs: Vec::new(),
            extra: Value::Unit,
        }
    }

    pub fn to_value(&self) -> Value {
        st(
            "GraphDoc",
            vec![
                ("graph_version", Value::I64(i64::from(self.graph_version))),
                ("domain", Value::Str(self.domain.as_str().into())),
                (
                    "nodes",
                    Value::List(self.nodes.iter().map(DocNode::to_value).collect()),
                ),
                (
                    "links",
                    Value::List(self.links.iter().map(DocLink::to_value).collect()),
                ),
                (
                    "comments",
                    Value::List(self.comments.iter().map(DocComment::to_value).collect()),
                ),
                (
                    "subgraphs",
                    Value::List(self.subgraphs.iter().map(Subgraph::to_value).collect()),
                ),
                ("extra", self.extra.clone()),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Result<Self, GraphError> {
        if matches!(value, Value::Unit) {
            return Err(bad("the graph is not open"));
        }
        let version = match field(value, "graph_version")? {
            Value::I64(v) => *v,
            Value::I32(v) => i64::from(*v),
            other => return Err(bad(format!("`graph_version` is {}", other.kind_name()))),
        };
        if version > i64::from(GRAPH_VERSION) || version < 1 {
            return Err(bad(format!(
                "graph version {version}; this build reads {GRAPH_VERSION}"
            )));
        }
        let domain = text(value, "domain")?;
        Ok(Self {
            graph_version: version as u32,
            domain: GraphDomain::parse(&domain).ok_or(GraphError::UnknownDomain(domain))?,
            nodes: list(value, "nodes")?
                .iter()
                .map(DocNode::from_value)
                .collect::<Result<_, _>>()?,
            links: list(value, "links")?
                .iter()
                .map(DocLink::from_value)
                .collect::<Result<_, _>>()?,
            comments: list(value, "comments")?
                .iter()
                .map(DocComment::from_value)
                .collect::<Result<_, _>>()?,
            subgraphs: list(value, "subgraphs")?
                .iter()
                .map(Subgraph::from_value)
                .collect::<Result<_, _>>()?,
            extra: value.field("extra").cloned().unwrap_or(Value::Unit),
        })
    }

    pub fn node(&self, id: NodeId) -> Option<&DocNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_index(&self, id: NodeId) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }

    pub fn link_index(&self, link: &Link) -> Option<usize> {
        self.links.iter().position(|l| l.matches(link))
    }

    pub fn comment_index(&self, id: NodeId) -> Option<usize> {
        self.comments.iter().position(|c| c.id == id)
    }

    /// Links into an input pin.
    pub fn links_into<'a>(&'a self, pin: &'a PinRef) -> impl Iterator<Item = &'a DocLink> + 'a {
        self.links
            .iter()
            .filter(move |l| l.to == pin.node && l.to_pin == pin.pin)
    }

    /// The domain of a subgraph: the document's own for [`TOP`].
    pub fn graph_domain(&self, graph: &str) -> GraphDomain {
        if graph == TOP {
            return self.domain;
        }
        self.subgraphs
            .iter()
            .find(|s| s.id == graph)
            .map_or(self.domain, |s| s.domain)
    }

    /// The nodes in one subgraph.
    pub fn nodes_in<'a>(&'a self, graph: &'a str) -> impl Iterator<Item = &'a DocNode> + 'a {
        self.nodes.iter().filter(move |n| n.graph == graph)
    }

    /// Every id nodes and comments use.
    pub fn used_ids(&self) -> BTreeSet<u64> {
        self.nodes
            .iter()
            .map(|n| n.id.0)
            .chain(self.comments.iter().map(|c| c.id.0))
            .collect()
    }

    /// A new random id no node or comment in this graph has.
    pub fn fresh_id(&self) -> NodeId {
        fresh_id(&self.used_ids())
    }

    /// Where a node's value sits in the document.
    pub fn node_path(index: usize) -> Path {
        Path::root().field("nodes").index(index as u32)
    }

    /// Node ids by index, for quick lookups while building patches.
    pub fn index(&self) -> BTreeMap<NodeId, usize> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (node.id, at))
            .collect()
    }
}

/// A random id below [`MAX_ID`] that is not in `used`.
pub fn fresh_id(used: &BTreeSet<u64>) -> NodeId {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    loop {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            hasher.write_u128(now.as_nanos());
        }
        let id = hasher.finish() & MAX_ID;
        if id != 0 && !used.contains(&id) {
            return NodeId(id);
        }
    }
}

/// A stable id for something a domain names instead of numbering, such as an animation
/// graph's node `"locomotion"`: the same name gives the same id on every load.
pub fn named_id(scope: &str, name: &str) -> NodeId {
    // FNV-1a, so ids do not change between builds or platforms.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in scope.bytes().chain([0xff]).chain(name.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    NodeId((hash & MAX_ID).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> GraphDoc {
        let mut doc = GraphDoc::new(GraphDomain::TestMath);
        doc.nodes.push(
            DocNode::new(NodeId(7), "math.constant", [10.0, 20.0])
                .with_params(crate::json::object(vec![("value", Value::F32(2.5))])),
        );
        doc.nodes
            .push(DocNode::new(NodeId(9), "math.output", [200.0, 20.0]));
        doc.links
            .push(DocLink::new(NodeId(7), "value", NodeId(9), "result"));
        doc.comments.push(DocComment {
            id: NodeId(11),
            text: "Inputs".into(),
            rect: [0.0, 0.0, 100.0, 80.0],
            graph: TOP.into(),
        });
        doc
    }

    #[test]
    fn the_value_form_round_trips() {
        let doc = sample();
        let value = doc.to_value();
        assert_eq!(GraphDoc::from_value(&value).unwrap(), doc);
        let path = Path::parse("/nodes/0/params/value").unwrap();
        assert_eq!(path.get(&value), Some(&Value::F32(2.5)));
    }

    #[test]
    fn bad_values_are_errors_not_panics() {
        assert!(GraphDoc::from_value(&Value::Unit).is_err());
        assert!(GraphDoc::from_value(&Value::I32(3)).is_err());
        let mut value = sample().to_value();
        if let Value::Struct { fields, .. } = &mut value {
            fields[0].1 = Value::I64(99);
        }
        assert!(GraphDoc::from_value(&value).is_err(), "a newer version");
    }

    #[test]
    fn fresh_ids_are_new_and_json_safe() {
        let doc = sample();
        let mut used = doc.used_ids();
        for _ in 0..1000 {
            let id = fresh_id(&used);
            assert!(id.0 <= MAX_ID && id.0 != 0);
            assert!(used.insert(id.0), "never reused");
        }
        assert_eq!(named_id("m", "idle"), named_id("m", "idle"));
        assert_ne!(named_id("m", "idle"), named_id("n", "idle"));
    }
}
