//! The `graph.*` editor commands. Every graph edit is one of these, run through the shell's
//! dispatcher, so it lands as one transaction with its inverse and undoes as one step. The
//! shell's `editor` agent surface serves each as `editor_cmd_graph_<verb>`.
//!
//! Commands name the graph by its project path (`asset`). They read and write the document
//! value at `TxTarget::Asset`, and their changes belong to the document `graph:<asset>`, so
//! `Ctrl Z` on a graph undoes that graph's edits.

use std::collections::BTreeMap;

use euc_agent_surface::Permission;
use euc_editor_core::{
    CommandCtx, CommandError, CommandInfo, CommandSpec, DocumentId, EditorCommand, EditorPlugin,
    EditorRegistry, TxTarget, Undo,
};
use euc_reflect::{Path, Value};
use serde_json::{json, Value as Json};

use crate::doc::{GraphDoc, TOP};
use crate::json::{json_to_value, value_like, value_to_json};
use crate::model::{Graph, GraphModel};
use crate::registry::{adapter_for, registered};
use crate::types::{GraphDiagnostic, GraphDomain, GraphError, Link, NodeId};

/// The document a graph's edits belong to.
pub fn graph_document(asset: &str) -> DocumentId {
    DocumentId::new(format!("graph:{asset}"))
}

/// The store target holding a graph.
pub fn graph_target(asset: &str) -> TxTarget {
    TxTarget::asset(asset)
}

fn fail(error: GraphError) -> CommandError {
    CommandError::new(error.to_string())
}

fn arg_err(what: &str) -> CommandError {
    CommandError::new(what.to_string())
}

/// Reads a graph through the command's store.
pub fn load(ctx: &CommandCtx<'_>, asset: &str) -> Result<Graph, CommandError> {
    let value = ctx.read(&graph_target(asset))?;
    Graph::from_value(asset, &value).map_err(fail)
}

fn apply(
    ctx: &mut CommandCtx<'_>,
    asset: &str,
    patch: &euc_reflect::Patch,
) -> Result<(), CommandError> {
    ctx.set_document(graph_document(asset));
    if !patch.is_empty() {
        ctx.apply_patch(&graph_target(asset), patch)?;
    }
    Ok(())
}

fn str_arg(args: &Json, name: &str) -> Result<String, CommandError> {
    args.get(name)
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| arg_err(&format!("{name} is required")))
}

fn id_of(json: &Json) -> Option<NodeId> {
    match json {
        Json::Number(n) => n.as_u64().map(NodeId),
        Json::String(s) => s.parse().ok().map(NodeId),
        _ => None,
    }
}

fn ids_arg(args: &Json, name: &str) -> Result<Vec<NodeId>, CommandError> {
    args.get(name)
        .and_then(Json::as_array)
        .ok_or_else(|| arg_err(&format!("{name} must be a list of node ids")))?
        .iter()
        .map(|v| id_of(v).ok_or_else(|| arg_err(&format!("{name} must be a list of node ids"))))
        .collect()
}

fn pos_of(json: &Json) -> Option<[f32; 2]> {
    let items = json.as_array()?;
    if items.len() != 2 {
        return None;
    }
    Some([items[0].as_f64()? as f32, items[1].as_f64()? as f32])
}

fn rect_of(json: &Json) -> Option<[f32; 4]> {
    let items = json.as_array()?;
    if items.len() != 4 {
        return None;
    }
    let mut out = [0.0; 4];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item.as_f64()? as f32;
    }
    Some(out)
}

