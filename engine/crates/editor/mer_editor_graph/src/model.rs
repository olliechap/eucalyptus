//! The domain adapter trait, the [`GraphModel`] trait and [`Graph`], the one model every
//! adapter's documents are edited through.
//!
//! Adapters supply what differs per domain: the node catalogue (built from the domain crate's
//! node types), pins, link rules and implicit conversions, validation, and reading and writing
//! the domain's file. Everything else (edits as patches, link checks, cycle checks, reroutes,
//! comments and the compact text form) is shared here, so a new domain is mostly its catalogue.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mer_reflect::{Patch, PatchOp, Path, PathSeg, Value};

use crate::doc::{DocComment, DocLink, DocNode, GraphDoc, Subgraph, REROUTE, TOP};
use crate::types::{
    Compat, GraphDiagnostic, GraphDomain, GraphError, GraphStyle, Link, NodeDesc, NodeId,
    NodeKindId, NodePins, PinDesc, PinDir, PinRef, PinType, PreviewKind, Severity,
};

/// What each graph domain provides. Registered with [`crate::register_domain`].
pub trait GraphDomainAdapter: Send + Sync + 'static {
    /// The domain of a document's top graph.
    fn domain(&self) -> GraphDomain;
    /// Every domain its documents use, the top one first: an animation graph also holds
    /// state machines.
    fn domains(&self) -> Vec<GraphDomain> {
        vec![self.domain()]
    }
    /// File extensions it opens, without the dot.
    fn extensions(&self) -> &'static [&'static str];
    /// True when it reads this file text. Material and script graphs share `.mgraph`.
    fn sniff(&self, _text: &str) -> bool {
        true
    }
    /// The node kinds, built from the domain crate's node types.
    fn catalogue(&self) -> &[NodeDesc];
    /// A node's pins. The default takes them from the node's catalogue entry.
    fn pins(&self, _doc: &GraphDoc, node: &DocNode) -> Option<NodePins> {
        let desc = self.catalogue().iter().find(|d| d.kind == node.kind)?;
        Some(NodePins {
            inputs: desc.inputs.clone(),
            outputs: desc.outputs.clone(),
        })
    }
    /// The title a node shows: its kind's title unless the domain names nodes.
    fn node_title(&self, node: &DocNode) -> String {
        self.catalogue()
            .iter()
            .find(|d| d.kind == node.kind)
            .map_or_else(|| node.kind.clone(), |d| d.title.clone())
    }
    /// The conversion node kind that turns `from` into `to`, where the domain has one.
    fn conversion(
        &self,
        _domain: GraphDomain,
        _from: &PinType,
        _to: &PinType,
    ) -> Option<NodeKindId> {
        None
    }
    /// Whether an output of type `from` can feed an input of type `to`.
    fn compat(&self, domain: GraphDomain, from: &PinType, to: &PinType) -> Compat {
        if to.accepts(from) {
            return Compat::Ok;
        }
        match self.conversion(domain, from, to) {
            Some(kind) => Compat::Convert(kind),
            None => Compat::Incompatible(format!("{} does not fit {}", from.name(), to.name())),
        }
    }
    /// True when links may form loops, as in state machines.
    fn allows_cycles(&self, domain: GraphDomain) -> bool {
        domain.style() == GraphStyle::StateMachine
    }
    /// True when a node may link to itself, as a state's transition back to itself.
    fn allows_self_links(&self, domain: GraphDomain) -> bool {
        domain.style() == GraphStyle::StateMachine
    }
    /// True when reroute points may sit on its wires.
    fn allows_reroutes(&self, domain: GraphDomain) -> bool {
        domain.style() == GraphStyle::Dataflow
    }
    /// Checks a node's parameters still make a valid domain node, after an edit.
    fn check_node(&self, _node: &DocNode) -> Result<(), String> {
        Ok(())
    }
    /// The subgraph a node opens on double click, such as a state machine node's states. The
    /// page adds it to the document first when the document does not have it yet.
    fn opens(&self, _doc: &GraphDoc, _node: &DocNode) -> Option<Subgraph> {
        None
    }
    /// The nodes a new subgraph of `domain` starts with, such as a state machine's entry.
    fn subgraph_starter(&self, _domain: GraphDomain) -> Vec<(NodeKindId, [f32; 2])> {
        Vec::new()
    }
    /// The parameters a new node of `desc`'s kind starts with in `doc`. Domains that name
    /// their nodes give each new node a name no other node has.
    fn fresh_params(&self, _doc: &GraphDoc, desc: &NodeDesc) -> Value {
        desc.params.clone()
    }
    /// Checks a link's parameters still make a valid domain link, after an edit.
    fn check_link(&self, _domain: GraphDomain, _params: &Value) -> Result<(), String> {
        Ok(())
    }
    /// The values a text or enum parameter may take, for a drop-down. Empty for free text.
    fn param_choices(&self, _doc: &GraphDoc, _node: &DocNode, _param: &str) -> Vec<String> {
        Vec::new()
    }
    /// The parameters a new link starts with, such as a transition's duration.
    fn link_params(&self, _domain: GraphDomain) -> Value {
        Value::Unit
    }
    /// The domain's own checks, through the domain crate.
    fn validate(&self, doc: &GraphDoc) -> Vec<GraphDiagnostic>;
    /// Reads the domain's file into the common form.
    fn import(&self, text: &str) -> Result<GraphDoc, GraphError>;
    /// Writes the common form as the domain's file, editor data in its `editor` section.
    fn export(&self, doc: &GraphDoc) -> Result<String, GraphError>;
    /// A small graph to start a new document from.
    fn starter(&self) -> GraphDoc;
    fn preview(&self) -> PreviewKind {
        PreviewKind::None
    }
}

