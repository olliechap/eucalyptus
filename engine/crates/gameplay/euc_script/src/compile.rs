//! The graph type checker and the lowering to [`GraphProgram`].

use std::collections::{BTreeMap, BTreeSet};

use crate::api::ScriptApi;
use crate::graph::{NodeId, PinId, PinType, ScriptGraph, Value, GRAPH_VERSION};
use crate::ir::{
    BlockId, CapabilitySet, GateAction, GraphEntry, GraphProgram, HostCapability, IrBlock, IrLoc,
    IrOp, IrTerm, NodeStateKind, NodeStateSlot, PinRegister, Reg, StateLayout, StateVar,
};
use crate::nodes::{shape, NodeClass, NodeOp, Shape};
use crate::ScriptError;

/// How bad a diagnostic is. Errors stop compilation; warnings do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// What a diagnostic is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticSite {
    /// The whole graph, such as its version. No node is named.
    Graph,
    /// One of the graph's variables, by name.
    Variable(String),
    Node(NodeId),
    Pin(NodeId, PinId),
}

/// One finding of the type checker, pointing at a node and pin when it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphDiagnostic {
    /// `None` for problems with the whole graph or one of its variables.
    pub node: Option<NodeId>,
    pub pin: Option<PinId>,
    /// The variable a problem is with, when it is with one.
    pub variable: Option<String>,
    pub severity: Severity,
    pub message: String,
}

impl GraphDiagnostic {
    pub fn site(&self) -> DiagnosticSite {
        match (&self.node, &self.pin, &self.variable) {
            (Some(node), Some(pin), _) => DiagnosticSite::Pin(*node, pin.clone()),
            (Some(node), None, _) => DiagnosticSite::Node(*node),
            (None, _, Some(name)) => DiagnosticSite::Variable(name.clone()),
            (None, _, None) => DiagnosticSite::Graph,
        }
    }
}

impl std::fmt::Display for GraphDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let level = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        match self.site() {
            DiagnosticSite::Pin(node, pin) => {
                write!(f, "{level}: node {} pin {pin}: {}", node.0, self.message)
            }
            DiagnosticSite::Node(node) => write!(f, "{level}: node {}: {}", node.0, self.message),
            DiagnosticSite::Variable(name) => {
                write!(f, "{level}: variable {name}: {}", self.message)
            }
            DiagnosticSite::Graph => write!(f, "{level}: graph: {}", self.message),
        }
    }
}

/// Checks graphs and compiles them to [`GraphProgram`].
///
/// Programs run on the interpreter in [`crate::ScriptHost`], or as Rust from
/// [`GraphCompiler::emit_rust`] (SCRIPT-06). The WASM back end (`emit_wasm`) is later work.
pub struct GraphCompiler;

impl GraphCompiler {
    /// Every error and warning for `graph` against `api`.
    pub fn diagnostics(graph: &ScriptGraph, api: &ScriptApi) -> Vec<GraphDiagnostic> {
        Analysis::run(graph, api).diags
    }

    /// `Ok` when the graph has no errors. Warnings alone pass.
    pub fn check(graph: &ScriptGraph, api: &ScriptApi) -> Result<(), Vec<GraphDiagnostic>> {
        let diags = Self::diagnostics(graph, api);
        if diags.iter().any(|d| d.severity == Severity::Error) {
            Err(diags)
        } else {
            Ok(())
        }
    }

    /// Type-checks and lowers a graph.
    pub fn compile(
        graph: &ScriptGraph,
        api: &ScriptApi,
    ) -> Result<GraphProgram, Vec<GraphDiagnostic>> {
        let analysis = Analysis::run(graph, api);
        if analysis.diags.iter().any(|d| d.severity == Severity::Error) {
            return Err(analysis.diags);
        }
        Ok(Lower::new(graph, &analysis).run())
    }

    /// Compiles, folding diagnostics into a [`ScriptError::Graph`] that counts the errors.
    pub fn compile_or_error(
        graph: &ScriptGraph,
        api: &ScriptApi,
    ) -> Result<GraphProgram, ScriptError> {
        Self::compile(graph, api).map_err(|diags| {
            ScriptError::Graph(
                diags
                    .iter()
                    .filter(|d| d.severity == Severity::Error)
                    .count(),
            )
        })
    }
}