/// A stable key for merging runs of the same drag into one undo step.
fn merge_key(parts: &[&str]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.bytes().chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

fn asset_schema() -> Json {
    json!({"type": "string", "description": "The graph's project path, such as content/graphs/rock.mgraph."})
}

fn id_schema() -> Json {
    json!({"type": "integer", "minimum": 1, "description": "A node id."})
}

fn schema(properties: Json, required: &[&str]) -> Json {
    let mut properties = properties;
    properties["asset"] = asset_schema();
    let mut required: Vec<&str> = required.to_vec();
    required.insert(0, "asset");
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn diagnostics_json(diagnostics: &[GraphDiagnostic]) -> Json {
    serde_json::to_value(diagnostics).unwrap_or(Json::Null)
}

/// A node's value path: `/params/alpha`, or a bare parameter name for `/params/<name>`.
fn node_path(text: &str) -> Result<Path, CommandError> {
    let text = if text.starts_with('/') {
        text.to_string()
    } else {
        format!("/params/{text}")
    };
    Path::parse(&text).map_err(|e| CommandError::new(e.to_string()))
}

/// The document as JSON for agents: `{domain, subgraphs, nodes, links, comments, extra}`.
pub fn graph_json(graph: &Graph, ids: Option<&[NodeId]>) -> Json {
    let keep = |id: NodeId| ids.is_none_or(|ids| ids.contains(&id));
    let doc = &graph.doc;
    let nodes: Vec<Json> = doc
        .nodes
        .iter()
        .filter(|n| keep(n.id))
        .map(|n| {
            let pins = graph.pins(n);
            json!({
                "id": n.id.0,
                "kind": n.kind,
                "title": graph.title(n),
                "pos": n.pos,
                "graph": n.graph,
                "params": value_to_json(&n.params),
                "defaults": value_to_json(&n.defaults),
                "comment": n.comment,
                "inputs": pins.inputs.iter().map(|p| json!({"name": p.name, "type": p.ty.name()})).collect::<Vec<_>>(),
                "outputs": pins.outputs.iter().map(|p| json!({"name": p.name, "type": p.ty.name()})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let links: Vec<Json> = doc
        .links
        .iter()
        .filter(|l| keep(l.from) || keep(l.to))
        .map(|l| {
            json!({
                "from": l.from.0, "from_pin": l.from_pin, "to": l.to.0, "to_pin": l.to_pin,
                "params": value_to_json(&l.params),
            })
        })
        .collect();
    json!({
        "asset": graph.asset,
        "domain": doc.domain.as_str(),
        "subgraphs": doc.subgraphs.iter().map(|s| json!({"id": s.id, "title": s.title, "domain": s.domain.as_str()})).collect::<Vec<_>>(),
        "nodes": nodes,
        "links": links,
        "comments": doc.comments.iter().map(|c| json!({"id": c.id.0, "text": c.text, "rect": c.rect, "graph": c.graph})).collect::<Vec<_>>(),
        "extra": value_to_json(&doc.extra),
    })
}

// ---------- Reads ----------

/// `graph.open`: opens a graph asset and says what it holds.
pub struct OpenGraph {
    pub asset: String,
}

impl EditorCommand for OpenGraph {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Open {}", self.asset)
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let graph = load(ctx, &self.asset)?;
        let diagnostics = graph.validate();
        ctx.set_result(json!({
            "asset": self.asset,
            "domain": graph.doc.domain.as_str(),
            "title": graph.doc.domain.title(),
            "subgraphs": graph.doc.subgraphs.iter().map(|s| json!({"id": s.id, "title": s.title, "domain": s.domain.as_str()})).collect::<Vec<_>>(),
            "nodes": graph.doc.nodes.len(),
            "links": graph.doc.links.len(),
            "comments": graph.doc.comments.len(),
            "errors": diagnostics.iter().filter(|d| d.severity == crate::types::Severity::Error).count(),
            "preview": graph.preview(),
        }));
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for OpenGraph {
    const ID: &'static str = "graph.open";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Open a graph", "Opens a material, animation or script graph and says what it holds: its domain, subgraphs, counts and errors.")
            .args(schema(json!({}), &[]))
            .undo(Undo::ReadOnly)
            .permission(Permission::AssetRead)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            asset: str_arg(args, "asset")?,
        })
    }
}

/// `graph.describe`: the graph's nodes, pins, links and comments.
pub struct DescribeGraph {
    pub asset: String,
    pub nodes: Option<Vec<NodeId>>,
    pub text: bool,
}

impl EditorCommand for DescribeGraph {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Describe {}", self.asset)
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let graph = load(ctx, &self.asset)?;
        let ids = self.nodes.as_deref();
        ctx.set_result(if self.text {
            json!({"text": graph.to_text(ids)})
        } else {
            graph_json(&graph, ids)
        });
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for DescribeGraph {
    const ID: &'static str = "graph.describe";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Describe a graph", "The graph's nodes with their pins and parameters, its links, comments and subgraphs, as JSON or as compact text. Optionally only some nodes.")
            .args(schema(json!({
                "nodes": {"type": "array", "items": id_schema()},
                "format": {"type": "string", "enum": ["json", "text"]}
            }), &[]))
            .undo(Undo::ReadOnly)
            .permission(Permission::AssetRead)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            asset: str_arg(args, "asset")?,
            nodes: match args.get("nodes") {
                Some(_) => Some(ids_arg(args, "nodes")?),
                None => None,
            },
            text: args.get("format").and_then(Json::as_str) == Some("text"),
        })
    }
}

/// `graph.diff`: how one graph differs from another, or from its saved file.
pub struct DiffGraphs {
    /// The graph before; for one asset, its saved file.
    pub before: String,
    pub after: String,
}

impl EditorCommand for DiffGraphs {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Compare {} with {}", self.after, self.before)
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let before = GraphDoc::from_value(&ctx.read(&TxTarget::Asset {
            id: self.before.clone(),
        })?)
        .map_err(fail)?;
        let after = load(ctx, &self.after)?.doc;
        ctx.set_result(crate::diff::diff(&before, &after).to_json());
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for DiffGraphs {
    const ID: &'static str = "graph.diff";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Compare graphs",
            "How a graph differs from another, by node id: nodes added, removed, moved and changed (as patches), links and comment boxes. Pass asset_a and asset_b, or asset alone to compare the open graph with its saved file.",
        )
        .args(json!({
            "type": "object",
            "properties": {
                "asset": asset_schema(),
                "asset_a": {"type": "string", "description": "The graph before, a project path."},
                "asset_b": {"type": "string", "description": "The graph after, a project path."}
            },
            "additionalProperties": false
        }))
        .undo(Undo::ReadOnly)
        .permission(Permission::AssetRead)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let text = |name: &str| args.get(name).and_then(Json::as_str).map(str::to_string);
        match (text("asset_a"), text("asset_b"), text("asset")) {
            (Some(before), Some(after), _) => Ok(Self { before, after }),
            (Some(_), None, _) | (None, Some(_), _) => {
                Err(arg_err("asset_a and asset_b go together"))
            }
            (None, None, Some(asset)) => Ok(Self {
                before: crate::store::saved_target_id(&asset),
                after: asset,
            }),
            (None, None, None) => Err(arg_err("asset, or asset_a and asset_b, is required")),
        }
    }
}

/// `graph.catalogue`: a domain's node kinds.
pub struct Catalogue {
    pub domain: String,
}

impl EditorCommand for Catalogue {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Node kinds of {}", self.domain)
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let domain = GraphDomain::parse(&self.domain)
            .ok_or_else(|| fail(GraphError::UnknownDomain(self.domain.clone())))?;
        let adapter = adapter_for(domain)
            .ok_or_else(|| fail(GraphError::UnknownDomain(self.domain.clone())))?;
        let kinds: Vec<Json> = adapter
            .catalogue()
            .iter()
            .filter(|d| d.domain == domain)
            .map(|d| d.to_json())
            .collect();
        ctx.set_result(Json::Array(kinds));
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for Catalogue {
    const ID: &'static str = "graph.catalogue";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "List node kinds", "Every node kind of a graph domain, with its pins, parameters and their JSON Schema, and docs.")
            .args(json!({
                "type": "object",
                "properties": {"domain": {"type": "string", "description": "material, anim.blend, anim.state_machine, script or test.math."}},
                "required": ["domain"],
                "additionalProperties": false
            }))
            .undo(Undo::ReadOnly)
            .permission(Permission::AssetRead)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            domain: str_arg(args, "domain")?,
        })
    }
}