/// The domain-neutral view of a graph that the widget, diff, layout and tools use.
pub trait GraphModel {
    fn domain(&self) -> GraphDomain;
    /// The asset's project path.
    fn asset(&self) -> &str;
    fn catalogue(&self) -> &[NodeDesc];
    fn nodes(&self) -> Box<dyn Iterator<Item = NodeView<'_>> + '_>;
    fn links(&self) -> Box<dyn Iterator<Item = Link> + '_>;
    fn subgraphs(&self) -> Vec<Subgraph>;
    fn can_connect(&self, from: &PinRef, to: &PinRef) -> Compat;
    /// Edits return patches against the document; the caller applies them in a transaction.
    fn add_node(&self, kind: &str, pos: [f32; 2]) -> Result<(NodeId, Patch), GraphError>;
    fn remove_nodes(&self, ids: &[NodeId]) -> Result<Patch, GraphError>;
    fn connect(&self, link: &Link) -> Result<Patch, GraphError>;
    fn disconnect(&self, link: &Link) -> Result<Patch, GraphError>;
    /// `patch` is relative to the node's parameters.
    fn set_param(&self, node: NodeId, patch: &Patch) -> Result<Patch, GraphError>;
    fn move_nodes(&self, moves: &[(NodeId, [f32; 2])]) -> Patch;
    fn validate(&self) -> Vec<GraphDiagnostic>;
    fn preview(&self) -> PreviewKind;
    /// A compact text form of the whole graph or some nodes, for explain tasks and reading.
    fn to_text(&self, ids: Option<&[NodeId]>) -> String;
}

/// One node as the model shows it.
pub struct NodeView<'a> {
    pub id: NodeId,
    pub kind: &'a str,
    pub pos: [f32; 2],
    pub params: &'a Value,
    pub comment: Option<&'a str>,
}

/// The catalogue entry for the editor's reroute points.
pub fn reroute_desc(domain: GraphDomain) -> NodeDesc {
    NodeDesc::new(REROUTE, domain, "Reroute")
        .input(PinDesc::new("in", PinType::Any))
        .output(PinDesc::new("out", PinType::Any))
        .docs("A point on a wire, to route it neatly. The domain sees a direct link.")
        .flags(crate::types::NodeFlags::HIDDEN)
}

/// A graph document with its domain adapter: the [`GraphModel`] for every domain.
#[derive(Clone)]
pub struct Graph {
    pub asset: String,
    pub doc: GraphDoc,
    adapter: Arc<dyn GraphDomainAdapter>,
}

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph")
            .field("asset", &self.asset)
            .field("doc", &self.doc)
            .finish()
    }
}

fn op_insert(path: Path, index: usize, value: Value) -> PatchOp {
    PatchOp::Insert {
        path,
        index: index as u32,
        value,
    }
}

fn op_remove(path: Path, index: usize) -> PatchOp {
    PatchOp::Remove {
        path,
        index: index as u32,
    }
}

fn root(field: &str) -> Path {
    Path::root().field(field)
}

impl Graph {
    pub fn new(
        asset: impl Into<String>,
        doc: GraphDoc,
        adapter: Arc<dyn GraphDomainAdapter>,
    ) -> Self {
        Self {
            asset: asset.into(),
            doc,
            adapter,
        }
    }

