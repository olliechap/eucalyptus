//! The graph equivalence corpus: hand-built fixtures for every fault path and control-flow
//! shape, and seeded, well-typed random graphs over every node kind and pin type. Generic test
//! graphs only.

use std::collections::BTreeMap;

use euc_script::nodes::{node_signature, NodeSignature, CORE_NODE_KINDS};
use euc_script::{ApiItemKind, GraphCompiler, Literal, NodeId, PinType, ScriptApi, ScriptGraph};

use super::probe::{bindings, API};

/// How many graphs the corpus holds.
pub const SIZE: usize = 200;

/// Every graph of the corpus by name, fixtures first, then the random ones.
pub fn corpus() -> Vec<(String, ScriptGraph)> {
    let mut graphs = fixtures();
    let api = bindings().api().clone();
    let mut seed = 0u64;
    while graphs.len() < SIZE {
        let graph = random_graph(seed, &api);
        graphs.push((format!("rand_{seed:03}"), graph));
        seed += 1;
    }
    graphs
}

/// A small, fixed random stream (SplitMix64), so the corpus is the same on every machine.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x005e_ed0f_9a7c_0de5)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// True `percent` times in 100.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

pub const FLOATS: &[f64] = &[
    0.0, -0.0, 1.0, -1.0, 0.5, 2.25, -3.75, 100.0, 1e-3, 1234.5678, 0.1, 7.0, -42.125, 1e-7,
];
pub const INTS: &[i64] = &[
    0,
    1,
    -1,
    2,
    5,
    7,
    13,
    -5,
    300,
    65_536,
    2_147_483_648,
    5_000_000_000,
    i64::MIN,
    i64::MAX,
];
const PARTS: &[f32] = &[0.0, 1.0, -1.0, 0.5, 2.0, -3.25, 10.0, 0.125];
/// Unit quaternions, `(x, y, z, w)`.
pub const UNIT_QUATS: &[[f32; 4]] = &[
    [0.0, 0.0, 0.0, 1.0],
    [0.0, 0.707_106_77, 0.0, 0.707_106_77],
    [0.5, 0.5, 0.5, 0.5],
    [0.0, 0.0, 1.0, 0.0],
    [-0.182_574_18, 0.365_148_37, -0.547_722_6, 0.730_296_7],
];

fn parts<const N: usize>(rng: &mut Rng) -> [f32; N] {
    std::array::from_fn(|_| *rng.pick(PARTS))
}

/// A literal for a pin of `ty`, or `None` for a type literals cannot hold (an entity).
pub fn literal(rng: &mut Rng, ty: PinType) -> Option<Literal> {
    Some(match ty {
        PinType::Bool => Literal::Bool(rng.chance(50)),
        PinType::Int => Literal::Int(*rng.pick(INTS)),
        PinType::Float => Literal::Float(*rng.pick(FLOATS)),
        PinType::Vec2 => Literal::Vec2(parts(rng)),
        PinType::Vec3 => Literal::Vec3(parts(rng)),
        PinType::Vec4 => Literal::Vec4(parts(rng)),
        PinType::Quat => Literal::Vec4(*rng.pick(UNIT_QUATS)),
        PinType::Transform => {
            let s: [f32; 3] = std::array::from_fn(|_| *rng.pick(&[1.0f32, 2.0, 0.5, -1.0]));
            Literal::Transform(parts(rng), *rng.pick(UNIT_QUATS), s)
        }
        PinType::Entity | PinType::Exec => return None,
    })
}

const VALUE_TYPES: &[PinType] = &[
    PinType::Bool,
    PinType::Int,
    PinType::Float,
    PinType::Vec2,
    PinType::Vec3,
    PinType::Vec4,
    PinType::Quat,
    PinType::Transform,
    PinType::Entity,
];