/// `graph.domains`: the graph domains this editor opens.
pub struct Domains;

impl EditorCommand for Domains {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Graph domains".into()
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let list: Vec<Json> = registered()
            .iter()
            .map(|a| {
                json!({
                    "domain": a.domain().as_str(),
                    "title": a.domain().title(),
                    "domains": a.domains().iter().map(|d| d.as_str()).collect::<Vec<_>>(),
                    "asset_types": a.extensions(),
                    "preview": a.preview(),
                })
            })
            .collect();
        ctx.set_result(Json::Array(list));
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for Domains {
    const ID: &'static str = "graph.domains";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "List graph domains",
            "The graph domains this editor opens, with their file extensions and previews.",
        )
        .undo(Undo::ReadOnly)
        .permission(Permission::AssetRead)
    }
    fn from_args(_args: &Json) -> Result<Self, CommandError> {
        Ok(Self)
    }
}

/// `graph.validate`: the domain's checks on the graph as it is.
pub struct Validate {
    pub asset: String,
}

impl EditorCommand for Validate {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Validate {}", self.asset)
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let graph = load(ctx, &self.asset)?;
        ctx.set_result(diagnostics_json(&graph.validate()));
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for Validate {
    const ID: &'static str = "graph.validate";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Validate a graph", "Runs the domain's checks (for materials, the material compiler's) and lists errors and warnings by node and pin.")
            .args(schema(json!({}), &[]))
            .undo(Undo::ReadOnly)
            .permission(Permission::AssetRead)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            asset: str_arg(args, "asset")?,
        })
    }
}

// ---------- Edits ----------

/// One edit in a [`GraphEdit`] batch.
#[derive(Clone, Debug, PartialEq)]
pub enum EditOp {
    AddNode {
        kind: String,
        pos: [f32; 2],
        graph: String,
        params: Option<Json>,
        /// A name later ops use for the new node: `"$name"`.
        name: Option<String>,
    },
    Remove {
        nodes: Vec<NodeRef>,
    },
    Link {
        from: NodeRef,
        from_pin: String,
        to: NodeRef,
        to_pin: String,
    },
    Unlink {
        from: NodeRef,
        from_pin: String,
        to: NodeRef,
        to_pin: String,
    },
    SetValue {
        node: NodeRef,
        path: String,
        value: Json,
    },
    SetLink {
        from: NodeRef,
        from_pin: String,
        to: NodeRef,
        to_pin: String,
        params: Json,
    },
    SetExtra {
        path: String,
        value: Json,
    },
    Move {
        node: NodeRef,
        pos: [f32; 2],
    },
    Comment {
        id: Option<NodeId>,
        text: Option<String>,
        rect: Option<[f32; 4]>,
        graph: String,
    },
    /// Pastes copied nodes with new ids, their top-left corner at `at`.
    Paste {
        text: String,
        at: [f32; 2],
        graph: String,
    },
    /// Adds a subgraph, such as a new state machine, with the nodes its domain starts with.
    AddSubgraph {
        sub: crate::doc::Subgraph,
    },
}

/// A node by id, or by the name an earlier op in the same batch gave a new node.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeRef {
    Id(NodeId),
    Name(String),
}

impl NodeRef {
    fn parse(json: Option<&Json>, what: &str) -> Result<NodeRef, CommandError> {
        match json {
            Some(Json::String(text)) if text.starts_with('$') => {
                Ok(NodeRef::Name(text[1..].to_string()))
            }
            Some(other) => id_of(other)
                .map(NodeRef::Id)
                .ok_or_else(|| arg_err(&format!("{what} must be a node id or \"$name\""))),
            None => Err(arg_err(&format!("{what} is required"))),
        }
    }

    fn resolve(&self, names: &BTreeMap<String, NodeId>) -> Result<NodeId, CommandError> {
        match self {
            NodeRef::Id(id) => Ok(*id),
            NodeRef::Name(name) => names
                .get(name)
                .copied()
                .ok_or_else(|| arg_err(&format!("no node was added as ${name} before this op"))),
        }
    }
}

