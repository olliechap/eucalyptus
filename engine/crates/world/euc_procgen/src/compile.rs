//! The graph compiler: turns a [`ProcGraph`] and a [`NodeRegistry`] into a [`CompiledGraph`]
//! the evaluator can run, or says what is wrong with it.
//!
//! It checks that every node type is registered, every edge joins an output pin to an input
//! pin of the same type, no input has two sources, every required input is connected, the
//! graph has no cycle, every parameter is one the node declares, of its kind and in its range,
//! and that a graph that may run in a game holds only nodes that may. It then orders the nodes
//! (sources first; ties by stable id, so the order never depends on how the file lists them),
//! resolves every parameter to a value, works out each node's halo in samples, and gives each
//! node a key: a hash of everything its output depends on inside the graph.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::value::params_value;
use crate::{
    EdgeId, GraphHash, GraphMode, NodeDesc, NodeRegistry, NodeScope, NodeStableId, NodeTypeName,
    ParamKind, ParamValue, Params, PinRef, ProcError, ProcGraph,
};

/// The largest halo a node may ask for, in samples. A larger one is a mistake in the node or
/// its parameters, and would overflow the tile arithmetic long before it was useful.
pub const MAX_HALO_SAMPLES: u32 = 1 << 20;

/// How to compile a graph.
#[derive(Clone, Debug, PartialEq)]
pub struct CompileOptions {
    /// Compile for a running game: the graph must be `RuntimeAllowed`.
    pub runtime: bool,
    /// Metres between lattice samples; halos in metres are rounded up to whole samples of it.
    pub resolution_m: f32,
    /// Values for the graph's exposed parameters; one left out takes its default.
    pub exposed: Params,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            runtime: false,
            resolution_m: 1.0,
            exposed: Params::new(),
        }
    }
}

/// A hash (BLAKE3) of everything a node's output depends on inside its graph: its type and
/// version, its stable id (which seeds its randomness), its resolved parameters, and the keys
/// of the nodes it reads. The seed, the tile and the resolution are not in it; a cache adds
/// them. A change upstream changes the keys downstream and no others.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeKey(pub [u8; 32]);

impl fmt::Display for NodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for NodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeKey({self})")
    }
}

/// Where an input pin's value comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InputSource {
    /// Index of the upstream node in [`CompiledGraph::nodes`]; always lower than the reader's.
    pub node: usize,
    /// Index of the pin in the upstream node's `desc.outputs`.
    pub output: usize,
}

/// One node, ready to run.
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledNode {
    pub id: NodeStableId,
    pub node_type: NodeTypeName,
    pub desc: NodeDesc,
    /// A value for every parameter the node declares: the graph's, an exposed parameter's, or
    /// the default. A whole number given for a number parameter is stored as a number.
    pub params: Params,
    /// One entry per `desc.inputs`, in order; `None` for an optional input left open.
    pub inputs: Vec<Option<InputSource>>,
    pub scope: NodeScope,
    pub runtime_allowed: bool,
    /// Input margin this node needs around the region it produces, in samples.
    pub halo: u32,
    pub key: NodeKey,
}

/// A graph that passed every check, in evaluation order.
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledGraph {
    nodes: Vec<CompiledNode>,
    index: BTreeMap<NodeStableId, usize>,
    hash: GraphHash,
    mode: GraphMode,
    resolution_m: f32,
}

impl CompiledGraph {
    /// The nodes, sources first: every node comes after the nodes it reads.
    pub fn nodes(&self) -> &[CompiledNode] {
        &self.nodes
    }

    pub fn index_of(&self, id: NodeStableId) -> Option<usize> {
        self.index.get(&id).copied()
    }

    pub fn node(&self, id: NodeStableId) -> Option<&CompiledNode> {
        self.index_of(id).map(|index| &self.nodes[index])
    }

    /// The content hash of the graph this was compiled from.
    pub fn graph_hash(&self) -> GraphHash {
        self.hash
    }

    pub fn mode(&self) -> GraphMode {
        self.mode
    }

    pub fn resolution_m(&self) -> f32 {
        self.resolution_m
    }

    /// Finds an output pin: the node's index and the pin's index in its `desc.outputs`.
    pub fn output(&self, pin: &PinRef) -> Result<InputSource, ProcError> {
        let unknown = || ProcError::Pin {
            pin: pin.to_string(),
            reason: "the graph has no such output pin".into(),
        };
        let node = self.index_of(pin.node).ok_or_else(unknown)?;
        let output = self.nodes[node]
            .desc
            .outputs
            .iter()
            .position(|desc| desc.name == pin.pin)
            .ok_or_else(unknown)?;
        Ok(InputSource { node, output })
    }