type PinKey = (NodeId, String);

struct Analysis {
    shapes: BTreeMap<NodeId, Shape>,
    data_in: BTreeMap<PinKey, PinKey>,
    exec_out: BTreeMap<PinKey, PinKey>,
    diags: Vec<GraphDiagnostic>,
}

impl Analysis {
    fn error(&mut self, node: Option<NodeId>, pin: Option<&str>, message: impl Into<String>) {
        self.push(Severity::Error, node, pin, message);
    }

    fn push(
        &mut self,
        severity: Severity,
        node: Option<NodeId>,
        pin: Option<&str>,
        message: impl Into<String>,
    ) {
        self.diags.push(GraphDiagnostic {
            node,
            pin: pin.map(PinId::from),
            variable: None,
            severity,
            message: message.into(),
        });
    }

    fn variable_error(&mut self, name: &str, message: impl Into<String>) {
        self.diags.push(GraphDiagnostic {
            node: None,
            pin: None,
            variable: Some(name.to_string()),
            severity: Severity::Error,
            message: message.into(),
        });
    }

    fn run(graph: &ScriptGraph, api: &ScriptApi) -> Analysis {
        let mut an = Analysis {
            shapes: BTreeMap::new(),
            data_in: BTreeMap::new(),
            exec_out: BTreeMap::new(),
            diags: Vec::new(),
        };
        if graph.graph_version > GRAPH_VERSION {
            an.error(
                None,
                None,
                format!(
                    "graph version {} is newer than this build reads ({GRAPH_VERSION})",
                    graph.graph_version
                ),
            );
        }
        if !api.version().supports(graph.api_version) {
            an.error(
                None,
                None,
                format!(
                    "graph needs API {}.{}, host has {}.{}",
                    graph.api_version.major,
                    graph.api_version.minor,
                    api.version().major,
                    api.version().minor
                ),
            );
        }
        an.check_variables(graph);
        an.build_shapes(graph, api);
        an.check_defaults(graph);
        an.check_links(graph);
        an.check_pure_cycles();
        an.warn_unreachable();
        an
    }

    fn check_variables(&mut self, graph: &ScriptGraph) {
        let mut seen = BTreeSet::new();
        for var in &graph.variables {
            if !seen.insert(var.name.as_str()) {
                self.variable_error(
                    &var.name,
                    format!("variable {} is declared twice", var.name),
                );
            }
            if var.name.is_empty() {
                self.variable_error(&var.name, "a variable has no name");
            }
            if var.ty == PinType::Exec {
                self.variable_error(&var.name, format!("variable {} cannot be Exec", var.name));
            } else if let Some(default) = &var.default
                && default.to_value(var.ty).is_none()
            {
                self.variable_error(
                    &var.name,
                    format!("variable {} default is not a {}", var.name, var.ty.name()),
                );
            }
        }
    }

    fn build_shapes(&mut self, graph: &ScriptGraph, api: &ScriptApi) {
        for node in &graph.nodes {
            if self.shapes.contains_key(&node.id) {
                self.error(
                    Some(node.id),
                    None,
                    format!("node id {} is used twice", node.id.0),
                );
                continue;
            }
            match shape(node, api, &graph.variables) {
                Ok(shape) => {
                    self.shapes.insert(node.id, shape);
                }
                Err(err) => self.error(Some(node.id), err.pin.as_deref(), err.message),
            }
        }
    }