    /// Reads a document value from the store, with the adapter registered for its domain.
    pub fn from_value(asset: impl Into<String>, value: &Value) -> Result<Self, GraphError> {
        let doc = GraphDoc::from_value(value)?;
        let adapter = crate::registry::adapter_for(doc.domain)
            .ok_or_else(|| GraphError::UnknownDomain(doc.domain.as_str().into()))?;
        Ok(Self::new(asset, doc, adapter))
    }

    pub fn adapter(&self) -> &Arc<dyn GraphDomainAdapter> {
        &self.adapter
    }

    /// A node kind's catalogue entry, the reroute's included.
    pub fn desc(&self, kind: &str) -> Option<NodeDesc> {
        if kind == REROUTE {
            return Some(reroute_desc(self.doc.domain));
        }
        self.adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == kind)
            .cloned()
    }

    /// The node kinds people can add to one subgraph.
    pub fn palette(&self, graph: &str) -> Vec<&NodeDesc> {
        let domain = self.doc.graph_domain(graph);
        self.adapter
            .catalogue()
            .iter()
            .filter(|d| d.domain == domain && !d.flags.contains(crate::types::NodeFlags::HIDDEN))
            .collect()
    }

    pub fn title(&self, node: &DocNode) -> String {
        if node.kind == REROUTE {
            return "Reroute".into();
        }
        self.adapter.node_title(node)
    }

    /// A node's pins; a reroute's pins take the type of what feeds it.
    pub fn pins(&self, node: &DocNode) -> NodePins {
        if node.kind == REROUTE {
            let ty = self.reroute_type(node.id, 0);
            return NodePins {
                inputs: vec![PinDesc::new("in", PinType::Any)],
                outputs: vec![PinDesc::new("out", ty)],
            };
        }
        self.adapter.pins(&self.doc, node).unwrap_or_default()
    }

    fn reroute_type(&self, id: NodeId, depth: usize) -> PinType {
        if depth > 64 {
            return PinType::Any;
        }
        let Some(link) = self
            .doc
            .links
            .iter()
            .find(|l| l.to == id && l.to_pin == "in")
        else {
            return PinType::Any;
        };
        let Some(source) = self.doc.node(link.from) else {
            return PinType::Any;
        };
        if source.kind == REROUTE {
            return self.reroute_type(source.id, depth + 1);
        }
        self.adapter
            .pins(&self.doc, source)
            .and_then(|pins| pins.get(PinDir::Out, &link.from_pin).map(|p| p.ty.clone()))
            .unwrap_or(PinType::Any)
    }

    pub fn pin(&self, pin: &PinRef) -> Option<PinDesc> {
        let node = self.doc.node(pin.node)?;
        self.pins(node).get(pin.dir, &pin.pin).cloned()
    }

    /// True when the input or output takes more than one link.
    pub fn pin_takes_many(&self, pin: &PinRef, desc: &PinDesc) -> bool {
        match pin.dir {
            PinDir::In => desc.multi,
            PinDir::Out => desc.ty != PinType::Exec || desc.multi,
        }
    }

    /// True when `from` reaches `to` along links in the same subgraph.
    pub fn reaches(&self, from: NodeId, to: NodeId) -> bool {
        let mut next: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for link in &self.doc.links {
            next.entry(link.from).or_default().push(link.to);
        }
        let mut seen = BTreeSet::new();
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            if at == to {
                return true;
            }
            if seen.insert(at) {
                stack.extend(next.get(&at).into_iter().flatten().copied());
            }
        }
        false
    }

    /// Whether `from` can link to `to`, and how. The answer comes from the adapter's rules;
    /// the widget caches it per pin in [`crate::CompatCache`].
    pub fn can_connect(&self, from: &PinRef, to: &PinRef) -> Compat {
        let no = |why: &str| Compat::Incompatible(why.into());
        if from.dir != PinDir::Out || to.dir != PinDir::In {
            return no("Links go from an output to an input.");
        }
        let (Some(a), Some(b)) = (self.doc.node(from.node), self.doc.node(to.node)) else {
            return no("That node is gone.");
        };
        if a.graph != b.graph {
            return no("The nodes are in different subgraphs.");
        }
        let domain = self.doc.graph_domain(&a.graph);
        if from.node == to.node && !self.adapter.allows_self_links(domain) {
            return no("A node cannot feed itself.");
        }
        let (Some(out_pin), Some(in_pin)) = (self.pin(from), self.pin(to)) else {
            return no("That pin is gone.");
        };
        let link = Link {
            from: from.clone(),
            to: to.clone(),
        };
        if self.doc.link_index(&link).is_some() && !self.adapter.allows_cycles(domain) {
            return no("They are already linked.");
        }
        let compat = self.adapter.compat(domain, &out_pin.ty, &in_pin.ty);
        if !compat.allowed() {
            return compat;
        }
        if !self.adapter.allows_cycles(domain) && self.reaches(to.node, from.node) {
            return no("This link would make a loop, and this graph cannot have loops.");
        }
        compat
    }

    /// Adds a node of `kind` to a subgraph. Its id is new and random.
    pub fn add_node_in(
        &self,
        kind: &str,
        pos: [f32; 2],
        graph: &str,
    ) -> Result<(NodeId, Patch), GraphError> {
        let id = self.doc.fresh_id();
        let node = self.new_node(id, kind, pos, graph)?;
        Ok((
            id,
            Patch::new(vec![op_insert(
                root("nodes"),
                self.doc.nodes.len(),
                node.to_value(),
            )]),
        ))
    }

    /// A node of `kind` as a value, not yet in the document.
    pub fn new_node(
        &self,
        id: NodeId,
        kind: &str,
        pos: [f32; 2],
        graph: &str,
    ) -> Result<DocNode, GraphError> {
        let domain = self.doc.graph_domain(graph);
        if kind == REROUTE {
            if !self.adapter.allows_reroutes(domain) {
                return Err(GraphError::Domain(format!(
                    "{} graphs have no reroutes",
                    domain.title()
                )));
            }
            return Ok(DocNode::new(id, REROUTE, pos).in_graph(graph));
        }
        let desc = self
            .adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == kind)
            .ok_or_else(|| GraphError::UnknownKind(kind.into()))?;
        if desc.domain != domain {
            return Err(GraphError::Domain(format!(
                "{} belongs in a {} graph, not a {} graph",
                desc.title,
                desc.domain.title().to_lowercase(),
                domain.title().to_lowercase()
            )));
        }
        Ok(DocNode::new(id, kind, pos)
            .with_params(self.adapter.fresh_params(&self.doc, desc))
            .in_graph(graph))
    }

    /// Links `link`. Returns the patch and the conversion node it put in, if any. An input
    /// that takes one link loses its old one.
    pub fn connect_with(&self, link: &Link) -> Result<(Patch, Option<NodeId>), GraphError> {
        let compat = self.can_connect(&link.from, &link.to);
        let refuse = |reason: String| GraphError::Incompatible {
            from: link.from.clone(),
            to: link.to.clone(),
            reason,
        };
        let mut ops = Vec::new();
        let mut removed = 0;
        let mut replaced: Vec<usize> = Vec::new();
        if let Some(in_pin) = self.pin(&link.to) {
            if !self.pin_takes_many(&link.to, &in_pin) {
                replaced.extend(
                    self.doc
                        .links
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| l.to == link.to.node && l.to_pin == link.to.pin)
                        .map(|(at, _)| at),
                );
            }
        }
        if let Some(out_pin) = self.pin(&link.from) {
            if !self.pin_takes_many(&link.from, &out_pin) {
                replaced.extend(
                    self.doc
                        .links
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| l.from == link.from.node && l.from_pin == link.from.pin)
                        .map(|(at, _)| at),
                );
            }
        }
        replaced.sort_unstable();
        replaced.dedup();
        for at in replaced.into_iter().rev() {
            ops.push(op_remove(root("links"), at));
            removed += 1;
        }
        let graph = self
            .doc
            .node(link.from.node)
            .map(|n| n.graph.clone())
            .unwrap_or_default();
        let domain = self.doc.graph_domain(&graph);
        let link_value = |from: NodeId, from_pin: &str, to: NodeId, to_pin: &str| {
            let mut l = DocLink::new(from, from_pin, to, to_pin);
            l.params = self.adapter.link_params(domain);
            l.to_value()
        };
        match compat {
            Compat::Incompatible(reason) => Err(refuse(reason)),
            Compat::Ok => {
                ops.push(op_insert(
                    root("links"),
                    self.doc.links.len() - removed,
                    link_value(link.from.node, &link.from.pin, link.to.node, &link.to.pin),
                ));
                Ok((Patch::new(ops), None))
            }
            Compat::Convert(kind) => {
                let (a, b) = (
                    self.doc.node(link.from.node).map_or([0.0; 2], |n| n.pos),
                    self.doc.node(link.to.node).map_or([0.0; 2], |n| n.pos),
                );
                let id = self.doc.fresh_id();
                let node = self.new_node(
                    id,
                    &kind,
                    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5],
                    &graph,
                )?;
                let pins = self.adapter.pins(&self.doc, &node).unwrap_or_default();
                let (Some(input), Some(output)) = (pins.inputs.first(), pins.outputs.first())
                else {
                    return Err(refuse(format!("the conversion {kind} has no pins")));
                };
                ops.push(op_insert(
                    root("nodes"),
                    self.doc.nodes.len(),
                    node.to_value(),
                ));
                let at = self.doc.links.len() - removed;
                ops.push(op_insert(
                    root("links"),
                    at,
                    link_value(link.from.node, &link.from.pin, id, &input.name),
                ));
                ops.push(op_insert(
                    root("links"),
                    at + 1,
                    link_value(id, &output.name, link.to.node, &link.to.pin),
                ));
                Ok((Patch::new(ops), Some(id)))
            }
        }
    }

    /// Adds a comment box.
    pub fn add_comment(&self, text: &str, rect: [f32; 4], graph: &str) -> (NodeId, Patch) {
        let id = self.doc.fresh_id();
        let comment = DocComment {
            id,
            text: text.into(),
            rect,
            graph: graph.into(),
        };
        (
            id,
            Patch::new(vec![op_insert(
                root("comments"),
                self.doc.comments.len(),
                comment.to_value(),
            )]),
        )
    }

    /// Changes a comment's text or box.
    pub fn edit_comment(
        &self,
        id: NodeId,
        text: Option<&str>,
        rect: Option<[f32; 4]>,
    ) -> Result<Patch, GraphError> {
        let at = self
            .doc
            .comment_index(id)
            .ok_or(GraphError::UnknownNode(id))?;
        let base = root("comments").index(at as u32);
        let mut ops = Vec::new();
        if let Some(text) = text {
            ops.push(PatchOp::Set {
                path: base.clone().field("text"),
                value: Value::Str(text.into()),
            });
        }
        if let Some(rect) = rect {
            ops.push(PatchOp::Set {
                path: base.field("rect"),
                value: Value::List(rect.iter().map(|v| Value::F32(*v)).collect()),
            });
        }
        Ok(Patch::new(ops))
    }

    /// Removes nodes and comments by id, with every link that touches the nodes.
    pub fn remove(&self, ids: &[NodeId]) -> Result<Patch, GraphError> {
        let wanted: BTreeSet<NodeId> = ids.iter().copied().collect();
        for id in &wanted {
            if self.doc.node(*id).is_none() && self.doc.comment_index(*id).is_none() {
                return Err(GraphError::UnknownNode(*id));
            }
        }
        let mut ops = Vec::new();
        for (at, link) in self.doc.links.iter().enumerate().rev() {
            if wanted.contains(&link.from) || wanted.contains(&link.to) {
                ops.push(op_remove(root("links"), at));
            }
        }
        for (at, node) in self.doc.nodes.iter().enumerate().rev() {
            if wanted.contains(&node.id) {
                ops.push(op_remove(root("nodes"), at));
            }
        }
        for (at, comment) in self.doc.comments.iter().enumerate().rev() {
            if wanted.contains(&comment.id) {
                ops.push(op_remove(root("comments"), at));
            }
        }
        Ok(Patch::new(ops))
    }

    /// Sets one value inside a node: `path` starts at the node, as `/params/alpha`,
    /// `/defaults/b` or `/comment`. The node must still make a valid domain node.
    pub fn set_node_value(
        &self,
        id: NodeId,
        path: &Path,
        value: Value,
    ) -> Result<Patch, GraphError> {
        let at = self.doc.node_index(id).ok_or(GraphError::UnknownNode(id))?;
        let first = match path.segments().first() {
            Some(PathSeg::Field(name)) => name.as_str(),
            _ => "",
        };
        if !matches!(first, "params" | "defaults" | "comment") {
            return Err(GraphError::Domain(
                "a node value path starts with /params, /defaults or /comment".into(),
            ));
        }
        let mut full = GraphDoc::node_path(at);
        full.0.extend(path.segments().iter().cloned());
        let node_value = self.doc.nodes[at].to_value();
        let current = path.get(&node_value).cloned();
        let op = match &current {
            Some(old) if std::mem::discriminant(old) == std::mem::discriminant(&value) => {
                PatchOp::Set { path: full, value }
            }
            Some(_) => PatchOp::Replace { path: full, value },
            None => {
                // A new field in a struct: replace the struct with the field added.
                let (parent, name) = match path.segments().split_last() {
                    Some((PathSeg::Field(name), parent)) => (Path(parent.to_vec()), name.clone()),
                    _ => return Err(GraphError::Domain(format!("{path} is not in the node"))),
                };
                let Some(Value::Struct {
                    name: sname,
                    fields,
                }) = parent.get(&node_value).cloned()
                else {
                    return Err(GraphError::Domain(format!("{path} is not in the node")));
                };
                let mut fields = fields;
                fields.push((name, value));
                let mut full_parent = GraphDoc::node_path(at);
                full_parent.0.extend(parent.segments().iter().cloned());
                PatchOp::Set {
                    path: full_parent,
                    value: Value::Struct {
                        name: sname,
                        fields,
                    },
                }
            }
        };
        // The edited node must still make a domain node.
        let patch = Patch::new(vec![op]);
        let mut probe = self.doc.to_value();
        patch
            .apply(&mut probe)
            .map_err(|e| GraphError::Domain(e.to_string()))?;
        let edited = GraphDoc::node_path(at).get(&probe).unwrap_or(&Value::Unit);
        self.adapter
            .check_node(&DocNode::from_value(edited)?)
            .map_err(GraphError::Domain)?;
        Ok(patch)
    }

    /// Sets a link's parameters, such as a transition's duration.
    pub fn set_link_params(&self, link: &Link, params: Value) -> Result<Patch, GraphError> {
        let at = self
            .doc
            .link_index(link)
            .ok_or_else(|| GraphError::UnknownLink(link.to_string()))?;
        let graph = self
            .doc
            .node(link.from.node)
            .map(|n| n.graph.clone())
            .unwrap_or_default();
        self.adapter
            .check_link(self.doc.graph_domain(&graph), &params)
            .map_err(GraphError::Domain)?;
        Ok(Patch::new(vec![PatchOp::Replace {
            path: root("links").index(at as u32).field("params"),
            value: params,
        }]))
    }

    /// Adds a subgraph and the nodes the domain starts one with. Refuses an id already used.
    pub fn add_subgraph(&self, sub: &Subgraph) -> Result<Patch, GraphError> {
        if sub.id == TOP || self.doc.subgraphs.iter().any(|s| s.id == sub.id) {
            return Err(GraphError::Domain(format!(
                "there is already a subgraph {}",
                sub.id
            )));
        }
        if !self.adapter.domains().contains(&sub.domain) {
            return Err(GraphError::Domain(format!(
                "{} graphs have no {} subgraphs",
                self.doc.domain.title(),
                sub.domain.title().to_lowercase()
            )));
        }
        let mut ops = vec![op_insert(
            root("subgraphs"),
            self.doc.subgraphs.len(),
            sub.to_value(),
        )];
        let mut probe = self.clone();
        probe.doc.subgraphs.push(sub.clone());
        for (kind, pos) in self.adapter.subgraph_starter(sub.domain) {
            let id = probe.doc.fresh_id();
            let node = probe.new_node(id, &kind, pos, &sub.id)?;
            ops.push(op_insert(
                root("nodes"),
                probe.doc.nodes.len(),
                node.to_value(),
            ));
            probe.doc.nodes.push(node);
        }
        Ok(Patch::new(ops))
    }

    /// Changes the domain's own sections, such as material parameters, by a patch relative to
    /// `extra`.
    pub fn set_extra(&self, patch: &Patch) -> Result<Patch, GraphError> {
        let ops = patch
            .ops
            .iter()
            .map(|op| rebase(op, &root("extra")))
            .collect();
        let rebased = Patch::new(ops);
        let mut probe = self.doc.to_value();
        rebased
            .apply(&mut probe)
            .map_err(|e| GraphError::Domain(e.to_string()))?;
        Ok(rebased)
    }

    pub fn subgraph_title(&self, graph: &str) -> String {
        if graph == TOP {
            return self
                .asset
                .rsplit('/')
                .next()
                .unwrap_or(&self.asset)
                .to_string();
        }
        self.doc
            .subgraphs
            .iter()
            .find(|s| s.id == graph)
            .map_or_else(|| graph.to_string(), |s| s.title.clone())
    }

    /// The structural checks every domain shares, then the domain's own.
    pub fn validate_all(&self) -> Vec<GraphDiagnostic> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for node in &self.doc.nodes {
            if !seen.insert(node.id) {
                out.push(GraphDiagnostic::error(
                    Some(node.id),
                    format!("Two nodes share the id {}.", node.id),
                ));
            }
            if node.kind != REROUTE && self.desc(&node.kind).is_none() {
                out.push(GraphDiagnostic::error(
                    Some(node.id),
                    format!("Unknown node kind {}.", node.kind),
                ));
            }
        }
        for link in &self.doc.links {
            let ends = [
                PinRef::output(link.from, link.from_pin.clone()),
                PinRef::input(link.to, link.to_pin.clone()),
            ];
            for end in ends {
                if self.doc.node(end.node).is_none() {
                    out.push(GraphDiagnostic::error(
                        None,
                        format!("A link touches node {}, which is gone.", end.node),
                    ));
                } else if self.pin(&end).is_none() {
                    out.push(
                        GraphDiagnostic::error(
                            Some(end.node),
                            format!(
                                "A link uses pin {}, which this node does not have.",
                                end.pin
                            ),
                        )
                        .on_pin(end.pin.clone()),
                    );
                }
            }
        }
        for node in self.doc.nodes.iter().filter(|n| n.kind == REROUTE) {
            let fed = self.doc.links.iter().any(|l| l.to == node.id);
            if !fed {
                out.push(GraphDiagnostic::warning(
                    Some(node.id),
                    "This reroute has nothing feeding it.",
                ));
            }
        }
        if out.iter().all(|d| d.severity != Severity::Error) {
            out.extend(self.adapter.validate(&self.doc));
        }
        out
    }

    /// The document as the domain's file text.
    pub fn export(&self) -> Result<String, GraphError> {
        self.adapter.export(&self.doc)
    }

    fn node_line(&self, node: &DocNode) -> String {
        let mut line = format!(
            "node {} {} \"{}\" at ({:.0}, {:.0})",
            node.id,
            node.kind,
            self.title(node),
            node.pos[0],
            node.pos[1]
        );
        if node.graph != TOP {
            line.push_str(&format!(" in {}", node.graph));
        }
        if !matches!(node.params, Value::Unit)
            && !matches!(&node.params, Value::Struct { fields, .. } if fields.is_empty())
        {
            line.push(' ');
            line.push_str(&crate::json::value_to_readable_json(&node.params).to_string());
        }
        if !matches!(&node.defaults, Value::Struct { fields, .. } if fields.is_empty())
            && !matches!(node.defaults, Value::Unit)
        {
            line.push_str(" defaults ");
            line.push_str(&crate::json::value_to_readable_json(&node.defaults).to_string());
        }
        if !node.comment.is_empty() {
            line.push_str(&format!(" // {}", node.comment));
        }
        line
    }
}