    /// Halo propagation. To produce `outputs` over a region, each node must produce its own
    /// output over that region grown by a margin: 0 for a requested node, and for any other
    /// the largest, over the nodes that read it, of the reader's margin plus the reader's
    /// halo. The result has one entry per node, in [`CompiledGraph::nodes`] order, in samples;
    /// `None` for a node the outputs do not depend on, which need not run at all.
    pub fn margins(&self, outputs: &[PinRef]) -> Result<Vec<Option<u32>>, ProcError> {
        let mut margins: Vec<Option<u32>> = vec![None; self.nodes.len()];
        for pin in outputs {
            let source = self.output(pin)?;
            margins[source.node] = Some(0);
        }
        // Readers come after what they read, so one pass from the back settles every node.
        for reader in (0..self.nodes.len()).rev() {
            let Some(margin) = margins[reader] else {
                continue;
            };
            let needed = margin.saturating_add(self.nodes[reader].halo);
            for source in self.nodes[reader].inputs.iter().flatten() {
                let slot = &mut margins[source.node];
                *slot = Some(slot.map_or(needed, |have| have.max(needed)));
            }
        }
        Ok(margins)
    }
}

/// Compiles `graph`, or returns the first thing wrong with it: the first entry of the list
/// [`diagnose`] gives, so it is the same error however the file lists nodes, edges and
/// parameters.
pub fn compile(
    graph: &ProcGraph,
    registry: &NodeRegistry,
    options: &CompileOptions,
) -> Result<CompiledGraph, ProcError> {
    let mut errors = Vec::new();
    match build(graph, registry, options, &mut errors) {
        Some(compiled) if errors.is_empty() => Ok(compiled),
        _ => Err(errors
            .into_iter()
            .next()
            .expect("a graph that did not compile has an error")),
    }
}

/// Everything wrong with `graph`. Empty when it compiles.
///
/// The order is defined, and does not depend on the order the file lists nodes, edges or
/// exposed parameters in. A structure error ([`ProcGraph::check`]) is reported alone. Failing
/// that, the errors come in these groups, in this order:
///
/// 1. options: the resolution, then exposed parameters by name (a value that does not fit,
///    then a value for a parameter the graph does not expose);
/// 2. unknown node types, by stable id;
/// 3. node parameters, by stable id, then in the order the node type declares them, then
///    parameters it does not declare, by name;
/// 4. halos, by stable id;
/// 5. edges, by `(from, to)`, and for one edge its output pin, its input pin, the pin types,
///    then an input that already has a source (of two edges into one input, the first in
///    that order keeps it);
/// 6. open required inputs, by stable id, then in the order the node type declares them;
/// 7. mode: an offline-only graph compiled for a game, then offline-only nodes in a
///    runtime graph, by stable id;
/// 8. a cycle, starting at its lowest stable id.
///
/// An [`EdgeId`] in an error is the edge's index in the file's listing, so it points at the
/// same edge wherever the file puts it.
pub fn diagnose(
    graph: &ProcGraph,
    registry: &NodeRegistry,
    options: &CompileOptions,
) -> Vec<ProcError> {
    let mut errors = Vec::new();
    let _ = build(graph, registry, options, &mut errors);
    errors
}