    fn check_defaults(&mut self, graph: &ScriptGraph) {
        let mut found = Vec::new();
        for node in &graph.nodes {
            let Some(shape) = self.shapes.get(&node.id) else {
                continue;
            };
            for (pin, literal) in &node.pin_defaults {
                match shape.input(&pin.0) {
                    None => found.push((
                        node.id,
                        pin.0.clone(),
                        "no input pin with this name".to_string(),
                    )),
                    Some(p) if p.ty == PinType::Exec => found.push((
                        node.id,
                        pin.0.clone(),
                        "exec pins take no default".to_string(),
                    )),
                    Some(p) if literal.to_value(p.ty).is_none() => found.push((
                        node.id,
                        pin.0.clone(),
                        format!("default is not a {}", p.ty.name()),
                    )),
                    Some(_) => {}
                }
            }
        }
        for (node, pin, message) in found {
            self.error(Some(node), Some(&pin), message);
        }
    }

    fn check_links(&mut self, graph: &ScriptGraph) {
        let ids: BTreeSet<NodeId> = graph.nodes.iter().map(|n| n.id).collect();
        for link in &graph.links {
            let (from, to) = (&link.from, &link.to);
            if !ids.contains(&from.node) {
                self.error(
                    Some(to.node),
                    Some(&to.pin.0),
                    format!("link from missing node {}", from.node.0),
                );
                continue;
            }
            if !ids.contains(&to.node) {
                self.error(
                    Some(from.node),
                    Some(&from.pin.0),
                    format!("link to missing node {}", to.node.0),
                );
                continue;
            }
            let (Some(from_shape), Some(to_shape)) =
                (self.shapes.get(&from.node), self.shapes.get(&to.node))
            else {
                continue; // The bad node is already reported.
            };
            let from_ty = match from_shape.output(&from.pin.0) {
                Some(p) => p.ty,
                None => {
                    let message = if from_shape.input(&from.pin.0).is_some() {
                        "link starts at an input pin"
                    } else {
                        "no output pin with this name"
                    };
                    self.error(Some(from.node), Some(&from.pin.0), message);
                    continue;
                }
            };
            let to_ty = match to_shape.input(&to.pin.0) {
                Some(p) => p.ty,
                None => {
                    let message = if to_shape.output(&to.pin.0).is_some() {
                        "link ends at an output pin"
                    } else {
                        "no input pin with this name"
                    };
                    self.error(Some(to.node), Some(&to.pin.0), message);
                    continue;
                }
            };
            let from_key = (from.node, from.pin.0.clone());
            let to_key = (to.node, to.pin.0.clone());
            match (from_ty == PinType::Exec, to_ty == PinType::Exec) {
                (true, true) => {
                    if !insert_once(&mut self.exec_out, from_key, to_key) {
                        self.error(
                            Some(from.node),
                            Some(&from.pin.0),
                            "exec output links to more than one node; use flow.sequence",
                        );
                    }
                }
                (false, false) => {
                    if !from_ty.converts_to(to_ty) {
                        self.error(
                            Some(to.node),
                            Some(&to.pin.0),
                            format!(
                                "type mismatch: {} output from node {} into a {} input",
                                from_ty.name(),
                                from.node.0,
                                to_ty.name()
                            ),
                        );
                    } else if !insert_once(&mut self.data_in, to_key, from_key) {
                        self.error(
                            Some(to.node),
                            Some(&to.pin.0),
                            "input has more than one link",
                        );
                    }
                }
                _ => self.error(
                    Some(to.node),
                    Some(&to.pin.0),
                    format!(
                        "type mismatch: {} output from node {} into a {} input",
                        from_ty.name(),
                        from.node.0,
                        to_ty.name()
                    ),
                ),
            }
        }
    }

    fn check_pure_cycles(&mut self) {
        // 0 = unvisited, 1 = on the stack, 2 = done.
        let mut mark: BTreeMap<NodeId, u8> = BTreeMap::new();
        let mut cyclic = BTreeSet::new();
        let pure: Vec<NodeId> = self
            .shapes
            .iter()
            .filter(|(_, s)| s.class == NodeClass::Pure)
            .map(|(id, _)| *id)
            .collect();
        for start in pure {
            if mark.get(&start).copied().unwrap_or(0) != 0 {
                continue;
            }
            // Iterative DFS over data sources that are pure nodes.
            let mut stack = vec![(start, 0usize)];
            mark.insert(start, 1);
            while let Some((node, next)) = stack.pop() {
                let sources = self.pure_sources(node);
                if next < sources.len() {
                    stack.push((node, next + 1));
                    let src = sources[next];
                    match mark.get(&src).copied().unwrap_or(0) {
                        0 => {
                            mark.insert(src, 1);
                            stack.push((src, 0));
                        }
                        1 => {
                            cyclic.insert(src);
                        }
                        _ => {}
                    }
                } else {
                    mark.insert(node, 2);
                }
            }
        }
        for node in cyclic {
            self.error(
                Some(node),
                None,
                "data links form a loop through pure nodes",
            );
        }
    }