/// `op` with its path moved under `base`.
pub fn rebase(op: &PatchOp, base: &Path) -> PatchOp {
    let join = |path: &Path| {
        let mut full = base.clone();
        full.0.extend(path.segments().iter().cloned());
        full
    };
    match op {
        PatchOp::Set { path, value } => PatchOp::Set {
            path: join(path),
            value: value.clone(),
        },
        PatchOp::Replace { path, value } => PatchOp::Replace {
            path: join(path),
            value: value.clone(),
        },
        PatchOp::Insert { path, index, value } => PatchOp::Insert {
            path: join(path),
            index: *index,
            value: value.clone(),
        },
        PatchOp::Remove { path, index } => PatchOp::Remove {
            path: join(path),
            index: *index,
        },
    }
}

impl GraphModel for Graph {
    fn domain(&self) -> GraphDomain {
        self.doc.domain
    }

    fn asset(&self) -> &str {
        &self.asset
    }

    fn catalogue(&self) -> &[NodeDesc] {
        self.adapter.catalogue()
    }

    fn nodes(&self) -> Box<dyn Iterator<Item = NodeView<'_>> + '_> {
        Box::new(self.doc.nodes.iter().map(|node| NodeView {
            id: node.id,
            kind: &node.kind,
            pos: node.pos,
            params: &node.params,
            comment: (!node.comment.is_empty()).then_some(node.comment.as_str()),
        }))
    }

