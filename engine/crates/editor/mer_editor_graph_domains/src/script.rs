//! The visual-script adapter: `mer_script` graphs (`.mgraph` with an `api_version`).
//!
//! Script graphs already have the graph-tools shape (numbered nodes with positions, pins named
//! on links), so nodes, ids and links map one to one. The palette is the script crate's core
//! node kinds ([`mer_script::nodes::CORE_NODE_KINDS`]) with the params each starts with; a
//! node's pins are what the script type checker gives it ([`node_signature`]). Variables and
//! groups are the document's `extra`.
//!
//! The game's host API (`host.get`, `host.set`, `host.call` items) is registered in the game's
//! code, and the editor does not load it yet. A host node therefore shows the pins its links
//! and defaults name, and validation reports an unknown item as a warning the game checks when
//! it loads the script.

use std::collections::{BTreeMap, BTreeSet};

use mer_editor_graph::doc::DocLink;
use mer_editor_graph::editor_section::{folded_links, EditorSection};
use mer_editor_graph::json::{empty, from_value, object, to_value};
use mer_editor_graph::ron_comments::{self, FileComment};
use mer_editor_graph::{
    Compat, DocNode, GraphDiagnostic, GraphDoc, GraphDomain, GraphDomainAdapter, GraphError,
    NodeDesc, NodeId, NodeKindId, NodePins, PinDesc, PinType, PreviewKind, Severity, REROUTE,
};
use mer_reflect::Value;
use mer_script::graph::GraphGroup;
use mer_script::nodes::{default_params, node_signature, CORE_NODE_KINDS};
use mer_script::{
    ApiVersion, GraphCompiler, GraphLink, GraphNode, GraphVariable, Literal, PinType as ScriptPin,
    ScriptApi, ScriptGraph, GRAPH_VERSION,
};
use serde::{Deserialize, Serialize};

/// The script's own sections, kept as the document's `extra`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Sections {
    api_version: ApiVersion,
    #[serde(default)]
    variables: Vec<GraphVariable>,
    #[serde(default)]
    groups: Vec<GraphGroup>,
    /// The file's comments and where each one sits, written back on save.
    #[serde(default)]
    comments: Vec<FileComment>,
}

impl Default for Sections {
    fn default() -> Self {
        Self {
            api_version: ApiVersion::new(1, 0),
            variables: Vec::new(),
            groups: Vec::new(),
            comments: Vec::new(),
        }
    }
}

fn pin_type(ty: ScriptPin) -> PinType {
    match ty {
        ScriptPin::Exec => PinType::Exec,
        ScriptPin::Bool => PinType::Bool,
        ScriptPin::Int => PinType::Int,
        ScriptPin::Float => PinType::Float,
        ScriptPin::Vec3 => PinType::Vec3,
        ScriptPin::Entity => PinType::Entity,
    }
}

/// The value an unlinked input of `ty` uses.
fn type_default(ty: ScriptPin) -> Option<Value> {
    match ty {
        ScriptPin::Bool => Some(Value::Bool(false)),
        ScriptPin::Int => Some(Value::I64(0)),
        ScriptPin::Float => Some(Value::F64(0.0)),
        ScriptPin::Vec3 => Some(Value::List(vec![Value::F32(0.0); 3])),
        ScriptPin::Exec | ScriptPin::Entity => None,
    }
}

fn literal_map(value: &Value) -> Result<BTreeMap<String, Literal>, GraphError> {
    match value {
        Value::Unit => Ok(BTreeMap::new()),
        Value::Struct { fields, .. } if fields.is_empty() => Ok(BTreeMap::new()),
        other => from_value(other),
    }
}

/// The key a comment on an item of one of the script's lists keeps: a node's id, a link's
/// two pins, a variable's or group's name.
fn item_key(graph: &ScriptGraph, list: &str, index: usize) -> Option<String> {
    match list {
        "nodes" => graph.nodes.get(index).map(|n| n.id.0.to_string()),
        "links" => graph.links.get(index).map(|l| {
            format!(
                "{}.{}>{}.{}",
                l.from.node.0, l.from.pin.0, l.to.node.0, l.to.pin.0
            )
        }),
        "variables" => graph.variables.get(index).map(|v| v.name.clone()),
        "groups" => graph.groups.get(index).map(|g| g.name.clone()),
        _ => None,
    }
}

/// The place in `graph`'s `list` of the item with `key`.
fn item_index(graph: &ScriptGraph, list: &str, key: &str) -> Option<usize> {
    let len = match list {
        "nodes" => graph.nodes.len(),
        "links" => graph.links.len(),
        "variables" => graph.variables.len(),
        "groups" => graph.groups.len(),
        _ => 0,
    };
    (0..len).find(|k| item_key(graph, list, *k).as_deref() == Some(key))
}