fn build(
    graph: &ProcGraph,
    registry: &NodeRegistry,
    options: &CompileOptions,
    errors: &mut Vec<ProcError>,
) -> Option<CompiledGraph> {
    // Nothing below is safe on a graph with repeated ids or edges to nowhere.
    if let Err(err) = graph.check() {
        errors.push(err);
        return None;
    }
    let bad_resolution = !(options.resolution_m.is_finite() && options.resolution_m > 0.0);
    if bad_resolution {
        errors.push(ProcError::BadResolution(options.resolution_m));
    }
    let exposed = exposed_values(graph, options, errors);
    // One list per group of errors (see `diagnose`), joined in group order below.
    let mut unknown_types = Vec::new();
    let mut param_errors = Vec::new();
    let mut halo_errors = Vec::new();
    let mut edge_errors = Vec::new();
    let mut open_inputs = Vec::new();
    let mut mode_errors = Vec::new();
    if options.runtime && graph.mode == GraphMode::OfflineOnly {
        mode_errors.push(ProcError::OfflineGraphAtRuntime);
    }
    // The orders everything below visits nodes and edges in, as indices into the listing:
    // nodes by stable id, edges by `(from, to)`. No error depends on the listing order.
    let mut node_order: Vec<usize> = (0..graph.nodes.len()).collect();
    node_order.sort_by_key(|&index| graph.nodes[index].stable_id);
    let mut edge_order: Vec<usize> = (0..graph.edges.len()).collect();
    edge_order.sort_by(|&a, &b| graph.edges[a].cmp(&graph.edges[b]).then(a.cmp(&b)));

    // Per node, indexed as listed: its type's description, resolved parameters and halo.
    struct Draft {
        desc: NodeDesc,
        params: Params,
        scope: NodeScope,
        runtime_allowed: bool,
        halo: u32,
        inputs: Vec<Option<(usize, usize)>>,
    }
    let position: BTreeMap<NodeStableId, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.stable_id, index))
        .collect();
    let mut drafts: Vec<Option<Draft>> = graph.nodes.iter().map(|_| None).collect();
    for &listed in &node_order {
        let instance = &graph.nodes[listed];
        let Some(node) = registry.get(&instance.node_type) else {
            unknown_types.push(ProcError::UnknownNode(instance.node_type.clone()));
            continue;
        };
        let desc = node.desc();
        let before = param_errors.len();
        let params = resolve_params(
            instance.stable_id,
            &instance.params,
            &desc,
            &exposed,
            &mut param_errors,
        );
        let mut halo = 0;
        if param_errors.len() == before && !bad_resolution {
            match halo_samples(node.halo_m(&params), node.halo_samples(&params), options.resolution_m) {
                Some(samples) => halo = samples,
                None => halo_errors.push(ProcError::NodeFailed {
                    node: instance.node_type.clone(),
                    reason: format!(
                        "node {} asks for a halo of {} m plus {} samples, which is not between 0 and {MAX_HALO_SAMPLES} samples",
                        instance.stable_id,
                        node.halo_m(&params),
                        node.halo_samples(&params)
                    ),
                }),
            }
        }
        if graph.mode == GraphMode::RuntimeAllowed && !node.runtime_allowed() {
            mode_errors.push(ProcError::OfflineNodeAtRuntime(instance.node_type.clone()));
        }
        drafts[listed] = Some(Draft {
            inputs: vec![None; desc.inputs.len()],
            desc,
            params,
            scope: node.scope(),
            runtime_allowed: node.runtime_allowed(),
            halo,
        });
    }

    // Edges: pins exist, types agree, one source per input.
    for &index in &edge_order {
        let edge = &graph.edges[index];
        let id = EdgeId(index as u32);
        let (from, to) = (position[&edge.from.node], position[&edge.to.node]);
        let (Some(source), Some(target)) = (&drafts[from], &drafts[to]) else {
            continue;
        };
        let output = source
            .desc
            .outputs
            .iter()
            .position(|pin| pin.name == edge.from.pin);
        let input = target
            .desc
            .inputs
            .iter()
            .position(|pin| pin.name == edge.to.pin);
        if output.is_none() {
            edge_errors.push(ProcError::UnknownPin {
                edge: id,
                pin: edge.from.clone(),
                output: true,
            });
        }
        if input.is_none() {
            edge_errors.push(ProcError::UnknownPin {
                edge: id,
                pin: edge.to.clone(),
                output: false,
            });
        }
        let (Some(output), Some(input)) = (output, input) else {
            continue;
        };
        let (found, expected) = (source.desc.outputs[output].ty, target.desc.inputs[input].ty);
        if found != expected {
            edge_errors.push(ProcError::PinType {
                edge: id,
                expected,
                found,
            });
            continue;
        }
        let slot = &mut drafts[to].as_mut().expect("checked above").inputs[input];
        if slot.is_some() {
            edge_errors.push(ProcError::InputTaken {
                edge: id,
                pin: edge.to.clone(),
            });
        } else {
            *slot = Some((from, output));
        }
    }
    // An input that failed its edge check would also read as open; report only inputs no edge
    // even tried to reach.
    let aimed_at: BTreeSet<(NodeStableId, &str)> = graph
        .edges
        .iter()
        .map(|edge| (edge.to.node, edge.to.pin.as_str()))
        .collect();
    for &listed in &node_order {
        let instance = &graph.nodes[listed];
        let Some(draft) = &drafts[listed] else {
            continue;
        };
        for pin in &draft.desc.inputs {
            if pin.required && !aimed_at.contains(&(instance.stable_id, pin.name.as_str())) {
                open_inputs.push(ProcError::MissingInput {
                    node: instance.stable_id,
                    pin: pin.name.clone(),
                });
            }
        }
    }

    for group in [
        unknown_types,
        param_errors,
        halo_errors,
        edge_errors,
        open_inputs,
        mode_errors,
    ] {
        errors.extend(group);
    }

    // Order: Kahn's algorithm over every edge, taking the lowest stable id that is ready.
    let count = graph.nodes.len();
    let mut readers: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut waiting = vec![0u32; count];
    for edge in &graph.edges {
        let (from, to) = (position[&edge.from.node], position[&edge.to.node]);
        readers[from].push(to);
        waiting[to] += 1;
    }
    let mut ready: BTreeSet<(NodeStableId, usize)> = (0..count)
        .filter(|&index| waiting[index] == 0)
        .map(|index| (graph.nodes[index].stable_id, index))
        .collect();
    let mut order = Vec::with_capacity(count);
    while let Some(next) = ready.pop_first() {
        order.push(next.1);
        for &reader in &readers[next.1] {
            waiting[reader] -= 1;
            if waiting[reader] == 0 {
                ready.insert((graph.nodes[reader].stable_id, reader));
            }
        }
    }
    if order.len() < count {
        errors.push(ProcError::Cycle {
            nodes: one_cycle(graph, &position, &waiting),
        });
    }
    if !errors.is_empty() {
        return None;
    }

    // Emit in order, with keys: a node's key takes in the keys of what it reads.
    let mut slot_of = vec![0usize; count];
    for (slot, &index) in order.iter().enumerate() {
        slot_of[index] = slot;
    }
    let mut nodes: Vec<CompiledNode> = Vec::with_capacity(count);
    let mut index = BTreeMap::new();
    for &listed in &order {
        let instance = &graph.nodes[listed];
        let draft = drafts[listed]
            .take()
            .expect("no errors, so every node has a draft");
        let inputs: Vec<Option<InputSource>> = draft
            .inputs
            .iter()
            .map(|source| {
                source.map(|(node, output)| InputSource {
                    node: slot_of[node],
                    output,
                })
            })
            .collect();
        let key = node_key(
            instance.stable_id,
            &instance.node_type,
            &draft.params,
            &inputs,
            &nodes,
        );
        index.insert(instance.stable_id, nodes.len());
        nodes.push(CompiledNode {
            id: instance.stable_id,
            node_type: instance.node_type.clone(),
            desc: draft.desc,
            params: draft.params,
            inputs,
            scope: draft.scope,
            runtime_allowed: draft.runtime_allowed,
            halo: draft.halo,
            key,
        });
    }
    Some(CompiledGraph {
        nodes,
        index,
        hash: graph.content_hash(),
        mode: graph.mode,
        resolution_m: options.resolution_m,
    })
}