impl EditOp {
    /// Reads one op: `{op: "add_node", kind, pos?, graph?, params?, name?}`, `{op: "remove",
    /// nodes}`, `{op: "link" | "unlink", from, from_pin, to, to_pin}`, `{op: "set_value",
    /// node, path, value}`, `{op: "set_link", from, from_pin, to, to_pin, params}`,
    /// `{op: "set_extra", path, value}`, `{op: "move", node, pos}` or
    /// `{op: "comment", id?, text?, rect?, graph?}`, `{op: "paste", text, at?, graph?}` or
    /// `{op: "add_subgraph", id, title?, domain}`.
    pub fn parse(op: &Json) -> Result<EditOp, CommandError> {
        let name = op.get("op").and_then(Json::as_str).unwrap_or("");
        let text = |field: &str| str_arg(op, field);
        let graph = op
            .get("graph")
            .and_then(Json::as_str)
            .unwrap_or(TOP)
            .to_string();
        let ends = || -> Result<(NodeRef, String, NodeRef, String), CommandError> {
            Ok((
                NodeRef::parse(op.get("from"), "from")?,
                text("from_pin")?,
                NodeRef::parse(op.get("to"), "to")?,
                text("to_pin")?,
            ))
        };
        Ok(match name {
            "add_node" => EditOp::AddNode {
                kind: text("kind")?,
                pos: op.get("pos").and_then(pos_of).unwrap_or([0.0, 0.0]),
                graph,
                params: op.get("params").cloned(),
                name: op
                    .get("name")
                    .and_then(Json::as_str)
                    .map(|s| s.trim_start_matches('$').to_string()),
            },
            "remove" => EditOp::Remove {
                nodes: op
                    .get("nodes")
                    .and_then(Json::as_array)
                    .ok_or_else(|| arg_err("remove needs nodes"))?
                    .iter()
                    .map(|n| NodeRef::parse(Some(n), "nodes"))
                    .collect::<Result<_, _>>()?,
            },
            "link" | "unlink" => {
                let (from, from_pin, to, to_pin) = ends()?;
                if name == "link" {
                    EditOp::Link {
                        from,
                        from_pin,
                        to,
                        to_pin,
                    }
                } else {
                    EditOp::Unlink {
                        from,
                        from_pin,
                        to,
                        to_pin,
                    }
                }
            }
            "set_value" => EditOp::SetValue {
                node: NodeRef::parse(op.get("node"), "node")?,
                path: text("path")?,
                value: op.get("value").cloned().unwrap_or(Json::Null),
            },
            "set_link" => {
                let (from, from_pin, to, to_pin) = ends()?;
                EditOp::SetLink {
                    from,
                    from_pin,
                    to,
                    to_pin,
                    params: op.get("params").cloned().unwrap_or(Json::Null),
                }
            }
            "set_extra" => EditOp::SetExtra {
                path: text("path")?,
                value: op.get("value").cloned().unwrap_or(Json::Null),
            },
            "move" => EditOp::Move {
                node: NodeRef::parse(op.get("node"), "node")?,
                pos: op
                    .get("pos")
                    .and_then(pos_of)
                    .ok_or_else(|| arg_err("move needs pos [x, y]"))?,
            },
            "paste" => EditOp::Paste {
                text: text("text")?,
                at: op.get("at").and_then(pos_of).unwrap_or([0.0, 0.0]),
                graph,
            },
            "comment" => EditOp::Comment {
                id: op.get("id").and_then(id_of),
                text: op.get("text").and_then(Json::as_str).map(str::to_string),
                rect: op.get("rect").and_then(rect_of),
                graph,
            },
            "add_subgraph" => {
                let id = text("id")?;
                let domain = text("domain")?;
                EditOp::AddSubgraph {
                    sub: crate::doc::Subgraph {
                        title: op
                            .get("title")
                            .and_then(Json::as_str)
                            .map_or_else(|| id.clone(), str::to_string),
                        id,
                        domain: GraphDomain::parse(&domain)
                            .ok_or_else(|| arg_err(&format!("unknown domain `{domain}`")))?,
                    },
                }
            }
            other => return Err(arg_err(&format!("unknown op `{other}`"))),
        })
    }
}

/// What a batch of edits made.
#[derive(Default)]
struct Applied {
    added: Vec<NodeId>,
    names: BTreeMap<String, NodeId>,
    converted: Vec<NodeId>,
}