    fn pure_sources(&self, node: NodeId) -> Vec<NodeId> {
        let Some(shape) = self.shapes.get(&node) else {
            return Vec::new();
        };
        shape
            .inputs
            .iter()
            .filter_map(|p| self.data_in.get(&(node, p.name.clone())))
            .map(|(src, _)| *src)
            .filter(|src| {
                self.shapes
                    .get(src)
                    .is_some_and(|s| s.class == NodeClass::Pure)
            })
            .collect()
    }

    fn warn_unreachable(&mut self) {
        let targets: BTreeSet<NodeId> = self.exec_out.values().map(|(n, _)| *n).collect();
        let unreachable: Vec<NodeId> = self
            .shapes
            .iter()
            .filter(|(id, s)| s.class == NodeClass::Impure && !targets.contains(id))
            .map(|(id, _)| *id)
            .collect();
        for node in unreachable {
            self.push(
                Severity::Warning,
                Some(node),
                None,
                "no exec link reaches this node, so it never runs",
            );
        }
    }
}

struct Lower<'a> {
    graph: &'a ScriptGraph,
    an: &'a Analysis,
    registers: Vec<Value>,
    out_reg: BTreeMap<PinKey, Reg>,
    /// The register each wired or defaulted data input read first, for the debugger.
    in_reg: BTreeMap<PinKey, Reg>,
    block_of: BTreeMap<PinKey, BlockId>,
    slot_of: BTreeMap<NodeId, u32>,
    slots: Vec<NodeStateSlot>,
    blocks: Vec<IrBlock>,
    source_map: Vec<(IrLoc, NodeId)>,
    host_items: Vec<String>,
    event_names: Vec<String>,
    caps: BTreeSet<HostCapability>,
    max_args: usize,
}

impl<'a> Lower<'a> {
    fn new(graph: &'a ScriptGraph, an: &'a Analysis) -> Self {
        Self {
            graph,
            an,
            registers: Vec::new(),
            out_reg: BTreeMap::new(),
            in_reg: BTreeMap::new(),
            block_of: BTreeMap::new(),
            slot_of: BTreeMap::new(),
            slots: Vec::new(),
            blocks: Vec::new(),
            source_map: Vec::new(),
            host_items: Vec::new(),
            event_names: Vec::new(),
            caps: BTreeSet::new(),
            max_args: 0,
        }
    }

    fn reg(&mut self, value: Value) -> Reg {
        self.registers.push(value);
        Reg(self.registers.len() as u32 - 1)
    }

    fn host_item(&mut self, name: &str) -> u32 {
        intern(&mut self.host_items, name)
    }

