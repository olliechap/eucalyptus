//! The animation adapter: `euc_animation` graphs (`.magraph`) as a blend tree with one state
//! machine subgraph per machine.
//!
//! The top graph holds the graph's named nodes and an Output node that takes the root. A
//! node's children (a blend's `a` and `b`, a blend space's points) are links into its inputs.
//! A Machine node opens its machine: its states, an Any state for transitions from anywhere,
//! and an Entry linked to the default state. Transitions are links, checked in the order they
//! were made, each with a crossfade duration and its conditions written as text, such as
//! `speed > 0.1 and not crouched` (see [`conditions_text`]).
//!
//! `AnimGraph` names its nodes instead of numbering them, so ids and positions live in the
//! file's `editor` section, keyed by name. A renamed node keeps its id. Binding, evaluation and
//! the checks behind validation are `euc_animation`'s own ([`AnimGraph::bind`]); without the
//! project's rig and clips, validation binds to the test biped with a stand-in for each clip.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_animation::{
    fixture, AnimClip, AnimGraph, BoundGraph, ClipNode, Condition, GraphNode, NodeDecl, NotifyDecl,
    NotifyKind, ParamDecl, ParamKind, Skeleton, SpeedSync, StateDecl, StateMachine, TransitionDecl,
    Weight, GRAPH_VERSION,
};
use euc_editor_graph::doc::{named_id, DocLink};
use euc_editor_graph::editor_section::{folded_links, EditorSection};
use euc_editor_graph::json::{from_value, object, to_value};
use euc_editor_graph::ron_comments::FileComment;
use euc_editor_graph::{
    Compat, DocNode, GraphDiagnostic, GraphDoc, GraphDomain, GraphDomainAdapter, GraphError,
    NodeDesc, NodeFlags, NodeId, NodeKindId, NodePins, PinDesc, PinType, PreviewKind, Subgraph,
    REROUTE, TOP,
};
use euc_reflect::Value;
use serde::{Deserialize, Serialize};

use crate::comments;

pub const OUTPUT: &str = "anim.output";
pub const STATE: &str = "anim.state";
pub const ANY_STATE: &str = "anim.any_state";
pub const ENTRY: &str = "anim.entry";
/// Subgraph ids of machines start with this.
pub const MACHINE: &str = "machine:";

fn clip_type() -> PinType {
    PinType::Domain("anim.clip".into())
}

fn pose_in() -> PinType {
    PinType::AnyOf(vec![PinType::Pose, clip_type()])
}

fn state_type() -> PinType {
    PinType::Domain("anim.state".into())
}

/// The subgraph id of machine `name`.
pub fn machine_id(name: &str) -> String {
    format!("{MACHINE}{name}")
}

fn machine_name(graph: &str) -> Option<&str> {
    graph.strip_prefix(MACHINE)
}

// ---------- Text forms ----------

fn number(text: &str) -> Result<f32, String> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("`{}` is not a number", text.trim()))
}

fn name_ok(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return Err(format!("`{text}` is not a name"));
    }
    Ok(text.to_string())
}

/// A 1D blend space's points: `0, 1.5, 4`.
pub fn points_1d(text: &str) -> Result<Vec<f32>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(',').map(number).collect()
}

/// A 2D blend space's points: `0 0; 1 0; 0 1`.
pub fn points_2d(text: &str) -> Result<Vec<(f32, f32)>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(';')
        .map(|point| {
            let parts: Vec<&str> = point.split_whitespace().collect();
            match parts.as_slice() {
                [x, y] => Ok((number(x)?, number(y)?)),
                _ => Err(format!("`{}` is not an x y pair", point.trim())),
            }
        })
        .collect()
}

fn names(text: &str) -> Result<Vec<String>, String> {
    text.split(',')
        .filter(|n| !n.trim().is_empty())
        .map(name_ok)
        .collect()
}

fn notifies(text: &str) -> Result<Vec<NotifyDecl>, String> {
    text.split(';')
        .filter(|n| !n.trim().is_empty())
        .map(|item| {
            let (what, time) = item
                .split_once('@')
                .ok_or_else(|| format!("`{}` needs `@ time`", item.trim()))?;
            let parts: Vec<&str> = what.split_whitespace().collect();
            let kind = match parts.as_slice() {
                ["footstep", joint] => NotifyKind::Footstep(joint.to_string()),
                ["finished", tag] => NotifyKind::ActionFinished(tag.to_string()),
                ["cue", name] => NotifyKind::Cue(name.to_string()),
                _ => {
                    return Err(format!(
                        "`{}` is not `footstep joint`, `finished tag` or `cue name`",
                        what.trim()
                    ))
                }
            };
            Ok(NotifyDecl {
                time: number(time)?,
                kind,
            })
        })
        .collect()
}