fn run_op(
    ctx: &mut CommandCtx<'_>,
    asset: &str,
    op: &EditOp,
    applied: &mut Applied,
) -> Result<(), CommandError> {
    let graph = load(ctx, asset)?;
    let names = &applied.names;
    let patch = match op {
        EditOp::AddNode {
            kind,
            pos,
            graph: sub,
            params,
            name,
        } => {
            if *sub != TOP && !graph.doc.subgraphs.iter().any(|s| s.id == *sub) {
                return Err(arg_err(&format!("there is no subgraph {sub}")));
            }
            let (id, mut patch) = graph.add_node_in(kind, *pos, sub).map_err(fail)?;
            if let Some(params) = params {
                // Given parameters go over the kind's defaults.
                if let Some(euc_reflect::PatchOp::Insert { value, .. }) = patch.ops.first_mut() {
                    if let Value::Struct { fields, .. } = value {
                        if let Some((_, slot)) = fields.iter_mut().find(|(n, _)| n == "params") {
                            let merged = merge_params(slot, params);
                            *slot = merged;
                        }
                    }
                    let node = crate::doc::DocNode::from_value(value).map_err(fail)?;
                    graph
                        .adapter()
                        .check_node(&node)
                        .map_err(|why| arg_err(&why))?;
                }
            }
            applied.added.push(id);
            if let Some(name) = name {
                applied.names.insert(name.clone(), id);
            }
            patch
        }
        EditOp::Remove { nodes } => {
            let ids: Vec<NodeId> = nodes
                .iter()
                .map(|n| n.resolve(names))
                .collect::<Result<_, _>>()?;
            graph.remove(&ids).map_err(fail)?
        }
        EditOp::Link {
            from,
            from_pin,
            to,
            to_pin,
        } => {
            let link = Link::new(from.resolve(names)?, from_pin, to.resolve(names)?, to_pin);
            let (patch, converted) = graph.connect_with(&link).map_err(fail)?;
            applied.converted.extend(converted);
            patch
        }
        EditOp::Unlink {
            from,
            from_pin,
            to,
            to_pin,
        } => {
            let link = Link::new(from.resolve(names)?, from_pin, to.resolve(names)?, to_pin);
            graph.disconnect(&link).map_err(fail)?
        }
        EditOp::SetValue { node, path, value } => {
            let id = node.resolve(names)?;
            let path = node_path(path)?;
            let current = graph
                .doc
                .node(id)
                .ok_or_else(|| fail(GraphError::UnknownNode(id)))?
                .to_value();
            let value = match path.get(&current) {
                Some(like) => value_like(value, like),
                None => json_to_value(value),
            };
            graph.set_node_value(id, &path, value).map_err(fail)?
        }
        EditOp::SetLink {
            from,
            from_pin,
            to,
            to_pin,
            params,
        } => {
            let link = Link::new(from.resolve(names)?, from_pin, to.resolve(names)?, to_pin);
            let like = graph
                .doc
                .link_index(&link)
                .map(|at| graph.doc.links[at].params.clone())
                .unwrap_or(Value::Unit);
            graph
                .set_link_params(&link, value_like(params, &like))
                .map_err(fail)?
        }
        EditOp::SetExtra { path, value } => {
            let path = Path::parse(path).map_err(|e| CommandError::new(e.to_string()))?;
            let like = path.get(&graph.doc.extra).cloned();
            let value = match &like {
                Some(like) => value_like(value, like),
                None => json_to_value(value),
            };
            let op = match like {
                Some(like) if std::mem::discriminant(&like) == std::mem::discriminant(&value) => {
                    euc_reflect::PatchOp::Set { path, value }
                }
                _ => euc_reflect::PatchOp::Replace { path, value },
            };
            graph
                .set_extra(&euc_reflect::Patch::new(vec![op]))
                .map_err(fail)?
        }
        EditOp::Move { node, pos } => graph.move_nodes(&[(node.resolve(names)?, *pos)]),
        EditOp::Paste {
            text,
            at,
            graph: sub,
        } => {
            let pasted = graph.paste(text, *at, sub).map_err(fail)?;
            applied.added.extend(pasted.nodes);
            applied.added.extend(pasted.comments);
            pasted.patch
        }
        EditOp::AddSubgraph { sub } => graph.add_subgraph(sub).map_err(fail)?,
        EditOp::Comment {
            id,
            text,
            rect,
            graph: sub,
        } => match id {
            Some(id) => graph
                .edit_comment(*id, text.as_deref(), *rect)
                .map_err(fail)?,
            None => {
                let (id, patch) = graph.add_comment(
                    text.as_deref().unwrap_or("Comment"),
                    rect.unwrap_or([0.0, 0.0, 240.0, 160.0]),
                    sub,
                );
                applied.added.push(id);
                patch
            }
        },
    };
    apply(ctx, asset, &patch)
}

fn merge_params(defaults: &Value, given: &Json) -> Value {
    match (defaults, given) {
        (Value::Struct { name, fields }, Json::Object(map)) => {
            let mut fields = fields.clone();
            for (key, item) in map {
                match fields.iter_mut().find(|(n, _)| n == key) {
                    Some((_, slot)) => *slot = merge_params(slot, item),
                    None => fields.push((key.clone(), json_to_value(item))),
                }
            }
            Value::Struct {
                name: name.clone(),
                fields,
            }
        }
        (like, item) => value_like(item, like),
    }
}

fn op_label(op: &EditOp) -> &'static str {
    match op {
        EditOp::AddNode { .. } => "Add node",
        EditOp::Remove { .. } => "Delete",
        EditOp::Link { .. } => "Connect",
        EditOp::Unlink { .. } => "Disconnect",
        EditOp::SetValue { .. } | EditOp::SetLink { .. } | EditOp::SetExtra { .. } => "Set value",
        EditOp::Move { .. } => "Move",
        EditOp::Comment { .. } => "Comment",
        EditOp::Paste { .. } => "Paste",
        EditOp::AddSubgraph { .. } => "Add subgraph",
    }
}

/// `graph.edit`: a batch of edits as one transaction. The node-level commands below are this
/// with one op.
pub struct GraphEdit {
    pub asset: String,
    pub ops: Vec<EditOp>,
    pub label: Option<String>,
    /// Set for drags, so a run of moves or value changes is one undo step.
    pub merge: Option<u64>,
}

impl GraphEdit {
    pub fn new(asset: impl Into<String>, ops: Vec<EditOp>) -> Self {
        Self {
            asset: asset.into(),
            ops,
            label: None,
            merge: None,
        }
    }