    fn run(mut self) -> GraphProgram {
        let an = self.an;
        // Output registers for every data output.
        for (id, shape) in &an.shapes {
            for pin in shape.outputs.iter().filter(|p| p.ty != PinType::Exec) {
                let reg = self.reg(Value::default_for(pin.ty));
                self.out_reg.insert((*id, pin.name.clone()), reg);
            }
        }
        // State slots and one block per exec input.
        for (id, shape) in &an.shapes {
            let kind = match shape.op {
                NodeOp::Gate { start_open } => Some(NodeStateKind::Gate { start_open }),
                NodeOp::DoOnce { start_closed } => Some(NodeStateKind::DoOnce { start_closed }),
                NodeOp::Delay => Some(NodeStateKind::Delay),
                _ => None,
            };
            if let Some(kind) = kind {
                self.slot_of.insert(*id, self.slots.len() as u32);
                self.slots.push(NodeStateSlot { node: *id, kind });
            }
            if shape.class == NodeClass::Impure {
                for pin in shape.inputs.iter().filter(|p| p.ty == PinType::Exec) {
                    let block = BlockId(self.block_of.len() as u32);
                    self.block_of.insert((*id, pin.name.clone()), block);
                }
            }
        }
        let mut order: Vec<(PinKey, BlockId)> =
            self.block_of.iter().map(|(k, b)| (k.clone(), *b)).collect();
        order.sort_by_key(|(_, b)| *b);
        for ((node, pin), block) in order {
            let built = self.build_block(node, &pin, block);
            self.blocks.push(built);
        }
        let mut entries = Vec::new();
        for (id, shape) in &an.shapes {
            if let NodeOp::Event(event) = &shape.op {
                let outputs = shape
                    .outputs
                    .iter()
                    .filter(|p| p.ty != PinType::Exec)
                    .map(|p| self.out_reg[&(*id, p.name.clone())])
                    .collect();
                entries.push(GraphEntry {
                    node: *id,
                    event: event.clone(),
                    block: self.next(*id, "then"),
                    outputs,
                });
            }
        }
        let variables = self
            .graph
            .variables
            .iter()
            .map(|v| StateVar {
                name: v.name.clone(),
                ty: v.ty,
                default: v
                    .default
                    .as_ref()
                    .and_then(|d| d.to_value(v.ty))
                    .unwrap_or(Value::default_for(v.ty)),
            })
            .collect();
        self.source_map.sort_by_key(|(loc, _)| *loc);
        let pin = |output: bool| {
            move |((node, pin), reg): (&PinKey, &Reg)| PinRegister {
                node: *node,
                pin: pin.clone(),
                output,
                reg: *reg,
            }
        };
        let mut pin_registers: Vec<PinRegister> = self
            .in_reg
            .iter()
            .map(pin(false))
            .chain(self.out_reg.iter().map(pin(true)))
            .collect();
        pin_registers.sort_by(|a, b| (a.node, a.output, &a.pin).cmp(&(b.node, b.output, &b.pin)));
        GraphProgram {
            source: self.graph.source,
            api: self.graph.api_version,
            entries,
            blocks: self.blocks,
            state_layout: StateLayout {
                variables,
                nodes: self.slots,
            },
            source_map: self.source_map,
            capabilities: CapabilitySet(self.caps),
            registers: self.registers,
            host_items: self.host_items,
            event_names: self.event_names,
            max_args: self.max_args,
            pin_registers,
        }
    }

    /// The block an exec output leads to, if it is linked.
    fn next(&self, node: NodeId, pin: &str) -> Option<BlockId> {
        let target = self.an.exec_out.get(&(node, pin.to_string()))?;
        self.block_of.get(target).copied()
    }