/// The value of each exposed parameter: the option's, checked against the parameter, or its
/// default. Errors come by parameter name: values that do not fit, then values for parameters
/// the graph does not expose.
fn exposed_values(
    graph: &ProcGraph,
    options: &CompileOptions,
    errors: &mut Vec<ProcError>,
) -> BTreeMap<String, ParamValue> {
    let mut values = BTreeMap::new();
    let mut by_name: Vec<&crate::ExposedParam> = graph.params.iter().collect();
    by_name.sort_by(|a, b| a.name.cmp(&b.name));
    for param in by_name {
        let value = match options.exposed.get(&param.name) {
            Some(given) => match fit(given, &param.default, param.range) {
                Ok(value) => value,
                Err(reason) => {
                    errors.push(ProcError::Param {
                        name: param.name.clone(),
                        reason,
                    });
                    param.default.clone()
                }
            },
            None => param.default.clone(),
        };
        values.insert(param.name.clone(), value);
    }
    for (name, _) in options.exposed.iter() {
        if graph.exposed(name).is_none() {
            errors.push(ProcError::Param {
                name: name.to_string(),
                reason: "the graph exposes no parameter of that name".into(),
            });
        }
    }
    values
}

/// `value` as a value of `like`'s kind inside `range`, or why it is not one. A whole number
/// fits a number parameter and becomes a number.
fn fit(
    value: &ParamValue,
    like: &ParamValue,
    range: Option<(f64, f64)>,
) -> Result<ParamValue, String> {
    let value = match (value, like.kind()) {
        (ParamValue::Int(v), ParamKind::Float) => ParamValue::Float(*v as f64),
        (value, kind) if value.kind() == kind => value.clone(),
        (value, kind) => return Err(format!("want {kind:?}, found {:?}", value.kind())),
    };
    if let Some(number) = value.as_f64() {
        if !number.is_finite() {
            return Err(format!("{number} is not a finite number"));
        }
        if let Some((min, max)) = range
            && !(number >= min && number <= max)
        {
            return Err(format!("{number} is outside {min} to {max}"));
        }
    }
    Ok(value)
}