    pub fn labelled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Merges with the next run of the same drag.
    pub fn merging(mut self, parts: &[&str]) -> Self {
        let mut all = vec![self.asset.as_str()];
        all.extend_from_slice(parts);
        self.merge = Some(merge_key(&all));
        self
    }
}

impl EditorCommand for GraphEdit {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        match self.ops.as_slice() {
            [one] => op_label(one).to_string(),
            ops => format!("Edit graph ({} changes)", ops.len()),
        }
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetWrite
    }
    fn merge_key(&self) -> Option<u64> {
        self.merge
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let mut applied = Applied::default();
        for (at, op) in self.ops.iter().enumerate() {
            run_op(ctx, &self.asset, op, &mut applied)
                .map_err(|e| CommandError::new(format!("op {at}: {}", e.0)))?;
        }
        ctx.set_document(graph_document(&self.asset));
        let graph = load(ctx, &self.asset)?;
        ctx.set_result(json!({
            "new_node_ids": applied.added.iter().map(|id| id.0).collect::<Vec<_>>(),
            "names": applied.names.iter().map(|(k, v)| (k.clone(), json!(v.0))).collect::<serde_json::Map<_, _>>(),
            "conversions": applied.converted.iter().map(|id| id.0).collect::<Vec<_>>(),
            "diagnostics": diagnostics_json(&graph.validate()),
        }));
        Ok(Undo::Tracked)
    }
}

impl CommandSpec for GraphEdit {
    const ID: &'static str = "graph.edit";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Edit a graph", "Applies a list of graph edits as one undoable change: add_node (with a $name later ops can use), remove, link, unlink, set_value, set_link, set_extra, move, comment, paste and add_subgraph. Returns the new node ids and the graph's diagnostics after the edit.")
            .args(schema(json!({
                "ops": {"type": "array", "minItems": 1, "items": {
                    "type": "object",
                    "properties": {
                        "op": {"type": "string", "enum": ["add_node", "remove", "link", "unlink", "set_value", "set_link", "set_extra", "move", "comment", "paste", "add_subgraph"]},
                        "kind": {"type": "string"}, "name": {"type": "string"}, "graph": {"type": "string"},
                        "pos": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
                        "params": {}, "nodes": {"type": "array"},
                        "from": {}, "from_pin": {"type": "string"}, "to": {}, "to_pin": {"type": "string"},
                        "node": {}, "path": {"type": "string"}, "value": {},
                        "id": {}, "text": {"type": "string"},
                        "title": {"type": "string"}, "domain": {"type": "string"},
                        "at": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
                        "rect": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4}
                    },
                    "required": ["op"]
                }},
                "label": {"type": "string"}
            }), &["ops"]))
            .permission(Permission::AssetWrite)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let ops = args
            .get("ops")
            .and_then(Json::as_array)
            .ok_or_else(|| arg_err("ops is required"))?
            .iter()
            .map(EditOp::parse)
            .collect::<Result<_, _>>()?;
        Ok(Self {
            asset: str_arg(args, "asset")?,
            ops,
            label: args.get("label").and_then(Json::as_str).map(str::to_string),
            merge: None,
        })
    }
}

macro_rules! single_op_command {
    ($name:ident, $id:literal, $label:literal, $help:literal, $props:expr, $required:expr, |$args:ident| $op:expr, $merge:expr) => {
        #[doc = concat!("`", $id, "`: ", $help)]
        pub struct $name(pub GraphEdit);

        impl EditorCommand for $name {
            fn id(&self) -> &'static str {
                Self::ID
            }
            fn label(&self) -> String {
                self.0.label()
            }
            fn required_permission(&self) -> Permission {
                Permission::AssetWrite
            }
            fn merge_key(&self) -> Option<u64> {
                self.0.merge
            }
            fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
                self.0.execute(ctx)
            }
        }

        impl CommandSpec for $name {
            const ID: &'static str = $id;
            fn info() -> CommandInfo {
                CommandInfo::new(Self::ID, $label, $help)
                    .args(schema($props, $required))
                    .permission(Permission::AssetWrite)
            }
            fn from_args($args: &Json) -> Result<Self, CommandError> {
                let op: EditOp = $op?;
                let asset = str_arg($args, "asset")?;
                let merge: Option<Vec<String>> = $merge;
                let mut edit = GraphEdit::new(asset, vec![op]);
                if let Some(parts) = merge {
                    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
                    edit = edit.merging(&parts);
                }
                if let Some(label) = $args.get("label").and_then(Json::as_str) {
                    edit = edit.labelled(label);
                }
                Ok(Self(edit))
            }
        }
    };
}

fn with_op(args: &Json, op: &str) -> Json {
    let mut copy = args.clone();
    copy["op"] = json!(op);
    copy
}

single_op_command!(
    AddNode,
    "graph.add_node",
    "Add a graph node",
    "Adds a node of a kind from graph.catalogue at a position, optionally in a subgraph and with parameters over the kind's defaults.",
    json!({
        "kind": {"type": "string"},
        "pos": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
        "graph": {"type": "string", "description": "A subgraph id; the top graph when left out."},
        "params": {"type": "object"},
        "label": {"type": "string"}
    }),
    &["kind"],
    |args| EditOp::parse(&with_op(args, "add_node")),
    None
);