    fn build_block(&mut self, node: NodeId, pin: &str, block: BlockId) -> IrBlock {
        let an = self.an;
        let shape = &an.shapes[&node];
        let mut ops: Vec<(IrOp, NodeId)> = Vec::new();
        let mut emitted = BTreeSet::new();
        let term = match &shape.op {
            NodeOp::Emit(name) => {
                let event = intern(&mut self.event_names, name);
                self.caps.insert(HostCapability::EmitEvents);
                ops.push((IrOp::Emit { event }, node));
                IrTerm::Goto(self.next(node, "then"))
            }
            NodeOp::Branch => {
                let cond = self.input(node, "condition", &mut ops, &mut emitted);
                IrTerm::Branch {
                    cond,
                    on_true: self.next(node, "true"),
                    on_false: self.next(node, "false"),
                }
            }
            NodeOp::Sequence(count) => IrTerm::Sequence(
                (0..*count)
                    .map(|i| self.next(node, &format!("then_{i}")))
                    .collect(),
            ),
            NodeOp::Gate { .. } => IrTerm::Gate {
                slot: self.slot_of[&node],
                action: match pin {
                    "open" => GateAction::Open,
                    "close" => GateAction::Close,
                    "toggle" => GateAction::Toggle,
                    _ => GateAction::Enter,
                },
                exit: self.next(node, "exit"),
            },
            NodeOp::DoOnce { .. } => IrTerm::DoOnce {
                slot: self.slot_of[&node],
                reset: pin == "reset",
                completed: self.next(node, "completed"),
            },
            NodeOp::Delay => {
                let ticks = self.input(node, "ticks", &mut ops, &mut emitted);
                IrTerm::Delay {
                    slot: self.slot_of[&node],
                    ticks,
                    completed: self.next(node, "completed"),
                }
            }
            NodeOp::VarSet(var) => {
                let var = *var;
                let src = self.input(node, "value", &mut ops, &mut emitted);
                let dst = self.out_reg[&(node, "value".to_string())];
                ops.push((IrOp::StoreVar { var, src }, node));
                ops.push((IrOp::Copy { dst, src }, node));
                IrTerm::Goto(self.next(node, "then"))
            }
            NodeOp::HostSet(name) => {
                let item = self.host_item(name);
                self.caps
                    .insert(HostCapability::WriteProperty(name.clone()));
                let src = self.input(node, "value", &mut ops, &mut emitted);
                ops.push((IrOp::HostSet { item, src }, node));
                IrTerm::Goto(self.next(node, "then"))
            }
            NodeOp::HostCall(name) => {
                let op = self.host_call(node, name, &mut ops, &mut emitted);
                ops.push((op, node));
                IrTerm::Goto(self.next(node, "then"))
            }
            // Events and pure nodes have no exec inputs, so no blocks.
            _ => IrTerm::Goto(None),
        };
        for (index, (_, op_node)) in ops.iter().enumerate() {
            self.source_map.push((
                IrLoc {
                    block,
                    op: index as u32,
                },
                *op_node,
            ));
        }
        self.source_map.push((
            IrLoc {
                block,
                op: ops.len() as u32,
            },
            node,
        ));
        IrBlock {
            node,
            ops: ops.into_iter().map(|(op, _)| op).collect(),
            term,
        }
    }

    fn host_call(
        &mut self,
        node: NodeId,
        name: &str,
        ops: &mut Vec<(IrOp, NodeId)>,
        emitted: &mut BTreeSet<NodeId>,
    ) -> IrOp {
        let item = self.host_item(name);
        self.caps
            .insert(HostCapability::CallFunction(name.to_string()));
        let params: Vec<String> = self.an.shapes[&node]
            .inputs
            .iter()
            .filter(|p| p.ty != PinType::Exec)
            .map(|p| p.name.clone())
            .collect();
        let args: Vec<Reg> = params
            .iter()
            .map(|p| self.input(node, p, ops, emitted))
            .collect();
        self.max_args = self.max_args.max(args.len());
        let dst = self.out_reg.get(&(node, "result".to_string())).copied();
        IrOp::HostCall { item, args, dst }
    }

    /// The register holding the value of `node.pin`, emitting ops to compute it.
    fn input(
        &mut self,
        node: NodeId,
        pin: &str,
        ops: &mut Vec<(IrOp, NodeId)>,
        emitted: &mut BTreeSet<NodeId>,
    ) -> Reg {
        let reg = self.read_input(node, pin, ops, emitted);
        self.in_reg.entry((node, pin.to_string())).or_insert(reg);
        reg
    }

    fn read_input(
        &mut self,
        node: NodeId,
        pin: &str,
        ops: &mut Vec<(IrOp, NodeId)>,
        emitted: &mut BTreeSet<NodeId>,
    ) -> Reg {
        let want = self.an.shapes[&node]
            .input(pin)
            .map(|p| p.ty)
            .unwrap_or(PinType::Bool);
        let key = (node, pin.to_string());
        let Some((src, src_pin)) = self.an.data_in.get(&key).cloned() else {
            let value = self
                .graph
                .node(node)
                .and_then(|n| n.pin_defaults.get(&PinId::from(pin)))
                .and_then(|lit| lit.to_value(want))
                .unwrap_or(Value::default_for(want));
            return self.reg(value);
        };
        let src_shape = &self.an.shapes[&src];
        let have = src_shape.output(&src_pin).map(|p| p.ty).unwrap_or(want);
        if src_shape.class == NodeClass::Pure && emitted.insert(src) {
            self.emit_pure(src, ops, emitted);
        }
        let reg = self.out_reg[&(src, src_pin)];
        if have == PinType::Int && want == PinType::Float {
            let dst = self.reg(Value::Float(0.0));
            ops.push((IrOp::Widen { dst, src: reg }, node));
            return dst;
        }
        reg
    }