    fn links(&self) -> Box<dyn Iterator<Item = Link> + '_> {
        Box::new(self.doc.links.iter().map(DocLink::link))
    }

    fn subgraphs(&self) -> Vec<Subgraph> {
        self.doc.subgraphs.clone()
    }

    fn can_connect(&self, from: &PinRef, to: &PinRef) -> Compat {
        Graph::can_connect(self, from, to)
    }

    fn add_node(&self, kind: &str, pos: [f32; 2]) -> Result<(NodeId, Patch), GraphError> {
        self.add_node_in(kind, pos, TOP)
    }

    fn remove_nodes(&self, ids: &[NodeId]) -> Result<Patch, GraphError> {
        self.remove(ids)
    }

    fn connect(&self, link: &Link) -> Result<Patch, GraphError> {
        self.connect_with(link).map(|(patch, _)| patch)
    }

    fn disconnect(&self, link: &Link) -> Result<Patch, GraphError> {
        let at = self
            .doc
            .link_index(link)
            .ok_or_else(|| GraphError::UnknownLink(link.to_string()))?;
        Ok(Patch::new(vec![op_remove(root("links"), at)]))
    }

    fn set_param(&self, node: NodeId, patch: &Patch) -> Result<Patch, GraphError> {
        let at = self
            .doc
            .node_index(node)
            .ok_or(GraphError::UnknownNode(node))?;
        let base = GraphDoc::node_path(at).field("params");
        let rebased = Patch::new(patch.ops.iter().map(|op| rebase(op, &base)).collect());
        let mut probe = self.doc.to_value();
        rebased
            .apply(&mut probe)
            .map_err(|e| GraphError::Domain(e.to_string()))?;
        let edited =
            DocNode::from_value(GraphDoc::node_path(at).get(&probe).unwrap_or(&Value::Unit))?;
        self.adapter
            .check_node(&edited)
            .map_err(GraphError::Domain)?;
        Ok(rebased)
    }

    fn move_nodes(&self, moves: &[(NodeId, [f32; 2])]) -> Patch {
        let index = self.doc.index();
        let mut ops = Vec::new();
        for (id, pos) in moves {
            let Some(at) = index.get(id) else {
                continue;
            };
            if self.doc.nodes[*at].pos == *pos {
                continue;
            }
            ops.push(PatchOp::Set {
                path: GraphDoc::node_path(*at).field("pos"),
                value: Value::List(vec![Value::F32(pos[0]), Value::F32(pos[1])]),
            });
        }
        Patch::new(ops)
    }

    fn validate(&self) -> Vec<GraphDiagnostic> {
        self.validate_all()
    }

    fn preview(&self) -> PreviewKind {
        self.adapter.preview()
    }

    fn to_text(&self, ids: Option<&[NodeId]>) -> String {
        let keep = |id: NodeId| ids.is_none_or(|ids| ids.contains(&id));
        let mut out = format!("graph {} {}\n", self.doc.domain.as_str(), self.asset);
        for sub in &self.doc.subgraphs {
            out.push_str(&format!(
                "subgraph {} \"{}\" {}\n",
                if sub.id.is_empty() { "top" } else { &sub.id },
                sub.title,
                sub.domain.as_str()
            ));
        }
        for node in self.doc.nodes.iter().filter(|n| keep(n.id)) {
            out.push_str(&self.node_line(node));
            out.push('\n');
        }
        for link in self.doc.links.iter().filter(|l| keep(l.from) || keep(l.to)) {
            out.push_str(&format!(
                "link {}.{} -> {}.{}",
                link.from, link.from_pin, link.to, link.to_pin
            ));
            if !matches!(link.params, Value::Unit) {
                out.push(' ');
                out.push_str(&crate::json::value_to_readable_json(&link.params).to_string());
            }
            out.push('\n');
        }
        for comment in &self.doc.comments {
            if ids.is_none() {
                out.push_str(&format!("comment {} \"{}\"\n", comment.id, comment.text));
            }
        }
        out
    }
}