single_op_command!(
    RemoveNodes,
    "graph.remove",
    "Delete graph nodes",
    "Deletes nodes and comment boxes by id, with every link that touches the nodes.",
    json!({"nodes": {"type": "array", "items": id_schema(), "minItems": 1}, "label": {"type": "string"}}),
    &["nodes"],
    |args| EditOp::parse(&with_op(args, "remove")),
    None
);

single_op_command!(
    LinkPins,
    "graph.link",
    "Connect two pins",
    "Links an output pin to an input pin. Refuses, with the reason, when the types do not fit or the link would make a loop; puts a conversion node between them where the domain has one; replaces the old link of an input that takes one.",
    json!({"from": id_schema(), "from_pin": {"type": "string"}, "to": id_schema(), "to_pin": {"type": "string"}, "label": {"type": "string"}}),
    &["from", "from_pin", "to", "to_pin"],
    |args| EditOp::parse(&with_op(args, "link")),
    None
);

single_op_command!(
    UnlinkPins,
    "graph.unlink",
    "Disconnect two pins",
    "Removes the link between an output pin and an input pin.",
    json!({"from": id_schema(), "from_pin": {"type": "string"}, "to": id_schema(), "to_pin": {"type": "string"}, "label": {"type": "string"}}),
    &["from", "from_pin", "to", "to_pin"],
    |args| EditOp::parse(&with_op(args, "unlink")),
    None
);

single_op_command!(
    SetValue,
    "graph.set_value",
    "Set a node value",
    "Sets one value in a node: a parameter by name (alpha) or a path from the node (/params/alpha, /defaults/b, /comment). The node must still be a valid domain node. Runs close together on the same value are one undo step.",
    json!({"node": id_schema(), "path": {"type": "string"}, "value": {}, "label": {"type": "string"}}),
    &["node", "path", "value"],
    |args| EditOp::parse(&with_op(args, "set_value")),
    Some(vec![
        args.get("node").map(|n| n.to_string()).unwrap_or_default(),
        args.get("path").and_then(Json::as_str).unwrap_or("").to_string()
    ])
);

single_op_command!(
    MoveNodes,
    "graph.move",
    "Move a graph node",
    "Moves a node to a position in graph space. Runs close together on the same node are one undo step.",
    json!({"node": id_schema(), "pos": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "label": {"type": "string"}}),
    &["node", "pos"],
    |args| EditOp::parse(&with_op(args, "move")),
    Some(vec!["move".to_string(), args.get("node").map(|n| n.to_string()).unwrap_or_default()])
);

single_op_command!(
    CommentBox,
    "graph.comment",
    "Add or change a comment box",
    "Adds a comment box, or changes the text or box of the comment with this id.",
    json!({"id": id_schema(), "text": {"type": "string"}, "rect": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4}, "graph": {"type": "string"}, "label": {"type": "string"}}),
    &[],
    |args| EditOp::parse(&with_op(args, "comment")),
    None
);

single_op_command!(
    PasteNodes,
    "graph.paste",
    "Paste graph nodes",
    "Pastes nodes copied as text, with new ids for every node; links between pasted nodes follow them. Works across documents when every node kind exists in the target graph.",
    json!({"text": {"type": "string"}, "at": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "graph": {"type": "string"}, "label": {"type": "string"}}),
    &["text"],
    |args| EditOp::parse(&with_op(args, "paste")),
    None
);

/// `graph.explain`: the graph or some nodes as compact text with what each node kind does, for
/// an agent to explain. The studio does not explain anything itself.
pub struct Explain {
    pub asset: String,
    pub nodes: Option<Vec<NodeId>>,
}

impl EditorCommand for Explain {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        format!("Explain {}", self.asset)
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetRead
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let graph = load(ctx, &self.asset)?;
        ctx.set_result(json!({
            "text": crate::request::explain_text(&graph, self.nodes.as_deref()),
        }));
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for Explain {
    const ID: &'static str = "graph.explain";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Explain a graph", "The graph, or only some nodes, as compact text followed by what each node kind in it does: what you need to explain it. The editor does not explain it for you.")
            .args(schema(json!({"nodes": {"type": "array", "items": id_schema()}}), &[]))
            .undo(Undo::ReadOnly)
            .permission(Permission::AssetRead)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            asset: str_arg(args, "asset")?,
            nodes: match args.get("nodes") {
                Some(_) => Some(ids_arg(args, "nodes")?),
                None => None,
            },
        })
    }
}

/// `graph.apply_changes`: applies the changes that turn one graph into another onto a third,
/// such as a proposal made from a graph that has been edited since.
pub struct ApplyChanges {
    pub asset: String,
    /// The graph the changes were made from.
    pub base: String,
    /// The graph with the changes.
    pub changed: String,
}