    fn emit_pure(
        &mut self,
        node: NodeId,
        ops: &mut Vec<(IrOp, NodeId)>,
        emitted: &mut BTreeSet<NodeId>,
    ) {
        let shape = &self.an.shapes[&node];
        let op = shape.op.clone();
        let input_names: Vec<String> = shape.inputs.iter().map(|p| p.name.clone()).collect();
        let outs: Vec<Reg> = shape
            .outputs
            .iter()
            .map(|p| self.out_reg[&(node, p.name.clone())])
            .collect();
        if let NodeOp::HostCall(name) = &op {
            let call = self.host_call(node, name, ops, emitted);
            ops.push((call, node));
            return;
        }
        let ins: Vec<Reg> = input_names
            .iter()
            .map(|p| self.input(node, p, ops, emitted))
            .collect();
        let ir = match op {
            NodeOp::Unary(op) => IrOp::Unary {
                op,
                dst: outs[0],
                a: ins[0],
            },
            NodeOp::Binary(op) => IrOp::Binary {
                op,
                dst: outs[0],
                a: ins[0],
                b: ins[1],
            },
            NodeOp::Ternary(op) => IrOp::Ternary {
                op,
                dst: outs[0],
                a: ins[0],
                b: ins[1],
                c: ins[2],
            },
            NodeOp::MakeVec3 => IrOp::MakeVec3 {
                dst: outs[0],
                x: ins[0],
                y: ins[1],
                z: ins[2],
            },
            NodeOp::BreakVec3 => IrOp::BreakVec3 {
                src: ins[0],
                x: outs[0],
                y: outs[1],
                z: outs[2],
            },
            NodeOp::Make(what) => IrOp::Make {
                what,
                dst: outs[0],
                parts: four(&ins),
            },
            NodeOp::Break(what) => IrOp::Break {
                what,
                src: ins[0],
                parts: four(&outs),
            },
            NodeOp::VarGet(var) => IrOp::LoadVar { dst: outs[0], var },
            NodeOp::HostGet(name) => {
                self.caps.insert(HostCapability::ReadProperty(name.clone()));
                IrOp::HostGet {
                    dst: outs[0],
                    item: self.host_item(&name),
                }
            }
            NodeOp::Wind => {
                self.caps.insert(HostCapability::ReadWind);
                IrOp::Wind {
                    position: ins[0],
                    altitude: ins[1],
                    velocity: outs[0],
                    speed: outs[1],
                    gust: outs[2],
                }
            }
            NodeOp::Time => IrOp::Time {
                seconds: outs[0],
                tick: outs[1],
            },
            // Only pure ops reach here.
            _ => return,
        };
        ops.push((ir, node));
    }
}

/// The first four registers of `regs`, padded with the first: a compound uses only as many as
/// it has parts.
fn four(regs: &[Reg]) -> [Reg; 4] {
    let at = |i: usize| regs.get(i).or(regs.first()).copied().unwrap_or(Reg(0));
    [at(0), at(1), at(2), at(3)]
}

/// Inserts `key` unless it is already there. Returns whether it was inserted.
fn insert_once(map: &mut BTreeMap<PinKey, PinKey>, key: PinKey, value: PinKey) -> bool {
    match map.entry(key) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(value);
            true
        }
        std::collections::btree_map::Entry::Occupied(_) => false,
    }
}

fn intern(list: &mut Vec<String>, name: &str) -> u32 {
    match list.iter().position(|n| n == name) {
        Some(index) => index as u32,
        None => {
            list.push(name.to_string());
            list.len() as u32 - 1
        }
    }
}