fn substitute(
    value: &ParamValue,
    exposed: &BTreeMap<String, ParamValue>,
) -> Result<ParamValue, String> {
    Ok(match value {
        ParamValue::Exposed(name) => exposed
            .get(name)
            .cloned()
            .ok_or_else(|| format!("the graph exposes no parameter named `{name}`"))?,
        ParamValue::List(items) => ParamValue::List(
            items
                .iter()
                .map(|item| substitute(item, exposed))
                .collect::<Result<_, _>>()?,
        ),
        other => other.clone(),
    })
}

fn resolve_params(
    node: NodeStableId,
    given: &Params,
    desc: &NodeDesc,
    exposed: &BTreeMap<String, ParamValue>,
    errors: &mut Vec<ProcError>,
) -> Params {
    let mut fail = |name: &str, reason: String| {
        errors.push(ProcError::NodeParam {
            node,
            name: name.to_string(),
            reason,
        });
    };
    let mut resolved = Params::new();
    for param in &desc.params {
        let value = match given.get(&param.name) {
            Some(value) => {
                match substitute(value, exposed).and_then(|v| fit(&v, &param.default, param.range))
                {
                    Ok(value) => value,
                    Err(reason) => {
                        fail(&param.name, reason);
                        param.default.clone()
                    }
                }
            }
            None => param.default.clone(),
        };
        resolved.set(&param.name, value);
    }
    for (name, _) in given.iter() {
        if desc.param(name).is_none() {
            fail(name, format!("{} declares no such parameter", desc.name));
        }
    }
    resolved
}

fn halo_samples(halo_m: f32, samples: u32, resolution_m: f32) -> Option<u32> {
    if !(halo_m.is_finite() && halo_m >= 0.0) {
        return None;
    }
    let from_metres = (f64::from(halo_m) / f64::from(resolution_m)).ceil();
    let total = from_metres + f64::from(samples);
    (total <= f64::from(MAX_HALO_SAMPLES)).then_some(total as u32)
}

/// The nodes of one cycle, in edge order, starting from its lowest stable id. `waiting` is
/// what Kahn's algorithm left: a node with a count above zero is on a cycle or downstream of
/// one, and walking back along edges from such a node, always to another such node, must
/// come round.
fn one_cycle(
    graph: &ProcGraph,
    position: &BTreeMap<NodeStableId, usize>,
    waiting: &[u32],
) -> Vec<NodeStableId> {
    let count = graph.nodes.len();
    // For each stuck node, its stuck source with the lowest stable id.
    let mut back: Vec<Option<usize>> = vec![None; count];
    for edge in &graph.edges {
        let (from, to) = (position[&edge.from.node], position[&edge.to.node]);
        if waiting[from] > 0 && waiting[to] > 0 {
            let better = back[to]
                .is_none_or(|have| graph.nodes[from].stable_id < graph.nodes[have].stable_id);
            if better {
                back[to] = Some(from);
            }
        }
    }
    let start = (0..count)
        .filter(|&index| waiting[index] > 0)
        .min_by_key(|&index| graph.nodes[index].stable_id)
        .expect("a cycle has a node");
    let mut seen_at: BTreeMap<usize, usize> = BTreeMap::new();
    let mut walk = Vec::new();
    let mut at = start;
    let from = loop {
        if let Some(&first) = seen_at.get(&at) {
            break first;
        }
        seen_at.insert(at, walk.len());
        walk.push(at);
        at = back[at].expect("a stuck node has a stuck source");
    };
    // The walk went against the edges; reverse the loop part and start it at its lowest id.
    let mut cycle: Vec<NodeStableId> = walk[from..]
        .iter()
        .rev()
        .map(|&index| graph.nodes[index].stable_id)
        .collect();
    let lowest = cycle
        .iter()
        .enumerate()
        .min_by_key(|(_, id)| **id)
        .map_or(0, |(at, _)| at);
    cycle.rotate_left(lowest);
    cycle
}

fn node_key(
    id: NodeStableId,
    node_type: &NodeTypeName,
    params: &Params,
    inputs: &[Option<InputSource>],
    earlier: &[CompiledNode],
) -> NodeKey {
    let mut hasher = blake3::Hasher::new();
    let mut put = |bytes: &[u8]| {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    put(b"euc.procgen.node.v1");
    put(node_type.to_string().as_bytes());
    put(&id.0.to_le_bytes());
    put(&euc_reflect::to_binary(&params_value(params)));
    for input in inputs {
        match input {
            Some(source) => {
                let upstream = &earlier[source.node];
                put(&[1]);
                put(&upstream.key.0);
                put(upstream.desc.outputs[source.output].name.as_bytes());
            }
            None => put(&[0]),
        }
    }
    NodeKey(*hasher.finalize().as_bytes())
}