fn notifies_text(list: &[NotifyDecl]) -> String {
    list.iter()
        .map(|n| {
            let what = match &n.kind {
                NotifyKind::Footstep(j) => format!("footstep {j}"),
                NotifyKind::ActionFinished(t) => format!("finished {t}"),
                NotifyKind::Cue(c) => format!("cue {c}"),
            };
            format!("{what} @ {}", n.time)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// A transition's conditions as text, joined by `and`: `grounded`, `not grounded`,
/// `speed > 0.1`, `speed < 0.1`, `gait == 2`, `gait != 2`, `event jump`, `finished`,
/// `exit_time >= 0.8` and `state_time >= 1.5`.
pub fn conditions_text(when: &[Condition]) -> String {
    when.iter()
        .map(|c| match c {
            Condition::IsTrue(p) => p.clone(),
            Condition::IsFalse(p) => format!("not {p}"),
            Condition::Greater(p, v) => format!("{p} > {v}"),
            Condition::Less(p, v) => format!("{p} < {v}"),
            Condition::Equals(p, v) => format!("{p} == {v}"),
            Condition::NotEquals(p, v) => format!("{p} != {v}"),
            Condition::Event(p) => format!("event {p}"),
            Condition::Finished => "finished".into(),
            Condition::ExitTime(v) => format!("exit_time >= {v}"),
            Condition::StateTime(v) => format!("state_time >= {v}"),
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// Reads [`conditions_text`]'s form back.
pub fn conditions(text: &str) -> Result<Vec<Condition>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(" and ")
        .map(|term| {
            let term = term.trim();
            if term == "finished" {
                return Ok(Condition::Finished);
            }
            if let Some(p) = term.strip_prefix("not ") {
                return Ok(Condition::IsFalse(name_ok(p)?));
            }
            if let Some(p) = term.strip_prefix("event ") {
                return Ok(Condition::Event(name_ok(p)?));
            }
            for (op, make) in [(">=", 0u8), ("==", 1), ("!=", 2), (">", 3), ("<", 4)] {
                if let Some((left, right)) = term.split_once(op) {
                    let left = left.trim();
                    return match (make, left) {
                        (0, "exit_time") => Ok(Condition::ExitTime(number(right)?)),
                        (0, "state_time") => Ok(Condition::StateTime(number(right)?)),
                        (0, _) => Err(format!(
                            "`{term}`: only exit_time and state_time take >=; use > for a parameter"
                        )),
                        (1 | 2, _) => {
                            let v = right
                                .trim()
                                .parse::<u32>()
                                .map_err(|_| format!("`{}` is not a whole number", right.trim()))?;
                            let p = name_ok(left)?;
                            Ok(if make == 1 {
                                Condition::Equals(p, v)
                            } else {
                                Condition::NotEquals(p, v)
                            })
                        }
                        (3, _) => Ok(Condition::Greater(name_ok(left)?, number(right)?)),
                        _ => Ok(Condition::Less(name_ok(left)?, number(right)?)),
                    };
                }
            }
            Ok(Condition::IsTrue(name_ok(term)?))
        })
        .collect()
}

// ---------- Node parameters ----------

fn text(params: &Value, name: &str) -> String {
    match params.field(name) {
        Some(Value::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn float(params: &Value, name: &str) -> f32 {
    params
        .field(name)
        .and_then(Value::as_f64)
        .map_or(0.0, |v| v as f32)
}

fn flag(params: &Value, name: &str) -> bool {
    matches!(params.field(name), Some(Value::Bool(true)))
}

fn weight_params(w: &Weight) -> (Value, Value) {
    match w {
        Weight::Const(v) => (Value::F32(*v), Value::Str(String::new())),
        Weight::Param(p) => (Value::F32(0.5), Value::Str(p.clone())),
    }
}

fn weight_of(params: &Value) -> Weight {
    match text(params, "weight_param") {
        p if p.is_empty() => Weight::Const(float(params, "weight")),
        p => Weight::Param(p),
    }
}

/// A node's settings: its name and fields, without its children (those are links).
fn node_params(name: &str, node: &GraphNode) -> Value {
    let name = ("name", Value::Str(name.into()));
    match node {
        GraphNode::Clip(c) => {
            let (speed_param, authored) = match &c.speed_sync {
                Some(s) => (s.param.clone(), s.authored_speed),
                None => (String::new(), 0.0),
            };
            object(vec![
                name,
                ("clip", Value::Str(c.clip.clone())),
                ("rate", Value::F32(c.rate)),
                ("looping", Value::Bool(c.looping)),
                ("root_motion", Value::Bool(c.root_motion)),
                ("speed_param", Value::Str(speed_param)),
                ("authored_speed", Value::F32(authored)),
                ("notifies", Value::Str(notifies_text(&c.notifies))),
            ])
        }
        GraphNode::BlendSpace1D {
            param,
            points,
            speed_sync,
        } => object(vec![
            name,
            ("param", Value::Str(param.clone())),
            (
                "points",
                Value::Str(
                    points
                        .iter()
                        .map(|(v, _)| v.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            ),
            ("speed_sync", Value::Bool(*speed_sync)),
        ]),
        GraphNode::BlendSpace2D { x, y, points } => object(vec![
            name,
            ("x", Value::Str(x.clone())),
            ("y", Value::Str(y.clone())),
            (
                "points",
                Value::Str(
                    points
                        .iter()
                        .map(|((px, py), _)| format!("{px} {py}"))
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
            ),
        ]),
        GraphNode::Blend { weight, .. } | GraphNode::Additive { weight, .. } => {
            let (w, p) = weight_params(weight);
            object(vec![name, ("weight", w), ("weight_param", p)])
        }
        GraphNode::Layered { weight, mask, .. } => {
            let (w, p) = weight_params(weight);
            object(vec![
                name,
                ("weight", w),
                ("weight_param", p),
                ("mask", Value::Str(mask.join(", "))),
            ])
        }
        GraphNode::Machine(machine) => object(vec![name, ("machine", Value::Str(machine.clone()))]),
    }
}

/// The input pins a node's children arrive on, with the child each names.
fn child_slots(node: &GraphNode) -> Vec<(String, String)> {
    match node {
        GraphNode::Clip(_) | GraphNode::Machine(_) => Vec::new(),
        GraphNode::BlendSpace1D { points, .. } => points
            .iter()
            .enumerate()
            .map(|(i, (_, c))| (format!("p{i}"), c.clone()))
            .collect(),
        GraphNode::BlendSpace2D { points, .. } => points
            .iter()
            .enumerate()
            .map(|(i, (_, c))| (format!("p{i}"), c.clone()))
            .collect(),
        GraphNode::Blend { a, b, .. } => vec![("a".into(), a.clone()), ("b".into(), b.clone())],
        GraphNode::Additive { base, additive, .. } => vec![
            ("base".into(), base.clone()),
            ("additive".into(), additive.clone()),
        ],
        GraphNode::Layered { base, layer, .. } => vec![
            ("base".into(), base.clone()),
            ("layer".into(), layer.clone()),
        ],
    }
}

fn kind_of(node: &GraphNode) -> String {
    format!("anim.{}", node.kind())
}

/// Builds a domain node from a document node's settings and the names linked into its pins.
fn graph_node(node: &DocNode, child: &dyn Fn(&str) -> String) -> Result<GraphNode, String> {
    let p = &node.params;
    Ok(match node.kind.as_str() {
        "anim.clip" => {
            let speed_param = text(p, "speed_param");
            GraphNode::Clip(ClipNode {
                clip: text(p, "clip"),
                rate: float(p, "rate"),
                looping: flag(p, "looping"),
                root_motion: flag(p, "root_motion"),
                speed_sync: (!speed_param.is_empty()).then(|| SpeedSync {
                    param: speed_param,
                    authored_speed: float(p, "authored_speed"),
                }),
                notifies: notifies(&text(p, "notifies"))?,
            })
        }
        "anim.blend_space_1d" => GraphNode::BlendSpace1D {
            param: text(p, "param"),
            points: points_1d(&text(p, "points"))?
                .into_iter()
                .enumerate()
                .map(|(i, v)| (v, child(&format!("p{i}"))))
                .collect(),
            speed_sync: flag(p, "speed_sync"),
        },
        "anim.blend_space_2d" => GraphNode::BlendSpace2D {
            x: text(p, "x"),
            y: text(p, "y"),
            points: points_2d(&text(p, "points"))?
                .into_iter()
                .enumerate()
                .map(|(i, v)| (v, child(&format!("p{i}"))))
                .collect(),
        },
        "anim.blend" => GraphNode::Blend {
            a: child("a"),
            b: child("b"),
            weight: weight_of(p),
        },
        "anim.additive" => GraphNode::Additive {
            base: child("base"),
            additive: child("additive"),
            weight: weight_of(p),
        },
        "anim.layered" => GraphNode::Layered {
            base: child("base"),
            layer: child("layer"),
            weight: weight_of(p),
            mask: names(&text(p, "mask"))?,
        },
        "anim.machine" => GraphNode::Machine(text(p, "machine")),
        other => return Err(format!("{other} is not an animation node")),
    })
}

/// The graph's own sections, kept as the document's `extra`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Sections {
    name: String,
    parameters: Vec<ParamEntry>,
    /// The file's comments and where each one sits, written back on save.
    #[serde(default)]
    comments: Vec<FileComment>,
}

/// The keys comments on the graph's list items keep: a parameter's, node's or state
/// machine's name. A comment inside a state machine goes before that machine.
fn comment_keys(graph: &AnimGraph) -> comments::Keys {
    comments::Keys::from([
        (
            "parameters",
            graph.parameters.iter().map(|p| p.name.clone()).collect(),
        ),
        (
            "nodes",
            graph.nodes.iter().map(|n| n.name.clone()).collect(),
        ),
        (
            "machines",
            graph.machines.iter().map(|m| m.name.clone()).collect(),
        ),
    ])
}

/// A parameter as the details panel edits it: its kind and starting value are one `default`.
/// An eased float keeps its easing time, which the file sets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ParamEntry {
    name: String,
    default: ParamKind,
    #[serde(default, skip_serializing_if = "is_zero")]
    ease_s: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

// ---------- The adapter ----------

/// Animation graphs: blend trees and state machines.
pub struct AnimationAdapter {
    catalogue: Vec<NodeDesc>,
}

impl Default for AnimationAdapter {
    fn default() -> Self {
        Self::new()
    }
}

fn titled(kind: &str) -> String {
    let words = kind.replace('_', " ");
    let words = words.replace(" 1d", " 1D").replace(" 2d", " 2D");
    let mut chars = words.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

impl AnimationAdapter {
    pub fn new() -> Self {
        let mut catalogue: Vec<NodeDesc> = GraphNode::templates()
            .iter()
            .map(|template| {
                let mut desc = NodeDesc::new(
                    kind_of(template),
                    GraphDomain::AnimBlend,
                    titled(template.kind()),
                );
                desc.docs = template.summary().into();
                desc.params = node_params(template.kind(), template);
                let (category, colour) = match template {
                    GraphNode::Clip(_) => ("Sources", [70, 130, 180]),
                    GraphNode::Machine(_) => ("Sources", [150, 100, 170]),
                    GraphNode::BlendSpace1D { .. } | GraphNode::BlendSpace2D { .. } => {
                        ("Blend spaces", [60, 140, 120])
                    }
                    _ => ("Blends", [90, 110, 140]),
                };
                desc.category = vec![category.into()];
                desc.colour = colour;
                desc.keywords = vec![template.kind().replace('_', " ")];
                desc.inputs = child_slots(template)
                    .into_iter()
                    .map(|(pin, _)| PinDesc::new(pin, pose_in()))
                    .collect();
                // Blend spaces get one input per point; see `pins`.
                let out = if matches!(template, GraphNode::Clip(_)) {
                    clip_type()
                } else {
                    PinType::Pose
                };
                desc.outputs = vec![PinDesc::new("pose", out)];
                desc
            })
            .collect();
        let mut output = NodeDesc::new(OUTPUT, GraphDomain::AnimBlend, "Output");
        output.docs = "The pose the graph gives each tick: its root node.".into();
        output.inputs = vec![PinDesc::new("pose", pose_in())];
        output.colour = [170, 90, 60];
        output.flags = NodeFlags::HIDDEN;
        catalogue.push(output);

        let mut state = NodeDesc::new(STATE, GraphDomain::AnimStateMachine, "State");
        state.docs = "Plays one of the graph's nodes while the machine is in it.".into();
        state.category = vec!["States".into()];
        state.params = object(vec![
            ("name", Value::Str("state".into())),
            ("node", Value::Str(String::new())),
        ]);
        state.inputs = vec![PinDesc::new("in", state_type()).multi()];
        state.outputs = vec![PinDesc::new("out", state_type())];
        state.colour = [70, 130, 180];
        catalogue.push(state);

        let mut any = NodeDesc::new(ANY_STATE, GraphDomain::AnimStateMachine, "Any state");
        any.docs = "Transitions from here can fire from every state but their target.".into();
        any.category = vec!["States".into()];
        any.outputs = vec![PinDesc::new("out", state_type())];
        any.colour = [120, 120, 120];
        catalogue.push(any);

        let mut entry = NodeDesc::new(ENTRY, GraphDomain::AnimStateMachine, "Entry");
        entry.docs = "Links to the state the machine starts in.".into();
        entry.category = vec!["States".into()];
        entry.outputs = vec![PinDesc::new("out", state_type())];
        entry.colour = [60, 140, 90];
        catalogue.push(entry);
        Self { catalogue }
    }

    fn sections(doc: &GraphDoc) -> Sections {
        from_value(&doc.extra).unwrap_or_default()
    }

    fn params_of(doc: &GraphDoc, want: &[&str]) -> Vec<String> {
        Self::sections(doc)
            .parameters
            .into_iter()
            .filter(|p| {
                let kind = match p.default {
                    ParamKind::Float(_) => "float",
                    ParamKind::Bool(_) => "bool",
                    ParamKind::Int(_) => "int",
                    ParamKind::Event => "event",
                };
                want.contains(&kind)
            })
            .map(|p| p.name)
            .collect()
    }

    /// The domain graph a document describes. Unlinked children are empty names, which
    /// binding reports; text settings that do not read are errors.
    pub fn to_anim(&self, doc: &GraphDoc) -> Result<AnimGraph, GraphError> {
        let bad = |node: &DocNode, why: String| {
            GraphError::Domain(format!("{}: {why}", text(&node.params, "name")))
        };
        let links = folded_links(doc);
        let names: BTreeMap<NodeId, String> = doc
            .nodes
            .iter()
            .map(|n| (n.id, text(&n.params, "name")))
            .collect();
        let into = |id: NodeId, pin: &str| -> Option<NodeId> {
            links
                .iter()
                .find(|l| l.to == id && l.to_pin == pin)
                .map(|l| l.from)
        };
        let sections = Self::sections(doc);
        let mut graph = AnimGraph {
            version: GRAPH_VERSION,
            name: sections.name.clone(),
            parameters: sections
                .parameters
                .iter()
                .map(|p| ParamDecl::new(p.name.clone(), p.default).eased(p.ease_s))
                .collect(),
            nodes: Vec::new(),
            machines: Vec::new(),
            root: String::new(),
        };
        for node in doc.nodes_in(TOP) {
            if node.kind == REROUTE {
                continue;
            }
            if node.kind == OUTPUT {
                if let Some(root) = into(node.id, "pose") {
                    graph.root = names.get(&root).cloned().unwrap_or_default();
                }
                continue;
            }
            let child = |pin: &str| {
                into(node.id, pin)
                    .and_then(|id| names.get(&id).cloned())
                    .unwrap_or_default()
            };
            graph.nodes.push(NodeDecl {
                name: text(&node.params, "name"),
                node: graph_node(node, &child).map_err(|why| bad(node, why))?,
            });
        }
        for sub in &doc.subgraphs {
            let Some(machine) = machine_name(&sub.id) else {
                continue;
            };
            let mut m = StateMachine {
                name: machine.to_string(),
                default: String::new(),
                states: Vec::new(),
                transitions: Vec::new(),
            };
            let in_machine: BTreeMap<NodeId, &DocNode> =
                doc.nodes_in(&sub.id).map(|n| (n.id, n)).collect();
            for node in doc.nodes_in(&sub.id).filter(|n| n.kind == STATE) {
                m.states.push(StateDecl {
                    name: text(&node.params, "name"),
                    node: text(&node.params, "node"),
                });
            }
            for link in links.iter().filter(|l| in_machine.contains_key(&l.from)) {
                let (Some(from), Some(to)) = (in_machine.get(&link.from), in_machine.get(&link.to))
                else {
                    continue;
                };
                if to.kind != STATE {
                    continue;
                }
                let to_name = text(&to.params, "name");
                match from.kind.as_str() {
                    ENTRY => {
                        if m.default.is_empty() {
                            m.default = to_name;
                        }
                    }
                    ANY_STATE | STATE => {
                        let when = text(&link.params, "when");
                        m.transitions.push(TransitionDecl {
                            from: if from.kind == ANY_STATE {
                                "*".into()
                            } else {
                                text(&from.params, "name")
                            },
                            to: to_name,
                            duration: float(&link.params, "duration"),
                            when: conditions(&when).map_err(|why| {
                                GraphError::Domain(format!(
                                    "{machine}: {} to {}: {why}",
                                    text(&from.params, "name"),
                                    text(&to.params, "name")
                                ))
                            })?,
                        });
                    }
                    _ => {}
                }
            }
            graph.machines.push(m);
        }
        Ok(graph)
    }

    /// The document for a domain graph, ids from `ids` by name where it has them.
    pub fn from_anim(
        &self,
        graph: &AnimGraph,
        ids: &BTreeMap<String, u64>,
    ) -> Result<GraphDoc, GraphError> {
        let mut doc = GraphDoc::new(GraphDomain::AnimBlend);
        let mut used = BTreeSet::new();
        let mut id = |key: String| {
            let mut candidate = ids
                .get(&key)
                .map_or_else(|| named_id("anim", &key), |v| NodeId(*v));
            let mut n = 1;
            while !used.insert(candidate) {
                candidate = named_id("anim", &format!("{key}#{n}"));
                n += 1;
            }
            candidate
        };
        let mut by_name: BTreeMap<String, NodeId> = BTreeMap::new();
        for decl in &graph.nodes {
            let node_id = id(format!("node/{}", decl.name));
            by_name.entry(decl.name.clone()).or_insert(node_id);
            doc.nodes.push(DocNode {
                params: node_params(&decl.name, &decl.node),
                ..DocNode::new(node_id, kind_of(&decl.node), [0.0, 0.0])
            });
        }
        let output = id("output".into());
        doc.nodes.push(DocNode::new(output, OUTPUT, [0.0, 0.0]));
        for decl in &graph.nodes {
            let to = by_name[&decl.name];
            for (pin, child) in child_slots(&decl.node) {
                if let Some(from) = by_name.get(&child) {
                    doc.links.push(DocLink::new(*from, "pose", to, &pin));
                }
            }
        }
        if let Some(root) = by_name.get(&graph.root) {
            doc.links.push(DocLink::new(*root, "pose", output, "pose"));
        }
        for m in &graph.machines {
            let sub = machine_id(&m.name);
            doc.subgraphs.push(Subgraph {
                id: sub.clone(),
                title: m.name.clone(),
                domain: GraphDomain::AnimStateMachine,
            });
            let entry = id(format!("{sub}/entry"));
            doc.nodes
                .push(DocNode::new(entry, ENTRY, [0.0, 0.0]).in_graph(sub.clone()));
            let mut states: BTreeMap<&str, NodeId> = BTreeMap::new();
            for s in &m.states {
                let state = id(format!("{sub}/state/{}", s.name));
                states.entry(s.name.as_str()).or_insert(state);
                doc.nodes.push(
                    DocNode::new(state, STATE, [0.0, 0.0])
                        .with_params(object(vec![
                            ("name", Value::Str(s.name.clone())),
                            ("node", Value::Str(s.node.clone())),
                        ]))
                        .in_graph(sub.clone()),
                );
            }
            if let Some(default) = states.get(m.default.as_str()) {
                doc.links.push(DocLink::new(entry, "out", *default, "in"));
            }
            let any = m
                .transitions
                .iter()
                .any(|t| t.from == "*")
                .then(|| id(format!("{sub}/any")));
            if let Some(any) = any {
                doc.nodes
                    .push(DocNode::new(any, ANY_STATE, [0.0, 0.0]).in_graph(sub.clone()));
            }
            for t in &m.transitions {
                let from = if t.from == "*" {
                    any
                } else {
                    states.get(t.from.as_str()).copied()
                };
                let (Some(from), Some(to)) = (from, states.get(t.to.as_str())) else {
                    continue;
                };
                let mut link = DocLink::new(from, "out", *to, "in");
                link.params = transition_params(t.duration, &conditions_text(&t.when));
                doc.links.push(link);
            }
        }
        doc.extra = to_value(&Sections {
            name: graph.name.clone(),
            parameters: graph
                .parameters
                .iter()
                .map(|p| ParamEntry {
                    name: p.name.clone(),
                    default: p.kind,
                    ease_s: p.ease_s,
                })
                .collect(),
            comments: Vec::new(),
        })?;
        // Nodes start at one point; the graph tools lay out a document with no saved positions.
        Ok(doc)
    }

    /// Each node's key in the editor section's id table.
    fn keys(doc: &GraphDoc) -> Vec<(String, u64)> {
        doc.nodes
            .iter()
            .filter_map(|n| {
                let name = text(&n.params, "name");
                let key = match n.kind.as_str() {
                    REROUTE => return None,
                    OUTPUT => "output".to_string(),
                    ENTRY => format!("{}/entry", n.graph),
                    ANY_STATE => format!("{}/any", n.graph),
                    STATE => format!("{}/state/{name}", n.graph),
                    _ => format!("node/{name}"),
                };
                Some((key, n.id.0))
            })
            .collect()
    }

    /// Binds the document's graph to the test biped with stand-in clips.
    pub fn bind(&self, doc: &GraphDoc) -> Result<Arc<BoundGraph>, String> {
        let graph = self.to_anim(doc).map_err(|e| e.to_string())?;
        bind_preview(&graph)
    }
}

/// The parameters a transition link holds.
fn transition_params(duration: f32, when: &str) -> Value {
    object(vec![
        ("duration", Value::F32(duration)),
        ("when", Value::Str(when.into())),
    ])
}

/// A stand-in clip for a clip name: a leg cycle on the test biped whose stride and pace come
/// from the name, so different clips look different in the preview.
fn stand_in(name: &str, skeleton: &Skeleton) -> Option<Arc<AnimClip>> {
    let hash = named_id("clip", name).0;
    let swing = 0.15 + (hash % 50) as f32 / 100.0;
    let duration = 0.6 + ((hash >> 8) % 80) as f32 / 100.0;
    let ir = fixture::biped_cycle(name, duration, swing, 0.0);
    AnimClip::from_ir(&ir, skeleton).ok().map(Arc::new)
}

/// The test biped every preview and validation binds to.
pub fn preview_skeleton() -> Option<Arc<Skeleton>> {
    Skeleton::from_ir(&fixture::biped()).ok().map(Arc::new)
}

/// Binds `graph` to the test biped with a stand-in for each clip it names.
pub fn bind_preview(graph: &AnimGraph) -> Result<Arc<BoundGraph>, String> {
    let skeleton = preview_skeleton().ok_or("the test biped did not build")?;
    let rig = Arc::clone(&skeleton);
    graph
        .bind(skeleton, move |name| stand_in(name, &rig))
        .map_err(|e| e.to_string())
}

fn unique_name(doc: &GraphDoc, base: &str) -> String {
    let taken: BTreeSet<String> = doc
        .nodes
        .iter()
        .map(|n| text(&n.params, "name"))
        .chain(doc.subgraphs.iter().map(|s| s.title.clone()))
        .collect();
    if !taken.contains(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| base.to_string())
}

impl GraphDomainAdapter for AnimationAdapter {
    fn domain(&self) -> GraphDomain {
        GraphDomain::AnimBlend
    }

    fn domains(&self) -> Vec<GraphDomain> {
        vec![GraphDomain::AnimBlend, GraphDomain::AnimStateMachine]
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["magraph"]
    }

    fn sniff(&self, text: &str) -> bool {
        AnimGraph::from_ron(text).is_ok()
    }

    fn catalogue(&self) -> &[NodeDesc] {
        &self.catalogue
    }

    fn pins(&self, _doc: &GraphDoc, node: &DocNode) -> Option<NodePins> {
        let desc = self.catalogue.iter().find(|d| d.kind == node.kind)?;
        let mut inputs = desc.inputs.clone();
        let points = match node.kind.as_str() {
            "anim.blend_space_1d" => points_1d(&text(&node.params, "points")).map(|p| p.len()),
            "anim.blend_space_2d" => points_2d(&text(&node.params, "points")).map(|p| p.len()),
            _ => Ok(0),
        };
        inputs.extend((0..points.unwrap_or(0)).map(|i| PinDesc::new(format!("p{i}"), clip_type())));
        Some(NodePins {
            inputs,
            outputs: desc.outputs.clone(),
        })
    }

    fn node_title(&self, node: &DocNode) -> String {
        match text(&node.params, "name") {
            name if !name.is_empty() => name,
            _ => self
                .catalogue
                .iter()
                .find(|d| d.kind == node.kind)
                .map_or_else(|| node.kind.clone(), |d| d.title.clone()),
        }
    }

    fn compat(&self, _domain: GraphDomain, from: &PinType, to: &PinType) -> Compat {
        if to.accepts(from) {
            Compat::Ok
        } else if *to == clip_type() {
            Compat::Incompatible(
                "A blend space point takes a clip node, so its cycle can follow the space".into(),
            )
        } else {
            Compat::Incompatible(format!("A {} does not fit {}", from.name(), to.name()))
        }
    }

    fn check_node(&self, node: &DocNode) -> Result<(), String> {
        if matches!(node.kind.as_str(), REROUTE | OUTPUT | ENTRY | ANY_STATE) {
            return Ok(());
        }
        name_ok(&text(&node.params, "name")).map_err(|why| format!("the name {why}"))?;
        if node.kind == STATE {
            return Ok(());
        }
        let p = &node.params;
        if node.kind == "anim.clip" {
            let rate = float(p, "rate");
            if !(rate.is_finite() && rate >= 0.0) {
                return Err("the rate is zero or more".into());
            }
        }
        graph_node(node, &|_| String::new()).map(|_| ())
    }

    fn check_link(&self, domain: GraphDomain, params: &Value) -> Result<(), String> {
        if domain != GraphDomain::AnimStateMachine || matches!(params, Value::Unit) {
            return Ok(());
        }
        let duration = float(params, "duration");
        if !(duration.is_finite() && duration >= 0.0) {
            return Err("a crossfade lasts zero seconds or more".into());
        }
        conditions(&text(params, "when")).map(|_| ())
    }

    fn opens(&self, _doc: &GraphDoc, node: &DocNode) -> Option<Subgraph> {
        if node.kind != "anim.machine" {
            return None;
        }
        let machine = text(&node.params, "machine");
        (!machine.is_empty()).then(|| Subgraph {
            id: machine_id(&machine),
            title: machine,
            domain: GraphDomain::AnimStateMachine,
        })
    }

    fn subgraph_starter(&self, domain: GraphDomain) -> Vec<(NodeKindId, [f32; 2])> {
        match domain {
            GraphDomain::AnimStateMachine => vec![(ENTRY.into(), [-520.0, -40.0])],
            _ => Vec::new(),
        }
    }

    fn fresh_params(&self, doc: &GraphDoc, desc: &NodeDesc) -> Value {
        let mut params = desc.params.clone();
        let base = desc.kind.trim_start_matches("anim.");
        if let Value::Struct { fields, .. } = &mut params {
            let name = unique_name(doc, base);
            for (field, value) in fields.iter_mut() {
                if field == "name" || (desc.kind == "anim.machine" && field == "machine") {
                    *value = Value::Str(name.clone());
                }
            }
        }
        params
    }

    fn param_choices(&self, doc: &GraphDoc, node: &DocNode, param: &str) -> Vec<String> {
        let with_none = |mut names: Vec<String>| {
            names.insert(0, String::new());
            names
        };
        match (node.kind.as_str(), param) {
            (_, "speed_param" | "weight_param") => with_none(Self::params_of(doc, &["float"])),
            ("anim.blend_space_1d", "param") | ("anim.blend_space_2d", "x" | "y") => {
                Self::params_of(doc, &["float"])
            }
            ("anim.machine", "machine") => doc
                .subgraphs
                .iter()
                .filter(|s| s.domain == GraphDomain::AnimStateMachine)
                .map(|s| s.title.clone())
                .collect(),
            (STATE, "node") => doc
                .nodes_in(TOP)
                .filter(|n| !matches!(n.kind.as_str(), OUTPUT | REROUTE))
                .map(|n| text(&n.params, "name"))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn link_params(&self, domain: GraphDomain) -> Value {
        match domain {
            GraphDomain::AnimStateMachine => transition_params(0.2, ""),
            _ => Value::Unit,
        }
    }

    fn validate(&self, doc: &GraphDoc) -> Vec<GraphDiagnostic> {
        let mut out = Vec::new();
        let links = folded_links(doc);
        let linked = |id: NodeId, pin: &str| links.iter().any(|l| l.to == id && l.to_pin == pin);
        let mut seen: BTreeMap<(String, String), NodeId> = BTreeMap::new();
        for node in &doc.nodes {
            if matches!(node.kind.as_str(), REROUTE | OUTPUT | ENTRY | ANY_STATE) {
                continue;
            }
            let name = text(&node.params, "name");
            if let Some(first) = seen.insert((node.graph.clone(), name.clone()), node.id) {
                out.push(GraphDiagnostic::error(
                    Some(node.id),
                    format!("Two nodes are named {name}"),
                ));
                out.push(GraphDiagnostic::error(
                    Some(first),
                    format!("Two nodes are named {name}"),
                ));
            }
            if let Err(why) = self.check_node(node) {
                out.push(GraphDiagnostic::error(Some(node.id), why));
            }
            if let Some(pins) = self.pins(doc, node) {
                for pin in pins.inputs.iter().filter(|p| !p.optional) {
                    if node.kind != STATE && !linked(node.id, &pin.name) {
                        out.push(
                            GraphDiagnostic::error(
                                Some(node.id),
                                format!("Nothing is linked into {}", pin.name),
                            )
                            .on_pin(pin.name.clone()),
                        );
                    }
                }
            }
            if node.kind == STATE && text(&node.params, "node").is_empty() {
                out.push(GraphDiagnostic::error(
                    Some(node.id),
                    "The state plays no node; pick one",
                ));
            }
            if node.kind == "anim.machine" {
                let machine = text(&node.params, "machine");
                if !doc.subgraphs.iter().any(|s| s.id == machine_id(&machine)) {
                    out.push(GraphDiagnostic::error(
                        Some(node.id),
                        format!("There is no machine {machine} yet; double click to make it"),
                    ));
                }
            }
        }
        for node in doc.nodes.iter().filter(|n| n.kind == OUTPUT) {
            if !linked(node.id, "pose") {
                out.push(
                    GraphDiagnostic::error(Some(node.id), "Link the graph's root node here")
                        .on_pin("pose"),
                );
            }
        }
        for sub in doc
            .subgraphs
            .iter()
            .filter(|s| s.domain == GraphDomain::AnimStateMachine)
        {
            let entry = doc.nodes_in(&sub.id).find(|n| n.kind == ENTRY);
            match entry {
                None => out.push(GraphDiagnostic::error(
                    None,
                    format!(
                        "Machine {} has no Entry; add one and link it to the first state",
                        sub.title
                    ),
                )),
                Some(entry) if !links.iter().any(|l| l.from == entry.id) => {
                    out.push(GraphDiagnostic::error(
                        Some(entry.id),
                        "Link the Entry to the state the machine starts in",
                    ))
                }
                _ => {}
            }
        }
        for link in &doc.links {
            let graph = doc
                .node(link.from)
                .map(|n| n.graph.clone())
                .unwrap_or_default();
            if let Err(why) = self.check_link(doc.graph_domain(&graph), &link.params) {
                out.push(GraphDiagnostic::error(Some(link.from), why));
            }
        }
        if !out.is_empty() {
            return out;
        }
        // The animation crate's own checks, as binding makes them.
        if let Err(message) = self.bind(doc) {
            out.push(diagnostic_for(doc, &message));
        }
        out
    }

    fn import(&self, text: &str) -> Result<GraphDoc, GraphError> {
        let graph = AnimGraph::from_ron(text).map_err(|e| GraphError::Format(e.to_string()))?;
        let section = EditorSection::read(text).unwrap_or_default();
        let ids: BTreeMap<String, u64> = section.ids.iter().cloned().collect();
        let mut doc = self.from_anim(&graph, &ids)?;
        let mut sections = Self::sections(&doc);
        sections.comments = comments::collect(text, &comment_keys(&graph));
        doc.extra = to_value(&sections)?;
        let positions = section.position_map();
        for node in &mut doc.nodes {
            if let Some(pos) = positions.get(&node.id) {
                node.pos = *pos;
            }
        }
        section.restore(&mut doc);
        Ok(doc)
    }

    fn export(&self, doc: &GraphDoc) -> Result<String, GraphError> {
        let anim = self.to_anim(doc)?;
        let text = anim
            .to_ron()
            .map_err(|e| GraphError::Format(e.to_string()))?;
        let mut section = EditorSection::of(doc, true);
        section.ids = Self::keys(doc);
        let text = section.append(&text)?;
        let comments = Self::sections(doc).comments;
        Ok(comments::insert(&text, &comments, &comment_keys(&anim)))
    }

    fn starter(&self) -> GraphDoc {
        self.from_anim(&starter_graph(), &BTreeMap::new())
            .unwrap_or_else(|_| GraphDoc::new(GraphDomain::AnimBlend))
    }

    fn preview(&self) -> PreviewKind {
        PreviewKind::AnimCharacter
    }
}

/// Puts a binding error on the node or machine it names.
fn diagnostic_for(doc: &GraphDoc, message: &str) -> GraphDiagnostic {
    let after = |prefix: &str| -> Option<String> {
        let rest = message.split_once(prefix)?.1;
        let name: String = rest
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != ':' && *c != ',')
            .collect();
        (!name.is_empty()).then_some(name)
    };
    let node = after("node ")
        .and_then(|name| {
            doc.nodes_in(TOP)
                .find(|n| text(&n.params, "name") == name)
                .map(|n| n.id)
        })
        .or_else(|| {
            after("machine ").and_then(|name| {
                doc.nodes_in(TOP)
                    .find(|n| n.kind == "anim.machine" && text(&n.params, "machine") == name)
                    .map(|n| n.id)
            })
        });
    // The test biped is not the project's rig, so a missing joint is only a warning.
    if message.contains("no joint named") {
        GraphDiagnostic::warning(node, format!("{message} on the test biped"))
    } else {
        GraphDiagnostic::error(node, message.to_string())
    }
}

/// A neutral locomotion graph to start from: idle, and a walk-to-run blend space by speed,
/// in a two-state machine.
pub fn starter_graph() -> AnimGraph {
    let clip = |name: &str, clip: &str| NodeDecl {
        name: name.into(),
        node: GraphNode::Clip(ClipNode {
            clip: clip.into(),
            rate: 1.0,
            looping: true,
            root_motion: false,
            speed_sync: None,
            notifies: Vec::new(),
        }),
    };
    AnimGraph {
        version: GRAPH_VERSION,
        name: "locomotion".into(),
        parameters: vec![ParamDecl::new("speed", ParamKind::Float(0.0))],
        nodes: vec![
            clip("idle", "idle"),
            clip("walk", "walk"),
            clip("run", "run"),
            NodeDecl {
                name: "move".into(),
                node: GraphNode::BlendSpace1D {
                    param: "speed".into(),
                    points: vec![(1.5, "walk".into()), (4.0, "run".into())],
                    speed_sync: true,
                },
            },
            NodeDecl {
                name: "main".into(),
                node: GraphNode::Machine("locomotion".into()),
            },
        ],
        machines: vec![StateMachine {
            name: "locomotion".into(),
            default: "idle".into(),
            states: vec![
                StateDecl {
                    name: "idle".into(),
                    node: "idle".into(),
                },
                StateDecl {
                    name: "moving".into(),
                    node: "move".into(),
                },
            ],
            transitions: vec![
                TransitionDecl {
                    from: "idle".into(),
                    to: "moving".into(),
                    duration: 0.2,
                    when: vec![Condition::Greater("speed".into(), 0.1)],
                },
                TransitionDecl {
                    from: "moving".into(),
                    to: "idle".into(),
                    duration: 0.25,
                    when: vec![Condition::Less("speed".into(), 0.1)],
                },
            ],
        }],
        root: "main".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_editor_graph::{Graph, Link, PinRef, Severity};
    use euc_reflect::Patch;

    fn adapter() -> Arc<AnimationAdapter> {
        Arc::new(AnimationAdapter::new())
    }

    fn graph_of(doc: GraphDoc) -> Graph {
        Graph::new("a.magraph", doc, adapter())
    }

    fn applied(graph: &Graph, patch: &Patch) -> Graph {
        let mut value = graph.doc.to_value();
        patch.apply(&mut value).unwrap();
        graph_of(GraphDoc::from_value(&value).unwrap())
    }

    fn named<'a>(doc: &'a GraphDoc, name: &str) -> &'a DocNode {
        doc.nodes
            .iter()
            .find(|n| text(&n.params, "name") == name)
            .unwrap()
    }

    #[test]
    fn the_palette_is_the_animation_crates_node_kinds() {
        let adapter = AnimationAdapter::new();
        for template in GraphNode::templates() {
            let desc = adapter
                .catalogue()
                .iter()
                .find(|d| d.kind == kind_of(&template))
                .unwrap();
            assert_eq!(desc.docs, template.summary());
        }
        let titles: Vec<&str> = adapter
            .catalogue()
            .iter()
            .map(|d| d.title.as_str())
            .collect();
        assert!(titles.contains(&"Blend space 1D"));
        assert!(titles.contains(&"State"));
        let blend = adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == "anim.blend")
            .unwrap();
        let pins: Vec<&str> = blend.inputs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(pins, ["a", "b"]);
    }

    #[test]
    fn files_round_trip_and_renamed_nodes_keep_their_ids() {
        let adapter = AnimationAdapter::new();
        let doc = adapter.starter();
        assert_eq!(doc.subgraphs.len(), 1);
        assert_eq!(doc.subgraphs[0].id, "machine:locomotion");
        let text = adapter.export(&doc).unwrap();
        // The animation crate reads the file as it is, editor section and all.
        assert_eq!(AnimGraph::from_ron(&text).unwrap(), starter_graph());
        assert!(adapter.sniff(&text));
        let back = adapter.import(&text).unwrap();
        assert_eq!(back, doc, "ids, positions, links and settings come back");

        // Rename `walk`: its id, position and links stay.
        let walk = named(&doc, "walk").clone();
        let mut renamed = doc.clone();
        let at = renamed.node_index(walk.id).unwrap();
        renamed.nodes[at].params = object(vec![
            ("name", Value::Str("stroll".into())),
            ("clip", Value::Str("walk".into())),
            ("rate", Value::F32(1.0)),
            ("looping", Value::Bool(true)),
            ("root_motion", Value::Bool(false)),
            ("speed_param", Value::Str(String::new())),
            ("authored_speed", Value::F32(0.0)),
            ("notifies", Value::Str(String::new())),
        ]);
        renamed.nodes[at].pos = [-777.0, 55.0];
        let text = adapter.export(&renamed).unwrap();
        let read = AnimGraph::from_ron(&text).unwrap();
        let GraphNode::BlendSpace1D { points, .. } = &read.nodes[3].node else {
            panic!("move is a blend space");
        };
        assert_eq!(points[0].1, "stroll", "the link carries the new name");
        let back = adapter.import(&text).unwrap();
        let stroll = named(&back, "stroll");
        assert_eq!(stroll.id, walk.id);
        assert_eq!(stroll.pos, [-777.0, 55.0]);
    }

    #[test]
    fn conditions_read_back_as_written() {
        let all = vec![
            Condition::IsTrue("grounded".into()),
            Condition::IsFalse("crouched".into()),
            Condition::Greater("speed".into(), 0.1),
            Condition::Less("speed".into(), 2.5),
            Condition::Equals("gait".into(), 2),
            Condition::NotEquals("gait".into(), 0),
            Condition::Event("jump".into()),
            Condition::Finished,
            Condition::ExitTime(0.8),
            Condition::StateTime(1.5),
        ];
        let text = conditions_text(&all);
        assert_eq!(
            text,
            "grounded and not crouched and speed > 0.1 and speed < 2.5 and gait == 2 and gait != 0 and event jump and finished and exit_time >= 0.8 and state_time >= 1.5"
        );
        assert_eq!(conditions(&text).unwrap(), all);
        assert_eq!(conditions("").unwrap(), Vec::new());
        assert!(conditions("speed >").is_err());
        assert!(conditions("speed >= 1").is_err());
        assert!(conditions("gait == 1.5").is_err());
        assert_eq!(points_1d("0, 1.5 ,4").unwrap(), vec![0.0, 1.5, 4.0]);
        assert_eq!(
            points_2d("0 0; 1 -1").unwrap(),
            vec![(0.0, 0.0), (1.0, -1.0)]
        );
        assert!(points_2d("0 0 0").is_err());
        let marks = notifies("footstep foot_l @ 0.4; cue swish @ 0.9").unwrap();
        assert_eq!(
            notifies_text(&marks),
            "footstep foot_l @ 0.4; cue swish @ 0.9"
        );
    }

    #[test]
    fn links_and_settings_follow_the_animation_rules() {
        let graph = graph_of(AnimationAdapter::new().starter());
        let doc = &graph.doc;
        let (idle, mv, main) = (
            named(doc, "idle").id,
            named(doc, "move").id,
            named(doc, "main").id,
        );
        let pins = graph.pins(named(doc, "move"));
        let inputs: Vec<&str> = pins.inputs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(inputs, ["p0", "p1"], "one input per point");
        let point = PinRef::input(mv, "p0");
        assert_eq!(
            graph.can_connect(&PinRef::output(idle, "pose"), &point),
            Compat::Ok
        );
        assert!(matches!(
            graph.can_connect(&PinRef::output(main, "pose"), &point),
            Compat::Incompatible(why) if why.contains("clip node")
        ));
        // Transitions: a condition that does not read is refused with the reason.
        let link = graph
            .doc
            .links
            .iter()
            .find(|l| doc.node(l.from).is_some_and(|n| n.kind == STATE))
            .unwrap()
            .link();
        let bad = transition_params(0.2, "speed >");
        assert!(graph.set_link_params(&link, bad).is_err());
        assert!(graph
            .set_link_params(&link, transition_params(0.1, "speed > 1 and not crouched"))
            .is_ok());
        // Settings that do not read are refused too.
        let mut node = named(doc, "move").clone();
        node.params = object(vec![
            ("name", Value::Str("move".into())),
            ("param", Value::Str("speed".into())),
            ("points", Value::Str("1.5, fast".into())),
            ("speed_sync", Value::Bool(true)),
        ]);
        assert!(AnimationAdapter::new().check_node(&node).is_err());
        let choices = graph
            .adapter()
            .param_choices(doc, named(doc, "move"), "param");
        assert_eq!(choices, ["speed"]);
        let state = doc.nodes.iter().find(|n| n.kind == STATE).unwrap();
        let nodes = graph.adapter().param_choices(doc, state, "node");
        assert_eq!(nodes, ["idle", "walk", "run", "move", "main"]);
    }

    #[test]
    fn a_new_machine_node_opens_a_new_machine_with_an_entry() {
        let graph = graph_of(AnimationAdapter::new().starter());
        let (id, patch) = graph
            .add_node_in("anim.machine", [0.0, 300.0], TOP)
            .unwrap();
        let graph = applied(&graph, &patch);
        let node = graph.doc.node(id).unwrap().clone();
        assert_eq!(text(&node.params, "name"), "machine");
        let sub = graph.adapter().opens(&graph.doc, &node).unwrap();
        assert_eq!(sub.id, "machine:machine");
        assert!(graph
            .validate_all()
            .iter()
            .any(|d| d.node == Some(id) && d.message.contains("double click")));
        let graph = applied(&graph, &graph.add_subgraph(&sub).unwrap());
        assert!(graph.add_subgraph(&sub).is_err(), "only once");
        let entry: Vec<&DocNode> = graph.doc.nodes_in(&sub.id).collect();
        assert_eq!(entry.len(), 1);
        assert_eq!(entry[0].kind, ENTRY);
        // A second clip gets a name of its own.
        let (clip, patch) = graph.add_node_in("anim.clip", [0.0, 0.0], TOP).unwrap();
        let graph = applied(&graph, &patch);
        assert_eq!(text(&graph.doc.node(clip).unwrap().params, "name"), "clip");
        let (again, patch) = graph.add_node_in("anim.clip", [0.0, 0.0], TOP).unwrap();
        let graph = applied(&graph, &patch);
        assert_eq!(
            text(&graph.doc.node(again).unwrap().params, "name"),
            "clip_2"
        );
    }

    #[test]
    fn validation_shows_the_animation_crates_errors_on_nodes() {
        let adapter = AnimationAdapter::new();
        let doc = adapter.starter();
        assert_eq!(adapter.validate(&doc), Vec::new());

        // An unlinked child.
        let mut cut = doc.clone();
        let mv = named(&cut, "move").id;
        cut.links.retain(|l| !(l.to == mv && l.to_pin == "p1"));
        let found = adapter.validate(&cut);
        assert!(found
            .iter()
            .any(|d| d.node == Some(mv) && d.pin.as_deref() == Some("p1")));

        // A state naming a node that does not exist: the crate's binder finds it, on the
        // machine's node.
        let mut ghost = doc.clone();
        let state = ghost.nodes.iter().position(|n| n.kind == STATE).unwrap();
        ghost.nodes[state].params = object(vec![
            ("name", Value::Str("idle".into())),
            ("node", Value::Str("ghost".into())),
        ]);
        let found = adapter.validate(&ghost);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, Severity::Error);
        assert!(found[0].message.contains("ghost"));
        assert_eq!(found[0].node, Some(named(&ghost, "main").id));

        // Two nodes with one name.
        let mut twice = doc.clone();
        let at = twice.node_index(named(&twice, "run").id).unwrap();
        if let Value::Struct { fields, .. } = &mut twice.nodes[at].params {
            fields[0].1 = Value::Str("walk".into());
        }
        let found = adapter.validate(&twice);
        assert_eq!(
            found
                .iter()
                .filter(|d| d.message.contains("Two nodes are named walk"))
                .count(),
            2
        );
        let _ = Link::new(mv, "pose", mv, "a");
    }

    /// The studio's sample (`engine/content/graphs/locomotion.magraph`) is the starter.
    /// `EUC_WRITE_SAMPLES=1` writes it again.
    #[test]
    fn the_sample_animation_graph_is_current_and_binds() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../content/graphs/locomotion.magraph");
        let adapter = AnimationAdapter::new();
        if std::env::var_os("EUC_WRITE_SAMPLES").is_some() {
            let mut doc = adapter.starter();
            let laid = euc_editor_graph::layout::place_unplaced(
                &mut doc,
                Arc::new(AnimationAdapter::new()),
                euc_editor_graph::layout::DEFAULT_SWEEPS,
            );
            assert_eq!(laid, 2, "the blend tree and its machine");
            std::fs::write(&path, adapter.export(&doc).unwrap()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(AnimGraph::from_ron(&text).unwrap(), starter_graph());
        let doc = adapter.import(&text).unwrap();
        assert_eq!(adapter.validate(&doc), Vec::new());
    }

    /// Saving an animation graph keeps every comment in its file, each by the parameter,
    /// node, state machine or field it was written next to. A comment inside a state machine
    /// goes before the machine, and a deleted node's comment moves to the end of the nodes.
    #[test]
    fn an_animation_file_keeps_every_comment_through_open_edit_and_save() {
        use crate::comments::testing::{file_comments, line_of, open_edit_save, with_comments};
        use euc_editor_graph::GraphModel;
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../content/graphs/locomotion.magraph"),
        )
        .unwrap();
        let name_in = |line: &str, indent: usize| {
            let rest = line.strip_prefix(&" ".repeat(indent))?;
            rest.strip_prefix("name: \"")?
                .strip_suffix("\",")
                .map(str::to_string)
        };
        let (body, mut added) = with_comments(
            &text,
            |line| {
                if let Some(name) = name_in(line, 12) {
                    return Some(format!("// item {name}"));
                }
                if let Some(name) = name_in(line, 20) {
                    return Some(format!("// state {name}"));
                }
                match line {
                    "    machines: [" => Some("/* The state machines. */".into()),
                    "    root: \"main\"," => Some("// The node played each tick.".into()),
                    _ => None,
                }
            },
            |line| match line {
                "    name: \"locomotion\"," => Some("// the graph's name".into()),
                "        reroutes: []," => Some("// none yet".into()),
                _ => None,
            },
        );
        let hand = format!("// Locomotion.\n{body}// The end.\n");
        added.extend(["// Locomotion.".to_string(), "// The end.".to_string()]);
        let mut before = file_comments(&hand);
        before.sort();
        added.sort();
        assert_eq!(before, added, "{hand}");
        assert!(before.len() > 10);

        let saved = open_edit_save("locomotion.magraph", &hand, |graph| {
            let id = |name: &str| named(&graph.doc, name).id;
            let (_, add) = graph.add_node_in("anim.clip", [0.0, 700.0], "").unwrap();
            vec![
                add,
                graph.move_nodes(&[(id("walk"), [-40.0, 170.0])]),
                graph.remove_nodes(&[id("run")]).unwrap(),
            ]
        });
        let after = file_comments(&saved);
        for c in &before {
            assert!(after.contains(c), "keeps {c}:\n{saved}");
        }
        let graph = AnimGraph::from_ron(&saved).unwrap();
        assert!(
            graph.nodes.iter().all(|n| n.name != "run"),
            "the edit is saved"
        );
        assert_eq!(graph.nodes.len(), 5);
        let at = |indent: usize, name: &str| {
            saved
                .lines()
                .position(|l| name_in(l, indent).as_deref() == Some(name))
                .unwrap_or_else(|| panic!("{name} is in:\n{saved}"))
        };
        for name in ["speed", "idle", "walk", "move", "main"] {
            assert_eq!(
                line_of(&saved, &format!("// item {name}")) + 2,
                at(12, name),
                "{saved}"
            );
        }
        let machines = line_of(&saved, "    machines: [");
        assert_eq!(line_of(&saved, "/* The state machines. */"), machines - 1);
        // The machine's own comment, then those written inside it, then the machine.
        let machine = line_of(&saved, "// item locomotion");
        assert_eq!(machine, machines + 1);
        assert_eq!(line_of(&saved, "// state idle"), machine + 1);
        assert_eq!(line_of(&saved, "// state moving") + 2, at(12, "locomotion"));
        let run = line_of(&saved, "// item run");
        assert!(
            at(12, "main") < run && run < machines,
            "a deleted node's comment ends the nodes"
        );
        assert_eq!(
            line_of(&saved, "// The node played each tick.") + 1,
            line_of(&saved, "    root: \"main\",")
        );
        assert!(line_of(&saved, "// none yet") < line_of(&saved, "    editor: ("));
        assert!(saved.contains("    name: \"locomotion\", // the graph's name\n"));
        assert!(saved.starts_with("// Locomotion.\n("));
        assert!(saved.ends_with(")\n// The end.\n"), "{saved}");
        // Opening and saving again keeps the comments where they are. (Opening puts a new
        // node's position in the editor section in blend-tree order, so the second save is the
        // one that stays the same.)
        let again = open_edit_save("locomotion.magraph", &saved, |_| Vec::new());
        assert_eq!(file_comments(&again), file_comments(&saved));
        assert_eq!(
            open_edit_save("locomotion.magraph", &again, |_| Vec::new()),
            again
        );
    }
}