/// A node kind with its params.
#[derive(Clone, Debug)]
struct Template {
    kind: &'static str,
    params: Vec<(&'static str, Literal)>,
    sig: NodeSignature,
}

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

/// Builds graphs one node at a time from templates, linking every new input to an earlier
/// output, so data never loops.
struct Gen<'a> {
    rng: Rng,
    api: &'a ScriptApi,
    graph: ScriptGraph,
    pure: Vec<Template>,
    impure: Vec<Template>,
    /// Data outputs so far: node, pin, type.
    sources: Vec<(NodeId, String, PinType)>,
    /// Impure nodes and their exec inputs.
    exec_targets: Vec<(NodeId, Vec<String>)>,
    nodes_left: usize,
}

impl<'a> Gen<'a> {
    fn template(
        &self,
        kind: &'static str,
        params: Vec<(&'static str, Literal)>,
    ) -> Option<Template> {
        let mut scratch = ScriptGraph::new(API);
        scratch.variables = self.graph.variables.clone();
        let id = scratch.add_with(
            kind,
            &params
                .iter()
                .map(|(k, v)| (*k, v.clone()))
                .collect::<Vec<_>>(),
        );
        let sig = node_signature(scratch.node(id)?, self.api, &scratch.variables).ok()?;
        Some(Template { kind, params, sig })
    }

    fn new(seed: u64, api: &'a ScriptApi) -> Self {
        let mut rng = Rng::new(seed);
        let mut graph = ScriptGraph::new(API);
        for i in 0..1 + rng.below(4) {
            let ty = *rng.pick(VALUE_TYPES);
            let default = if rng.chance(70) {
                literal(&mut rng, ty)
            } else {
                None
            };
            graph.add_variable(&format!("v{i}"), ty, default);
        }
        let mut b = Gen {
            rng,
            api,
            graph,
            pure: Vec::new(),
            impure: Vec::new(),
            sources: Vec::new(),
            exec_targets: Vec::new(),
            nodes_left: 0,
        };
        let mut pure = Vec::new();
        let mut impure = Vec::new();
        for (kind, _) in CORE_NODE_KINDS {
            let kind: &'static str = kind;
            if kind.starts_with("event.")
                || kind.starts_with("flow.")
                || kind.starts_with("var.")
                || kind.starts_with("host.")
            {
                continue;
            }
            pure.extend(b.template(kind, Vec::new()));
        }
        let vars: Vec<String> = b.graph.variables.iter().map(|v| v.name.clone()).collect();
        for name in &vars {
            pure.extend(b.template("var.get", vec![("name", text(name))]));
            impure.extend(b.template("var.set", vec![("name", text(name))]));
        }
        for item in api.items() {
            let name = item.name.clone();
            match &item.kind {
                ApiItemKind::Property { writable, .. } => {
                    pure.extend(b.template("host.get", vec![("item", text(&name))]));
                    if *writable {
                        impure.extend(b.template("host.set", vec![("item", text(&name))]));
                    }
                }
                ApiItemKind::Function { pure: true, .. } => {
                    pure.extend(b.template("host.call", vec![("item", text(&name))]));
                }
                ApiItemKind::Function { .. } => {
                    impure.extend(b.template("host.call", vec![("item", text(&name))]));
                }
            }
        }
        for name in ["e0", "e1", "e2"] {
            impure.extend(b.template("event.emit", vec![("name", text(name))]));
        }
        impure.extend(b.template("flow.branch", Vec::new()));
        impure.extend(b.template("flow.branch", Vec::new()));
        impure.extend(b.template("flow.sequence", vec![("outputs", Literal::Int(2))]));
        impure.extend(b.template("flow.sequence", vec![("outputs", Literal::Int(3))]));
        impure.extend(b.template("flow.gate", vec![("start_open", Literal::Bool(true))]));
        impure.extend(b.template("flow.gate", vec![("start_open", Literal::Bool(false))]));
        impure.extend(b.template("flow.do_once", vec![("start_closed", Literal::Bool(false))]));
        impure.extend(b.template("flow.do_once", vec![("start_closed", Literal::Bool(true))]));
        impure.extend(b.template("flow.delay", Vec::new()));
        impure.extend(b.template("flow.delay", Vec::new()));
        b.pure = pure;
        b.impure = impure;
        b
    }

    fn add(&mut self, t: &Template) -> NodeId {
        let params: Vec<(&str, Literal)> = t.params.iter().map(|(k, v)| (*k, v.clone())).collect();
        self.nodes_left = self.nodes_left.saturating_sub(1);
        self.graph.add_with(t.kind, &params)
    }

    /// Links or defaults every data input of `node`.
    fn fill_inputs(&mut self, node: NodeId, sig: &NodeSignature, depth: usize) {
        for (pin, ty) in &sig.inputs {
            if *ty == PinType::Exec {
                continue;
            }
            match self.expr(*ty, depth + 1) {
                Some((src, src_pin)) => self.graph.connect(src, &src_pin, node, pin),
                None => {
                    if self.rng.chance(70)
                        && let Some(lit) = literal(&mut self.rng, *ty)
                    {
                        self.graph.set_default(node, pin, lit);
                    }
                }
            }
        }
    }

    /// An output of type `ty` (or an `Int` for a `Float`) to link an input to, making pure
    /// nodes as needed; `None` leaves the input unlinked.
    fn expr(&mut self, ty: PinType, depth: usize) -> Option<(NodeId, String)> {
        if self.rng.chance(15) {
            return None;
        }
        let accepts = |have: PinType| have == ty || (ty == PinType::Float && have == PinType::Int);
        if self.rng.chance(25) {
            let found: Vec<(NodeId, String)> = self
                .sources
                .iter()
                .filter(|(_, _, have)| accepts(*have))
                .map(|(n, p, _)| (*n, p.clone()))
                .collect();
            if !found.is_empty() {
                return Some(self.rng.pick(&found).clone());
            }
        }
        let leaf = depth >= 4 || self.nodes_left == 0;
        let choices: Vec<(usize, String)> = self
            .pure
            .iter()
            .enumerate()
            .filter(|(_, t)| !leaf || t.sig.inputs.is_empty())
            .flat_map(|(i, t)| {
                // An `Int` source for a `Float` input now and then, not as often as a `Float`.
                t.sig
                    .outputs
                    .iter()
                    .filter(move |(_, have)| {
                        accepts(*have) && (*have == ty || ty != PinType::Float || i % 4 == 0)
                    })
                    .map(move |(pin, _)| (i, pin.clone()))
            })
            .collect();
        if choices.is_empty() {
            return None;
        }
        let (index, pin) = self.rng.pick(&choices).clone();
        let template = self.pure[index].clone();
        let node = self.add(&template);
        self.fill_inputs(node, &template.sig, depth);
        for (out, out_ty) in &template.sig.outputs {
            self.sources.push((node, out.clone(), *out_ty));
        }
        Some((node, pin))
    }

    /// A chain of impure nodes after exec output `from`.
    fn chain(&mut self, from: (NodeId, String), steps: usize) {
        if steps == 0 || self.nodes_left == 0 || self.rng.chance(12) {
            return;
        }
        if self.rng.chance(4) && !self.exec_targets.is_empty() {
            // Into a node that is already there: a merge, now and then a loop.
            let (node, inputs) = self.rng.pick(&self.exec_targets).clone();
            let pin = self.rng.pick(&inputs).clone();
            self.graph.connect(from.0, &from.1, node, &pin);
            return;
        }
        let template = self.rng.pick(&self.impure).clone();
        let node = self.add(&template);
        self.fill_inputs(node, &template.sig, 0);
        let exec_in: Vec<String> = template
            .sig
            .inputs
            .iter()
            .filter(|(_, ty)| *ty == PinType::Exec)
            .map(|(p, _)| p.clone())
            .collect();
        let pin = match template.kind {
            "flow.gate" => self.rng.pick(&exec_in).clone(),
            "flow.do_once" if self.rng.chance(25) => "reset".to_string(),
            _ => exec_in[0].clone(),
        };
        self.graph.connect(from.0, &from.1, node, &pin);
        self.exec_targets.push((node, exec_in));
        for (out, out_ty) in &template.sig.outputs {
            if *out_ty != PinType::Exec {
                self.sources.push((node, out.clone(), *out_ty));
            }
        }
        let outs: Vec<String> = template
            .sig
            .outputs
            .iter()
            .filter(|(_, ty)| *ty == PinType::Exec)
            .map(|(p, _)| p.clone())
            .collect();
        let share = (steps - 1).div_ceil(outs.len().max(1));
        for out in outs {
            self.chain((node, out), share.max(1).min(steps - 1));
        }
    }
}

/// A well-typed random graph from `seed`.
pub fn random_graph(seed: u64, api: &ScriptApi) -> ScriptGraph {
    let mut b = Gen::new(seed, api);
    b.nodes_left = 12 + b.rng.below(28);
    let mut events: Vec<(NodeId, usize)> = Vec::new();
    let begin = b.graph.add("event.begin_play");
    events.push((begin, 3));
    if b.rng.chance(80) {
        let tick = b.graph.add("event.tick");
        b.sources.push((tick, "dt".into(), PinType::Float));
        b.sources.push((tick, "tick".into(), PinType::Int));
        events.push((tick, 6));
    }
    for (kind, percent) in [("event.trigger_enter", 50), ("event.trigger_exit", 30)] {
        if b.rng.chance(percent) {
            let trigger = *b.rng.pick(&["", "t1", "t2"]);
            let node = b.graph.add_with(kind, &[("trigger", text(trigger))]);
            b.sources.push((node, "other".into(), PinType::Entity));
            events.push((node, 4));
        }
    }
    for (name, percent) in [("e0", 60), ("e1", 40), ("e2", 20)] {
        if b.rng.chance(percent) {
            let node = b.graph.add_with("event.custom", &[("name", text(name))]);
            events.push((node, 4));
        }
    }
    for (node, steps) in events {
        b.chain((node, "then".to_string()), steps);
    }
    let graph = b.graph;
    if let Err(diags) = GraphCompiler::compile(&graph, api) {
        let text: Vec<String> = diags.iter().map(ToString::to_string).collect();
        panic!("random graph {seed} does not compile:\n{}", text.join("\n"));
    }
    graph
}

/// Connects exec `from` to a new `kind` node's `in` and returns it.
fn then(
    g: &mut ScriptGraph,
    from: (NodeId, &str),
    kind: &str,
    params: &[(&str, Literal)],
) -> NodeId {
    let node = g.add_with(kind, params);
    g.connect(from.0, from.1, node, "in");
    node
}

fn call(g: &mut ScriptGraph, from: (NodeId, &str), item: &str) -> NodeId {
    then(g, from, "host.call", &[("item", text(item))])
}

fn get(g: &mut ScriptGraph, item: &str) -> NodeId {
    g.add_with("host.get", &[("item", text(item))])
}

fn set(g: &mut ScriptGraph, from: (NodeId, &str), item: &str, src: (NodeId, &str)) -> NodeId {
    let node = then(g, from, "host.set", &[("item", text(item))]);
    g.connect(src.0, src.1, node, "value");
    node
}

/// The hand-built fixtures.
fn fixtures() -> Vec<(String, ScriptGraph)> {
    let mut out = Vec::new();

    // Nothing at all, and an event with nothing after it.
    out.push(("fx_empty".to_string(), ScriptGraph::new(API)));
    let mut g = ScriptGraph::new(API);
    g.add("event.begin_play");
    g.add("event.tick");
    out.push(("fx_unlinked_events".to_string(), g));

    // Every fault a host call can raise, on the probe's current values.
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let seq = then(
        &mut g,
        (tick, "then"),
        "flow.sequence",
        &[("outputs", Literal::Int(8))],
    );
    let int = get(&mut g, "p.int");
    let ent = get(&mut g, "p.entity");
    let flt = get(&mut g, "p.float");
    let ratio = g.add_with("host.call", &[("item", text("probe::ratio"))]);
    g.set_default(ratio, "n", Literal::Int(9));
    g.connect(int, "value", ratio, "d");
    set(&mut g, (seq, "then_0"), "p.float", (ratio, "result"));
    let tag = call(&mut g, (seq, "then_1"), "probe::tag");
    g.connect(ent, "value", tag, "e");
    g.set_default(tag, "keep", Literal::Bool(true));
    let scaled = g.add_with("host.call", &[("item", text("probe::scaled"))]);
    g.connect(int, "value", scaled, "n");
    g.set_default(scaled, "by", Literal::Float(1.5));
    set(&mut g, (seq, "then_2"), "p.float", (scaled, "result"));
    let bump = call(&mut g, (seq, "then_3"), "probe::bump");
    g.connect(int, "value", bump, "by");
    g.connect(int, "value", bump, "tag");
    let fail = call(&mut g, (seq, "then_4"), "fx.fail");
    g.connect(int, "value", fail, "n");
    let wrong = call(&mut g, (seq, "then_5"), "fx.wrong");
    g.connect(flt, "value", wrong, "x");
    call(&mut g, (seq, "then_6"), "probe::twice");
    let pick = g.add_with("host.call", &[("item", text("probe::pick"))]);
    g.connect(ent, "value", pick, "a");
    g.connect(ent, "value", pick, "b");
    set(&mut g, (seq, "then_7"), "p.entity", (pick, "result"));
    out.push(("fx_host_faults".to_string(), g));

    // An event that raises itself: the op budget stops it.
    let mut g = ScriptGraph::new(API);
    let begin = g.add("event.begin_play");
    then(
        &mut g,
        (begin, "then"),
        "event.emit",
        &[("name", text("e0"))],
    );
    let e0 = g.add_with("event.custom", &[("name", text("e0"))]);
    let count = call(&mut g, (e0, "then"), "fx.count");
    then(
        &mut g,
        (count, "then"),
        "event.emit",
        &[("name", text("e0"))],
    );
    out.push(("fx_event_loop".to_string(), g));

    // An exec loop inside one block chain.
    let mut g = ScriptGraph::new(API);
    g.add_variable("n", PinType::Int, Some(Literal::Int(0)));
    let tick = g.add("event.tick");
    let get_n = g.add_with("var.get", &[("name", text("n"))]);
    let add = g.add("int.add");
    g.connect(get_n, "value", add, "a");
    g.set_default(add, "b", Literal::Int(1));
    let store = then(&mut g, (tick, "then"), "var.set", &[("name", text("n"))]);
    g.connect(add, "result", store, "value");
    let lt = g.add("cmp.lt");
    g.connect(store, "value", lt, "a");
    g.set_default(lt, "b", Literal::Float(40.0));
    let branch = then(&mut g, (store, "then"), "flow.branch", &[]);
    g.connect(lt, "result", branch, "condition");
    g.connect(branch, "true", store, "in");
    let reset = then(&mut g, (branch, "false"), "var.set", &[("name", text("n"))]);
    g.set_default(reset, "value", Literal::Int(0));
    out.push(("fx_counted_loop".to_string(), g));

    // Gates, do-once and delays driven by custom events.
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let gate = g.add_with("flow.gate", &[("start_open", Literal::Bool(false))]);
    g.connect(tick, "then", gate, "enter");
    for (name, pin) in [("e0", "open"), ("e1", "close"), ("e2", "toggle")] {
        let e = g.add_with("event.custom", &[("name", text(name))]);
        g.connect(e, "then", gate, pin);
    }
    let once = g.add_with("flow.do_once", &[("start_closed", Literal::Bool(false))]);
    g.connect(gate, "exit", once, "in");
    let enter = g.add_with("event.trigger_enter", &[("trigger", text("t1"))]);
    g.connect(enter, "then", once, "reset");
    let delay = then(&mut g, (once, "completed"), "flow.delay", &[]);
    let ticks = get(&mut g, "p.int");
    let rem = g.add("int.rem");
    g.connect(ticks, "value", rem, "a");
    g.set_default(rem, "b", Literal::Int(4));
    g.connect(rem, "result", delay, "ticks");
    let count = call(&mut g, (delay, "completed"), "fx.count");
    then(
        &mut g,
        (count, "then"),
        "event.emit",
        &[("name", text("e2"))],
    );
    out.push(("fx_latent_flow".to_string(), g));

    // The world: wind and time.
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let wind = g.add("world.wind");
    let pos = get(&mut g, "p.vec3");
    g.connect(pos, "value", wind, "position");
    let alt = get(&mut g, "p.float");
    g.connect(alt, "value", wind, "altitude");
    let s = set(&mut g, (tick, "then"), "p.vec3", (wind, "velocity"));
    let time = g.add("world.time");
    let mix = call(&mut g, (s, "then"), "fx.mix");
    g.connect(time, "tick", mix, "a");
    g.connect(wind, "gust", mix, "b");
    let sum = g.add("float.add");
    g.connect(time, "seconds", sum, "a");
    g.connect(wind, "speed", sum, "b");
    set(&mut g, (mix, "then"), "p.float", (sum, "result"));
    out.push(("fx_world".to_string(), g));

    // Entities through triggers, variables and functions.
    let mut g = ScriptGraph::new(API);
    g.add_variable("last", PinType::Entity, None);
    for (kind, trigger) in [("event.trigger_enter", ""), ("event.trigger_exit", "t2")] {
        let e = g.add_with(kind, &[("trigger", text(trigger))]);
        let last = g.add_with("var.get", &[("name", text("last"))]);
        let same = g.add("entity.eq");
        g.connect(e, "other", same, "a");
        g.connect(last, "value", same, "b");
        let valid = g.add("entity.valid");
        g.connect(e, "other", valid, "entity");
        let both = g.add("bool.and");
        g.connect(valid, "result", both, "a");
        g.connect(same, "result", both, "b");
        let store = then(&mut g, (e, "then"), "var.set", &[("name", text("last"))]);
        g.connect(e, "other", store, "value");
        let branch = then(&mut g, (store, "then"), "flow.branch", &[]);
        g.connect(both, "result", branch, "condition");
        let note = call(&mut g, (branch, "true"), "fx.note");
        g.connect(e, "other", note, "e");
        let tag = call(&mut g, (branch, "false"), "probe::tag");
        g.connect(e, "other", tag, "e");
        set(&mut g, (tag, "then"), "p.entity", (tag, "result"));
    }
    out.push(("fx_entities".to_string(), g));

    // Every variable type, written from the host's values and read back out.
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let mut prev: (NodeId, String) = (tick, "then".into());
    for (i, ty) in VALUE_TYPES.iter().enumerate() {
        let name = format!("v{i}");
        g.add_variable(&name, *ty, None);
        let item = super::probe::PROPS[i].0;
        let read = g.add_with("var.get", &[("name", text(&name))]);
        let write = g.add_with("host.set", &[("item", text(item))]);
        g.connect(prev.0, &prev.1, write, "in");
        g.connect(read, "value", write, "value");
        let store = g.add_with("var.set", &[("name", text(&name))]);
        g.connect(write, "then", store, "in");
        let src = get(&mut g, item);
        g.connect(src, "value", store, "value");
        prev = (store, "then".into());
    }
    g.add_variable("widened", PinType::Float, Some(Literal::Float(0.5)));
    let store = g.add_with("var.set", &[("name", text("widened"))]);
    g.connect(prev.0, &prev.1, store, "in");
    g.connect(tick, "tick", store, "value");
    out.push(("fx_variables".to_string(), g));

    // A long straight chain of maths, so a tight budget runs out part way through a block.
    let mut g = ScriptGraph::new(API);
    let tick = g.add("event.tick");
    let mut acc = (get(&mut g, "p.float"), "value");
    for (i, kind) in [
        "float.add",
        "float.mul",
        "float.sub",
        "float.div",
        "float.max",
        "float.min",
    ]
    .iter()
    .cycle()
    .take(30)
    .enumerate()
    {
        let node = g.add(kind);
        g.connect(acc.0, acc.1, node, "a");
        g.set_default(node, "b", Literal::Float(FLOATS[i % FLOATS.len()]));
        acc = (node, "result");
    }
    let s = set(&mut g, (tick, "then"), "p.float", acc);
    call(&mut g, (s, "then"), "probe::poke");
    out.push(("fx_long_block".to_string(), g));

    // Directly called math and context functions only, writing variables: the allocation test
    // runs it.
    let mut g = ScriptGraph::new(API);
    g.add_variable("t", PinType::Transform, None);
    g.add_variable("v", PinType::Vec3, None);
    g.add_variable("x", PinType::Float, None);
    g.add_variable("n", PinType::Int, Some(Literal::Int(3)));
    let tick = g.add("event.tick");
    let turn = g.add_with("host.call", &[("item", text("probe::turn"))]);
    g.set_default(turn, "q", Literal::Vec4(UNIT_QUATS[1]));
    g.set_default(turn, "v", Literal::Vec3([1.0, 2.0, 3.0]));
    let place = g.add_with("host.call", &[("item", text("probe::place"))]);
    let old_t = g.add_with("var.get", &[("name", text("t"))]);
    g.connect(old_t, "value", place, "t");
    g.set_default(place, "p", Literal::Vec2([0.5, -0.25]));
    g.set_default(place, "w", Literal::Vec4([0.0, 0.0, 1.0, 0.0]));
    g.connect(tick, "dt", place, "s");
    let store_t = then(&mut g, (tick, "then"), "var.set", &[("name", text("t"))]);
    g.connect(place, "result", store_t, "value");
    let store_v = then(&mut g, (store_t, "then"), "var.set", &[("name", text("v"))]);
    g.connect(turn, "result", store_v, "value");
    let n = g.add_with("var.get", &[("name", text("n"))]);
    let id = g.add_with("host.call", &[("item", text("probe::id"))]);
    g.connect(n, "value", id, "x");
    g.set_default(id, "flag", Literal::Bool(false));
    let scaled = g.add_with("host.call", &[("item", text("probe::scaled"))]);
    g.set_default(scaled, "n", Literal::Int(4));
    g.connect(tick, "dt", scaled, "by");
    let weigh = g.add_with("host.call", &[("item", text("probe::weigh"))]);
    g.connect(scaled, "result", weigh, "x");
    g.set_default(weigh, "y", Literal::Int(2));
    let store_x = then(&mut g, (store_v, "then"), "var.set", &[("name", text("x"))]);
    g.connect(weigh, "result", store_x, "value");
    let store_n = then(&mut g, (store_x, "then"), "var.set", &[("name", text("n"))]);
    g.connect(id, "result", store_n, "value");
    out.push(("fx_direct_calls".to_string(), g));

    out
}

/// Every node kind the corpus uses, with host items as `host.call <item>`.
pub fn kinds_used(graphs: &[(String, ScriptGraph)]) -> BTreeMap<String, usize> {
    let mut used = BTreeMap::new();
    for (_, g) in graphs {
        for node in &g.nodes {
            *used.entry(node.kind.clone()).or_insert(0) += 1;
            if node.kind == "host.call"
                && let Some(Literal::Text(item)) = node.params.get("item")
            {
                *used.entry(format!("host.call {item}")).or_insert(0) += 1;
            }
        }
    }
    used
}