impl EditorCommand for ApplyChanges {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Apply proposal".to_string()
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetWrite
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let ours = load(ctx, &self.asset)?;
        let read = |ctx: &CommandCtx<'_>, path: &str| -> Result<GraphDoc, CommandError> {
            GraphDoc::from_value(&ctx.read(&graph_target(path))?).map_err(fail)
        };
        let base = read(ctx, &self.base)?;
        let changed = read(ctx, &self.changed)?;
        if base.domain != ours.doc.domain || changed.domain != ours.doc.domain {
            return Err(arg_err(&format!(
                "{} is a {} graph; the changes are to a {} graph",
                self.asset,
                ours.doc.domain.title(),
                changed.domain.title()
            )));
        }
        let changes = crate::diff::diff(&base, &changed);
        let merged = crate::diff::apply(&ours.doc, &changes).map_err(|e| {
            arg_err(&format!(
                "the changes no longer fit {}, which was edited since: {e}",
                self.asset
            ))
        })?;
        let patch = euc_reflect::Patch::diff(&ours.doc.to_value(), &merged.to_value());
        apply(ctx, &self.asset, &patch)?;
        let graph = load(ctx, &self.asset)?;
        ctx.set_result(json!({
            "summary": changes.summary(),
            "diagnostics": diagnostics_json(&graph.validate()),
        }));
        Ok(Undo::Tracked)
    }
}

impl CommandSpec for ApplyChanges {
    const ID: &'static str = "graph.apply_changes";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Apply graph changes", "Applies the changes that turn the graph `base` into `changed` onto `asset`, as one undoable change, keeping edits made to `asset` since. Refuses when the changes no longer fit. Used to apply a proposal a person has reviewed.")
            .args(schema(json!({
                "base": {"type": "string", "description": "The project path of the graph the changes were made from."},
                "changed": {"type": "string", "description": "The project path of the graph with the changes."}
            }), &["base", "changed"]))
            .permission(Permission::AssetWrite)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            asset: str_arg(args, "asset")?,
            base: str_arg(args, "base")?,
            changed: str_arg(args, "changed")?,
        })
    }
}

/// `graph.layout`: lays out a graph, one subgraph of it, or a selection.
pub struct LayOut {
    pub asset: String,
    /// The subgraph; the top graph when empty.
    pub graph: String,
    /// Only these nodes, keeping the rest where they are.
    pub nodes: Option<Vec<NodeId>>,
    /// Crossing-reduction passes (`graph.autolayout_sweeps`).
    pub sweeps: u32,
}

impl LayOut {
    pub fn new(asset: impl Into<String>, graph: impl Into<String>, sweeps: u32) -> Self {
        Self {
            asset: asset.into(),
            graph: graph.into(),
            nodes: None,
            sweeps,
        }
    }
}

impl EditorCommand for LayOut {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Lay out".to_string()
    }
    fn required_permission(&self) -> Permission {
        Permission::AssetWrite
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let graph = load(ctx, &self.asset)?;
        if self.graph != TOP && !graph.doc.subgraphs.iter().any(|s| s.id == self.graph) {
            return Err(arg_err(&format!("there is no subgraph {}", self.graph)));
        }
        let patch = crate::layout::layout_patch(
            &graph,
            &self.graph,
            self.nodes.as_deref(),
            self.sweeps.clamp(1, 100),
        );
        apply(ctx, &self.asset, &patch)?;
        ctx.set_result(json!({"moved": patch.ops.len()}));
        Ok(Undo::Tracked)
    }
}

impl CommandSpec for LayOut {
    const ID: &'static str = "graph.layout";
    fn info() -> CommandInfo {
        CommandInfo::new(Self::ID, "Lay out a graph", "Moves nodes so links run left to right with few crossings (layered layout), or, in a state machine, so linked states sit near each other (stress layout). Lays out the top graph, a subgraph, or only some nodes, keeping the rest where they are. One undoable change.")
            .args(schema(json!({
                "graph": {"type": "string", "description": "A subgraph id; the top graph when left out."},
                "nodes": {"type": "array", "items": id_schema(), "description": "Only these nodes."},
                "sweeps": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Crossing-reduction passes; the graph.autolayout_sweeps setting when left out."}
            }), &[]))
            .permission(Permission::AssetWrite)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            asset: str_arg(args, "asset")?,
            graph: args
                .get("graph")
                .and_then(Json::as_str)
                .unwrap_or(TOP)
                .to_string(),
            nodes: match args.get("nodes") {
                Some(_) => Some(ids_arg(args, "nodes")?),
                None => None,
            },
            sweeps: args
                .get("sweeps")
                .and_then(Json::as_u64)
                .map(|s| s as u32)
                .unwrap_or(crate::layout::DEFAULT_SWEEPS),
        })
    }
}

/// Registers the `graph.*` commands.
pub struct GraphPlugin;

impl EditorPlugin for GraphPlugin {
    fn name(&self) -> &'static str {
        "graph"
    }

    fn build(&self, registry: &mut EditorRegistry) {
        registry
            .command::<OpenGraph>()
            .command::<DescribeGraph>()
            .command::<Catalogue>()
            .command::<Domains>()
            .command::<Validate>()
            .command::<GraphEdit>()
            .command::<AddNode>()
            .command::<RemoveNodes>()
            .command::<LinkPins>()
            .command::<UnlinkPins>()
            .command::<SetValue>()
            .command::<MoveNodes>()
            .command::<CommentBox>()
            .command::<PasteNodes>()
            .command::<LayOut>()
            .command::<Explain>()
            .command::<ApplyChanges>()
            .command::<DiffGraphs>();
    }
}

/// The new document a graph starts as, for a new file.
pub fn starter(domain: GraphDomain) -> Result<GraphDoc, GraphError> {
    let adapter =
        adapter_for(domain).ok_or_else(|| GraphError::UnknownDomain(domain.as_str().into()))?;
    let mut doc = adapter.starter();
    crate::layout::place_unplaced(&mut doc, adapter, crate::layout::DEFAULT_SWEEPS);
    Ok(doc)
}