fn title_of(kind: &str) -> String {
    let (family, op) = kind.split_once('.').unwrap_or(("", kind));
    let words = match (family, op) {
        ("cmp", "lt") => "less than".to_string(),
        ("cmp", "le") => "at most".to_string(),
        ("cmp", "gt") => "greater than".to_string(),
        ("cmp", "ge") => "at least".to_string(),
        ("cmp", "eq") => "equal".to_string(),
        ("cmp", "ne") => "not equal".to_string(),
        ("float" | "int" | "vec3" | "bool" | "entity", op) => {
            format!("{family} {}", op.replace('_', " "))
        }
        ("event", "custom") => "on event".to_string(),
        ("event", op) => op.replace('_', " "),
        (_, op) => op.replace('_', " "),
    };
    let mut chars = words.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn category_of(kind: &str) -> (&'static str, [u8; 3]) {
    match kind.split('.').next().unwrap_or("") {
        "event" => ("Events", [170, 70, 60]),
        "flow" => ("Flow", [110, 110, 120]),
        "var" => ("Variables", [70, 130, 180]),
        "host" => ("Game", [150, 100, 170]),
        "world" => ("World", [60, 140, 120]),
        "cmp" | "bool" => ("Logic", [150, 120, 60]),
        "entity" => ("Entity", [90, 140, 90]),
        _ => ("Math", [90, 110, 140]),
    }
}

/// Visual-script graphs.
pub struct ScriptAdapter {
    catalogue: Vec<NodeDesc>,
}

impl Default for ScriptAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptAdapter {
    pub fn new() -> Self {
        let api = ScriptApi::new(ApiVersion::new(1, 0));
        let catalogue = CORE_NODE_KINDS
            .iter()
            .map(|(kind, docs)| {
                let params = default_params(kind);
                let mut desc = NodeDesc::new(*kind, GraphDomain::Script, title_of(kind));
                let (category, colour) = category_of(kind);
                desc.category = vec![category.into()];
                desc.colour = colour;
                desc.docs = (*docs).into();
                desc.keywords = kind.split('.').map(str::to_string).collect();
                desc.params = if params.is_empty() {
                    Value::Unit
                } else {
                    object(
                        params
                            .iter()
                            .map(|(name, literal)| (*name, literal_value(literal)))
                            .collect(),
                    )
                };
                let template = GraphNode {
                    id: mer_script::NodeId(1),
                    kind: kind.to_string(),
                    pos: [0.0, 0.0],
                    params: params
                        .into_iter()
                        .map(|(n, l)| (n.to_string(), l))
                        .collect(),
                    pin_defaults: BTreeMap::new(),
                    comment: None,
                };
                // Variable and host nodes take their pins from the graph and the game.
                if let Ok(sig) = node_signature(&template, &api, &[]) {
                    desc.inputs = sig.inputs.iter().map(|(n, t)| input_desc(n, *t)).collect();
                    desc.outputs = sig
                        .outputs
                        .iter()
                        .map(|(n, t)| PinDesc::new(n.clone(), pin_type(*t)))
                        .collect();
                }
                desc
            })
            .collect();
        Self { catalogue }
    }

    fn sections(doc: &GraphDoc) -> Sections {
        from_value(&doc.extra).unwrap_or_default()
    }

    /// The domain graph a document describes.
    pub fn to_script(&self, doc: &GraphDoc) -> Result<ScriptGraph, GraphError> {
        let sections = Self::sections(doc);
        let mut graph = ScriptGraph::new(sections.api_version);
        graph.graph_version = GRAPH_VERSION;
        graph.variables = sections.variables;
        graph.groups = sections.groups;
        for node in doc.nodes.iter().filter(|n| n.kind != REROUTE) {
            graph.nodes.push(GraphNode {
                id: mer_script::NodeId(node.id.0),
                kind: node.kind.clone(),
                pos: node.pos,
                params: literal_map(&node.params)?,
                pin_defaults: literal_map(&node.defaults)?
                    .into_iter()
                    .map(|(k, v)| (k.as_str().into(), v))
                    .collect(),
                comment: (!node.comment.is_empty()).then(|| node.comment.clone()),
            });
        }
        for link in folded_links(doc) {
            graph.links.push(GraphLink {
                from: mer_script::PinRef {
                    node: mer_script::NodeId(link.from.0),
                    pin: link.from_pin.as_str().into(),
                },
                to: mer_script::PinRef {
                    node: mer_script::NodeId(link.to.0),
                    pin: link.to_pin.as_str().into(),
                },
            });
        }
        Ok(graph)
    }

    /// The document for a domain graph.
    pub fn from_script(
        &self,
        graph: &ScriptGraph,
        comments: Vec<FileComment>,
    ) -> Result<GraphDoc, GraphError> {
        let mut doc = GraphDoc::new(GraphDomain::Script);
        for node in &graph.nodes {
            let params = to_value(&node.params)?;
            let defaults = to_value(&node.pin_defaults)?;
            let mut d = DocNode::new(NodeId(node.id.0), node.kind.clone(), node.pos);
            d.params = if node.params.is_empty() && !self.has_params(&node.kind) {
                Value::Unit
            } else {
                params
            };
            d.defaults = if node.pin_defaults.is_empty() {
                empty()
            } else {
                defaults
            };
            d.comment = node.comment.clone().unwrap_or_default();
            doc.nodes.push(d);
        }
        doc.links = graph
            .links
            .iter()
            .map(|l| {
                DocLink::new(
                    NodeId(l.from.node.0),
                    &l.from.pin.0,
                    NodeId(l.to.node.0),
                    &l.to.pin.0,
                )
            })
            .collect();
        doc.extra = to_value(&Sections {
            api_version: graph.api_version,
            variables: graph.variables.clone(),
            groups: graph.groups.clone(),
            comments,
        })?;
        Ok(doc)
    }

    fn has_params(&self, kind: &str) -> bool {
        !default_params(kind).is_empty()
    }

    fn script_node(node: &DocNode) -> Option<GraphNode> {
        Some(GraphNode {
            id: mer_script::NodeId(node.id.0),
            kind: node.kind.clone(),
            pos: node.pos,
            params: literal_map(&node.params).ok()?,
            pin_defaults: BTreeMap::new(),
            comment: None,
        })
    }
}

fn literal_value(literal: &Literal) -> Value {
    match literal {
        Literal::Bool(v) => Value::Bool(*v),
        Literal::Int(v) => Value::I64(*v),
        Literal::Float(v) => Value::F64(*v),
        Literal::Vec3(v) => Value::List(v.iter().map(|c| Value::F32(*c)).collect()),
        Literal::Text(t) => Value::Str(t.clone()),
    }
}

fn input_desc(name: &str, ty: ScriptPin) -> PinDesc {
    let desc = PinDesc::new(name, pin_type(ty));
    match ty {
        ScriptPin::Exec => desc.multi().optional(),
        ScriptPin::Entity => desc.optional(),
        _ => match type_default(ty) {
            Some(value) => desc.default_value(value),
            None => desc.optional(),
        },
    }
}

impl GraphDomainAdapter for ScriptAdapter {
    fn domain(&self) -> GraphDomain {
        GraphDomain::Script
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[mer_script::GRAPH_EXTENSION]
    }

    fn sniff(&self, text: &str) -> bool {
        ScriptGraph::from_ron(text).is_ok()
    }

    fn catalogue(&self) -> &[NodeDesc] {
        &self.catalogue
    }

    fn pins(&self, doc: &GraphDoc, node: &DocNode) -> Option<NodePins> {
        if node.kind == REROUTE {
            return None;
        }
        let sections = Self::sections(doc);
        let api = ScriptApi::new(sections.api_version);
        if let Some(sig) =
            Self::script_node(node).and_then(|n| node_signature(&n, &api, &sections.variables).ok())
        {
            return Some(NodePins {
                inputs: sig.inputs.iter().map(|(n, t)| input_desc(n, *t)).collect(),
                outputs: sig
                    .outputs
                    .iter()
                    .map(|(n, t)| PinDesc::new(n.clone(), pin_type(*t)))
                    .collect(),
            });
        }
        // A node the checker cannot shape here, such as a host item of the game's: the pins
        // its links and defaults name, untyped, around the exec pins its kind has.
        let mut inputs: Vec<PinDesc> = Vec::new();
        let mut outputs: Vec<PinDesc> = Vec::new();
        let impure = matches!(node.kind.as_str(), "host.set" | "host.call" | "var.set");
        if impure {
            inputs.push(PinDesc::new("in", PinType::Exec).multi().optional());
            outputs.push(PinDesc::new("then", PinType::Exec));
        }
        let mut named_in: BTreeSet<String> = doc
            .links
            .iter()
            .filter(|l| l.to == node.id)
            .map(|l| l.to_pin.clone())
            .collect();
        if let Value::Struct { fields, .. } = &node.defaults {
            named_in.extend(fields.iter().map(|(n, _)| n.clone()));
        }
        let mut named_out: BTreeSet<String> = doc
            .links
            .iter()
            .filter(|l| l.from == node.id)
            .map(|l| l.from_pin.clone())
            .collect();
        match node.kind.as_str() {
            "host.get" | "var.get" => {
                named_out.insert("value".into());
            }
            "host.set" | "var.set" => {
                named_in.insert("value".into());
            }
            _ => {}
        }
        for name in named_in {
            if !inputs.iter().any(|p| p.name == name) {
                inputs.push(PinDesc::new(name, PinType::Any).optional());
            }
        }
        for name in named_out {
            if !outputs.iter().any(|p| p.name == name) {
                outputs.push(PinDesc::new(name, PinType::Any));
            }
        }
        Some(NodePins { inputs, outputs })
    }

    fn node_title(&self, node: &DocNode) -> String {
        let param = |name: &str| match node.params.field(name) {
            Some(Value::Str(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        };
        let title = || {
            self.catalogue
                .iter()
                .find(|d| d.kind == node.kind)
                .map_or_else(|| node.kind.clone(), |d| d.title.clone())
        };
        match node.kind.as_str() {
            "host.get" | "var.get" => param(param_name(&node.kind)).map(|n| format!("Get {n}")),
            "host.set" | "var.set" => param(param_name(&node.kind)).map(|n| format!("Set {n}")),
            "host.call" => param("item").map(|n| format!("Call {n}")),
            "event.custom" => param("name").map(|n| format!("On {n}")),
            "event.emit" => param("name").map(|n| format!("Emit {n}")),
            _ => None,
        }
        .unwrap_or_else(title)
    }

    fn conversion(&self, _domain: GraphDomain, from: &PinType, to: &PinType) -> Option<NodeKindId> {
        match (from, to) {
            (PinType::Float, PinType::Int) => Some("float.round".into()),
            _ => None,
        }
    }

    fn compat(&self, domain: GraphDomain, from: &PinType, to: &PinType) -> Compat {
        match (from, to) {
            (PinType::Exec, PinType::Exec) | (PinType::Int, PinType::Float) => Compat::Ok,
            (PinType::Exec, PinType::Any) | (PinType::Any, PinType::Exec) => Compat::Ok,
            (PinType::Exec, _) | (_, PinType::Exec) => Compat::Incompatible(
                "Exec pins carry the order things run in; they link only to exec pins".into(),
            ),
            _ if to.accepts(from) => Compat::Ok,
            _ => match self.conversion(domain, from, to) {
                Some(kind) => Compat::Convert(kind),
                None => {
                    Compat::Incompatible(format!("A {} does not fit {}", from.name(), to.name()))
                }
            },
        }
    }

    fn check_node(&self, node: &DocNode) -> Result<(), String> {
        if node.kind == REROUTE {
            return Ok(());
        }
        let params = literal_map(&node.params).map_err(|e| e.to_string())?;
        for (name, start) in default_params(&node.kind) {
            let given = params.get(name);
            let fits = matches!(
                (given, &start),
                (None, _)
                    | (Some(Literal::Text(_)), Literal::Text(_))
                    | (Some(Literal::Bool(_)), Literal::Bool(_))
                    | (Some(Literal::Int(_)), Literal::Int(_))
            );
            if !fits {
                return Err(format!("{name} has the wrong kind of value"));
            }
        }
        if node.kind == "flow.sequence" {
            if let Some(Literal::Int(n)) = params.get("outputs") {
                if !(1..=mer_script::nodes::MAX_SEQUENCE_OUTPUTS).contains(n) {
                    return Err(format!(
                        "a sequence has 1 to {} outputs",
                        mer_script::nodes::MAX_SEQUENCE_OUTPUTS
                    ));
                }
            }
        }
        Ok(())
    }

    fn param_choices(&self, doc: &GraphDoc, node: &DocNode, param: &str) -> Vec<String> {
        match (node.kind.as_str(), param) {
            ("var.get" | "var.set", "name") => Self::sections(doc)
                .variables
                .into_iter()
                .map(|v| v.name)
                .collect(),
            _ => Vec::new(),
        }
    }

    fn validate(&self, doc: &GraphDoc) -> Vec<GraphDiagnostic> {
        let graph = match self.to_script(doc) {
            Ok(graph) => graph,
            Err(error) => return vec![GraphDiagnostic::error(None, error.to_string())],
        };
        let api = ScriptApi::new(graph.api_version);
        GraphCompiler::diagnostics(&graph, &api)
            .into_iter()
            .map(|d| {
                let host = d.message.starts_with("the host API has no item");
                let (severity, message) = if host {
                    let item = d.message.rsplit(' ').next().unwrap_or_default();
                    (
                        Severity::Warning,
                        format!(
                            "{item} is the game's; it is checked when the game loads the script"
                        ),
                    )
                } else {
                    (
                        match d.severity {
                            mer_script::Severity::Error => Severity::Error,
                            mer_script::Severity::Warning => Severity::Warning,
                        },
                        d.message.clone(),
                    )
                };
                GraphDiagnostic {
                    severity,
                    node: d.node.map(|n| NodeId(n.0)),
                    pin: d.pin.map(|p| p.0),
                    message,
                }
            })
            .collect()
    }

    fn import(&self, text: &str) -> Result<GraphDoc, GraphError> {
        let graph = ScriptGraph::from_ron(text).map_err(|e| GraphError::Format(e.to_string()))?;
        let comments = ron_comments::collect(text, |list, k| item_key(&graph, list, k));
        let mut doc = self.from_script(&graph, comments)?;
        if let Some(section) = EditorSection::read(text) {
            section.restore(&mut doc);
        }
        Ok(doc)
    }

    fn export(&self, doc: &GraphDoc) -> Result<String, GraphError> {
        let script = self.to_script(doc)?;
        let text = script
            .to_ron()
            .map_err(|e| GraphError::Format(e.to_string()))?;
        let text = EditorSection::of(doc, false).append(&text)?;
        let comments = Self::sections(doc).comments;
        Ok(ron_comments::insert(&text, &comments, |list, key| {
            item_index(&script, list, key)
        }))
    }

    fn starter(&self) -> GraphDoc {
        self.from_script(&starter_graph(), Vec::new())
            .unwrap_or_else(|_| GraphDoc::new(GraphDomain::Script))
    }

    fn preview(&self) -> PreviewKind {
        PreviewKind::ScriptDebug
    }
}

fn param_name(kind: &str) -> &'static str {
    if kind.starts_with("host.") {
        "item"
    } else {
        "name"
    }
}

/// A small neutral script to start from: it adds each tick's length to a variable.
pub fn starter_graph() -> ScriptGraph {
    let mut graph = ScriptGraph::new(ApiVersion::new(1, 0));
    graph.add_variable("elapsed", ScriptPin::Float, Some(Literal::Float(0.0)));
    let tick = graph.add("event.tick");
    let get = graph.add_with("var.get", &[("name", Literal::Text("elapsed".into()))]);
    let add = graph.add("float.add");
    let set = graph.add_with("var.set", &[("name", Literal::Text("elapsed".into()))]);
    graph.connect(tick, "then", set, "in");
    graph.connect(get, "value", add, "a");
    graph.connect(tick, "dt", add, "b");
    graph.connect(add, "result", set, "value");
    for (id, pos) in [
        (tick, [-420.0, 0.0]),
        (get, [-420.0, 160.0]),
        (add, [-180.0, 120.0]),
        (set, [60.0, 0.0]),
    ] {
        if let Some(node) = graph.node_mut(id) {
            node.pos = pos;
        }
    }
    graph
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_editor_graph::{Graph, GraphModel, PinRef};
    use std::sync::Arc;

    fn text(t: &str) -> Literal {
        Literal::Text(t.into())
    }

    /// A neutral tier gate: when a level is done, unlock the next one, or finish after the
    /// last. The `game.*` host items are the game's and unknown to the editor.
    fn tier_gate() -> ScriptGraph {
        let mut g = ScriptGraph::new(ApiVersion::new(1, 0));
        let done = g.add_with("event.custom", &[("name", text("level_done"))]);
        let number = g.add_with("host.get", &[("item", text("game.level.number"))]);
        let count = g.add_with("host.get", &[("item", text("game.level.count"))]);
        let less = g.add("cmp.lt");
        let branch = g.add("flow.branch");
        let next = g.add("int.add");
        g.set_default(next, "b", Literal::Int(1));
        let unlock = g.add_with("host.call", &[("item", text("game.unlock"))]);
        let finish = g.add_with("host.call", &[("item", text("game.finish"))]);
        g.connect(number, "value", less, "a");
        g.connect(count, "value", less, "b");
        g.connect(done, "then", branch, "in");
        g.connect(less, "result", branch, "condition");
        g.connect(number, "value", next, "a");
        g.connect(branch, "true", unlock, "in");
        g.connect(next, "result", unlock, "level");
        g.connect(branch, "false", finish, "in");
        g
    }

    /// A neutral wind check: each tick, sample the wind ten metres up and raise an event
    /// when it blows harder than eight metres a second.
    fn wind() -> ScriptGraph {
        let mut g = ScriptGraph::new(ApiVersion::new(1, 0));
        let tick = g.add("event.tick");
        let sample = g.add("world.wind");
        g.set_default(sample, "altitude", Literal::Float(10.0));
        let strong = g.add("cmp.gt");
        g.set_default(strong, "b", Literal::Float(8.0));
        let branch = g.add("flow.branch");
        let emit = g.add_with("event.emit", &[("name", text("strong_wind"))]);
        g.connect(tick, "then", branch, "in");
        g.connect(sample, "speed", strong, "a");
        g.connect(strong, "result", branch, "condition");
        g.connect(branch, "true", emit, "in");
        for (i, node) in g.nodes.iter_mut().enumerate() {
            node.pos = [i as f32 * 200.0, 0.0];
        }
        g
    }

    fn graph_of(doc: GraphDoc) -> Graph {
        Graph::new("s.mgraph", doc, Arc::new(ScriptAdapter::new()))
    }

    #[test]
    fn the_palette_is_the_script_crates_core_kinds() {
        let adapter = ScriptAdapter::new();
        assert_eq!(adapter.catalogue().len(), CORE_NODE_KINDS.len());
        let branch = adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == "flow.branch")
            .unwrap();
        let ins: Vec<(&str, &PinType)> = branch
            .inputs
            .iter()
            .map(|p| (p.name.as_str(), &p.ty))
            .collect();
        assert_eq!(ins, [("in", &PinType::Exec), ("condition", &PinType::Bool)]);
        assert_eq!(branch.outputs.len(), 2);
        assert_eq!(branch.category, ["Flow"]);
        let lt = adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == "cmp.lt")
            .unwrap();
        assert_eq!(lt.title, "Less than");
        let seq = adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == "flow.sequence")
            .unwrap();
        assert_eq!(seq.params.field("outputs"), Some(&Value::I64(2)));
    }

    #[test]
    fn a_tier_gate_round_trips_and_its_host_items_are_left_to_the_game() {
        let adapter = ScriptAdapter::new();
        let original = tier_gate();
        let file = format!("// A tier gate.\n{}", original.to_ron().unwrap());
        let doc = adapter.import(&file).unwrap();
        assert_eq!(doc.nodes.len(), 8);
        assert_eq!(
            doc.nodes[0].id,
            NodeId(1),
            "script ids are the document's ids"
        );
        let text = adapter.export(&doc).unwrap();
        assert!(
            text.starts_with("// A tier gate.\n"),
            "the header comment stays"
        );
        assert_eq!(ScriptGraph::from_ron(&text).unwrap(), original);

        let found = adapter.validate(&doc);
        assert!(
            found.iter().all(|d| d.severity != Severity::Error),
            "{found:?}"
        );
        let host: Vec<&GraphDiagnostic> = found
            .iter()
            .filter(|d| d.message.contains("the game's"))
            .collect();
        assert_eq!(host.len(), 4);

        // The game's function shows the pins its links name.
        let graph = graph_of(doc.clone());
        let unlock = doc
            .nodes
            .iter()
            .find(|n| graph.title(n) == "Call game.unlock")
            .unwrap();
        let pins = graph.pins(unlock);
        let ins: Vec<&str> = pins.inputs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(ins, ["in", "level"]);
        assert_eq!(pins.outputs[0].ty, PinType::Exec);
        let add = doc.nodes.iter().find(|n| n.kind == "int.add").unwrap();
        assert_eq!(add.defaults.field("b"), Some(&Value::I64(1)));
    }

    #[test]
    fn a_wind_check_validates_and_links_follow_the_script_types() {
        let adapter = ScriptAdapter::new();
        let doc = adapter.import(&wind().to_ron().unwrap()).unwrap();
        assert_eq!(adapter.validate(&doc), Vec::new());
        let graph = graph_of(doc.clone());
        let sample = doc.nodes.iter().find(|n| n.kind == "world.wind").unwrap();
        let pins = graph.pins(sample);
        let outs: Vec<&str> = pins.outputs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(outs, ["velocity", "speed", "gust"]);
        let altitude = pins.inputs.iter().find(|p| p.name == "altitude").unwrap();
        assert!(altitude.optional, "an unlinked input uses its default");
        let tick = doc.nodes.iter().find(|n| n.kind == "event.tick").unwrap();
        let branch = doc.nodes.iter().find(|n| n.kind == "flow.branch").unwrap();
        assert!(matches!(
            graph.can_connect(&PinRef::output(sample.id, "speed"), &PinRef::input(branch.id, "in")),
            Compat::Incompatible(why) if why.contains("exec")
        ));
        // A float into an int input goes through Round.
        assert_eq!(
            adapter.compat(GraphDomain::Script, &PinType::Float, &PinType::Int),
            Compat::Convert("float.round".into())
        );
        assert_eq!(
            adapter.compat(GraphDomain::Script, &PinType::Int, &PinType::Float),
            Compat::Ok
        );
        // An exec output takes one link: a second replaces the first.
        let emit = doc.nodes.iter().find(|n| n.kind == "event.emit").unwrap();
        let (patch, _) = graph
            .connect_with(&mer_editor_graph::Link::new(tick.id, "then", emit.id, "in"))
            .unwrap();
        assert_eq!(patch.ops.len(), 2, "remove the old link, add the new one");
        assert_eq!(graph.title(emit), "Emit strong_wind");
    }

    #[test]
    fn script_and_material_files_open_with_their_own_adapters() {
        crate::register();
        let script = wind().to_ron().unwrap();
        let material = mer_materials::MaterialGraph::new(mer_materials::MaterialDomain::Surface)
            .to_ron()
            .unwrap();
        let a = mer_editor_graph::adapter_for_file("x.mgraph", &script).unwrap();
        assert_eq!(a.domain(), GraphDomain::Script);
        let b = mer_editor_graph::adapter_for_file("x.mgraph", &material).unwrap();
        assert_eq!(b.domain(), GraphDomain::Material);
        assert!(!ScriptAdapter::new().sniff(&material));
        let starter = ScriptAdapter::new().starter();
        assert_eq!(ScriptAdapter::new().validate(&starter), Vec::new());
    }

    /// A game's script file has no positions; it opens laid out, links left to right.
    #[test]
    fn a_script_with_no_positions_opens_laid_out() {
        crate::register();
        let mut script = wind();
        for node in &mut script.nodes {
            node.pos = [0.0, 0.0];
        }
        let text = script.to_ron().unwrap();
        let doc = ScriptAdapter::new().import(&text).unwrap();
        let stacked: Vec<[f32; 2]> = doc.nodes.iter().map(|n| n.pos).collect();
        assert!(mer_editor_graph::layout::unplaced(&stacked));
        let doc = mer_editor_graph::GraphDocs::import("x.mgraph", &text).unwrap();
        let graph = graph_of(doc.clone());
        let rect = |id| mer_editor_graph::geometry::node_shape(&graph, doc.node(id).unwrap()).rect;
        for (i, a) in doc.nodes.iter().enumerate() {
            for b in &doc.nodes[i + 1..] {
                assert!(!rect(a.id).intersects(&rect(b.id)), "nodes do not overlap");
            }
        }
        for link in &doc.links {
            assert!(
                rect(link.from).right() < rect(link.to).x,
                "links run left to right"
            );
        }
    }

    /// The game's script files.
    fn game_scripts() -> Vec<(String, String)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../games/sky-pool-drop/content/scripts");
        let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "mgraph"))
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(&p).unwrap())
            })
            .collect();
        files.sort();
        assert!(
            !files.is_empty(),
            "the game has scripts in {}",
            dir.display()
        );
        files
    }

    /// Every comment a file holds: its `//` and `/* */` comments and its nodes' own comments.
    fn comments_in(text: &str) -> Vec<String> {
        let mut found: Vec<String> = ron_comments::collect(text, |_, _| None)
            .into_iter()
            .map(|c| c.text)
            .collect();
        let graph = ScriptGraph::from_ron(text).unwrap();
        found.extend(graph.nodes.iter().filter_map(|n| n.comment.clone()));
        found
    }

    /// Opens `text` as `name` in a project folder, edits it with `edit`, saves, and returns
    /// what the file then holds.
    fn open_edit_save(
        name: &str,
        text: &str,
        edit: impl FnOnce(&Graph) -> Vec<mer_reflect::patch::Patch>,
    ) -> String {
        static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        crate::register();
        let run = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("mer-graph-comments-{}-{run}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(name), text).unwrap();
        let docs = mer_editor_graph::GraphDocs::new(Some(root.clone()));
        let graph = docs.graph(name).unwrap();
        let mut value = docs.value(name).unwrap();
        for patch in edit(&graph) {
            patch.apply(&mut value).unwrap();
        }
        docs.insert(name, &GraphDoc::from_value(&value).unwrap());
        docs.save(name).unwrap();
        let saved = std::fs::read_to_string(root.join(name)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        saved
    }

    /// The edit the tests make: move the first node, add a node, link nothing.
    fn move_and_add(graph: &Graph) -> Vec<mer_reflect::patch::Patch> {
        let first = graph.doc.nodes[0].id;
        let (_, add) = graph
            .add_node_in("flow.sequence", [900.0, 40.0], "")
            .unwrap();
        vec![graph.move_nodes(&[(first, [-320.0, 12.0])]), add]
    }

    /// Saving a game script from the graph page keeps every comment in it.
    #[test]
    fn a_game_script_keeps_every_comment_through_open_edit_and_save() {
        for (name, text) in game_scripts() {
            let before = comments_in(&text);
            assert!(!before.is_empty(), "{name} has comments");
            let saved = open_edit_save(&name, &text, move_and_add);
            let after = comments_in(&saved);
            for comment in &before {
                assert!(
                    after.contains(comment),
                    "{name} keeps {comment:?}:\n{saved}"
                );
            }
            assert!(
                saved.starts_with(&before[0]),
                "{name} still starts with its header"
            );
            let graph = ScriptGraph::from_ron(&saved).unwrap();
            assert_eq!(
                graph.nodes.len(),
                ScriptGraph::from_ron(&text).unwrap().nodes.len() + 1,
                "{name} holds the edit"
            );
            assert_eq!(graph.nodes[0].pos, [-320.0, 12.0]);
            // Opening and saving again changes nothing.
            let again = open_edit_save(&name, &saved, |_| Vec::new());
            assert_eq!(again, saved, "{name} saves the same twice");
        }
    }

    /// Comments anywhere in a script stay with the node, link or section they were written by,
    /// and a deleted node's comment moves to the end of the nodes.
    #[test]
    fn comments_stay_by_what_they_describe_when_the_graph_changes() {
        let (name, text) = game_scripts()
            .into_iter()
            .find(|(name, _)| name == "tier-gates.mgraph")
            .unwrap();
        // Comments in every kind of place: before and after nodes, inside one, on links,
        // before a section, at the end of a list and of the file.
        let mut hand = String::new();
        for line in text.lines() {
            let t = line.trim_start();
            if let Some(rest) = t.strip_prefix("(id: ") {
                let id = rest.split(',').next().unwrap();
                hand.push_str(&format!("        // before node {id}\n"));
                if id == "4" {
                    let line = line.replacen("kind:", "/* inside node 4 */ kind:", 1);
                    hand.push_str(&format!("{line}\n"));
                    continue;
                }
                hand.push_str(&format!("{line} // after node {id}\n"));
                continue;
            }
            if t.starts_with("(from: (node: 1,") {
                hand.push_str(&format!("{line} // the event starts the check\n"));
                continue;
            }
            if t.starts_with("links:") {
                hand.push_str("    // The links, outputs to inputs.\n");
            }
            if t == "]," && hand.contains("links:") && !hand.contains("end of links") {
                hand.push_str("        // end of links\n");
            }
            hand.push_str(&format!("{line}\n"));
        }
        hand.push_str("// The end of the tier gates.\n");
        let before = comments_in(&hand);
        assert_eq!(before.len(), 2 + 8 * 2 + 1 + 1 + 1 + 1 + 2, "{hand}");

        let saved = open_edit_save(&name, &hand, |graph| {
            let (_, add) = graph
                .add_node_in("flow.sequence", [900.0, 40.0], "")
                .unwrap();
            // Each patch is made against the graph as opened, so the add goes first (it
            // appends) and the delete last.
            vec![
                add,
                graph.move_nodes(&[(NodeId(2), [-320.0, 12.0])]),
                graph.remove_nodes(&[NodeId(6)]).unwrap(),
            ]
        });
        let after = comments_in(&saved);
        for comment in &before {
            assert!(after.contains(comment), "keeps {comment:?}:\n{saved}");
        }
        let line_of = |needle: &str| saved.lines().position(|l| l.contains(needle)).unwrap();
        for id in [1, 2, 3, 5, 7, 8] {
            // The node starts on the line after its comment, and the trailing comment ends it.
            let node = saved
                .lines()
                .position(|l| l.trim() == format!("id: {id},"))
                .unwrap();
            assert_eq!(
                line_of(&format!("// before node {id}")),
                node - 2,
                "{saved}"
            );
            assert!(saved
                .lines()
                .nth(line_of(&format!("// after node {id}")))
                .unwrap()
                .trim_start()
                .starts_with("),"));
            assert!(line_of(&format!("// after node {id}")) > node);
        }
        // Node 4's inside comment sits just before it; node 6 is gone and its comments end
        // the nodes list.
        let four = saved.lines().position(|l| l.trim() == "id: 4,").unwrap();
        assert_eq!(line_of("/* inside node 4 */"), four - 2);
        let links = line_of("links:");
        assert!(line_of("// before node 6") < links && line_of("// before node 6") > four);
        assert_eq!(line_of("// The links, outputs to inputs."), links - 1);
        assert!(line_of("// end of links") > line_of("// the event starts the check"));
        assert!(
            saved.ends_with(")\n// The end of the tier gates.\n"),
            "{saved}"
        );
        // Opening and saving again changes nothing.
        let again = open_edit_save(&name, &saved, |_| Vec::new());
        assert_eq!(again, saved);
    }
}