/// Compatible targets per dragged pin, computed once per document change. Highlighting while
/// dragging reads it, so a frame costs one lookup per visible pin.
#[derive(Default)]
pub struct CompatCache {
    generation: u64,
    by_pin: BTreeMap<PinRef, BTreeMap<PinRef, Compat>>,
}

impl CompatCache {
    /// The compatibility of every pin in `from`'s subgraph with `from`, for a document at
    /// `generation`. `from` may be an input; the answer is then for links into it.
    pub fn targets(
        &mut self,
        graph: &Graph,
        generation: u64,
        from: &PinRef,
    ) -> &BTreeMap<PinRef, Compat> {
        if generation != self.generation {
            self.by_pin.clear();
            self.generation = generation;
        }
        self.by_pin.entry(from.clone()).or_insert_with(|| {
            let mut out = BTreeMap::new();
            let Some(source) = graph.doc.node(from.node) else {
                return out;
            };
            for node in graph.doc.nodes_in(&source.graph) {
                let pins = graph.pins(node);
                let (list, dir) = match from.dir {
                    PinDir::Out => (&pins.inputs, PinDir::In),
                    PinDir::In => (&pins.outputs, PinDir::Out),
                };
                for pin in list {
                    let other = PinRef {
                        node: node.id,
                        pin: pin.name.clone(),
                        dir,
                    };
                    let compat = match from.dir {
                        PinDir::Out => graph.can_connect(from, &other),
                        PinDir::In => graph.can_connect(&other, from),
                    };
                    out.insert(other, compat);
                }
            }
            out
        })
    }

    /// Cached entries, for tests.
    pub fn len(&self) -> usize {
        self.by_pin.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_pin.is_empty()
    }
}
