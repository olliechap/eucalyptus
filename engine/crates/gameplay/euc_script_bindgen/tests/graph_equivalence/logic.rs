//! SCRIPT-27: op-bound graphs: loops and long blocks of core maths over graph variables, with
//! no host call and no event but the tick, so a tick's cost is the graph's own ops. The bench
//! times them beside the corpus (whose ticks are mostly host work both back ends share), and
//! they run on both back ends like the corpus, with budgets that run out inside a charge group.
//! Their code is checked in under `graph_equivalence/logic/`. Generic test graphs only.

use euc_script::{Literal, NodeId, PinType, ScriptGraph};

use super::probe::API;

/// How many times each loop runs per tick.
pub const LOOPS: i64 = 64;

/// Every logic graph by name.
pub fn graphs() -> Vec<(String, ScriptGraph)> {
    vec![
        ("logic_float_loop".to_string(), float_loop()),
        ("logic_vector_loop".to_string(), vector_loop()),
        ("logic_int_branches".to_string(), int_branches()),
        ("logic_long_block".to_string(), long_block()),
    ]
}

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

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

fn var(g: &mut ScriptGraph, name: &str) -> NodeId {
    g.add_with("var.get", &[("name", text(name))])
}

fn set_var(g: &mut ScriptGraph, from: (NodeId, &str), name: &str) -> NodeId {
    then(g, from, "var.set", &[("name", text(name))])
}

/// A pure node of `kind` over `a` and `b`: an output, or a literal default.
fn op2(g: &mut ScriptGraph, kind: &str, a: Pin, b: Pin) -> NodeId {
    let node = g.add(kind);
    a.wire(g, node, "a");
    b.wire(g, node, "b");
    node
}

/// An input: another node's output, or a literal.
#[derive(Clone)]
enum Pin {
    Out(NodeId, &'static str),
    Lit(Literal),
}

impl Pin {
    fn wire(self, g: &mut ScriptGraph, node: NodeId, pin: &str) {
        match self {
            Pin::Out(from, out) => g.connect(from, out, node, pin),
            Pin::Lit(value) => g.set_default(node, pin, value),
        }
    }
}

fn out(node: NodeId, pin: &'static str) -> Pin {
    Pin::Out(node, pin)
}

fn float(v: f64) -> Pin {
    Pin::Lit(Literal::Float(v))
}

fn int(v: i64) -> Pin {
    Pin::Lit(Literal::Int(v))
}

/// The tick's loop: `i` counts up from 0, `body` runs after it, and the loop goes round while
/// `i < LOOPS`, then `i` goes back to 0. Returns the store of `i` (its `value` is the count) and
/// the node `body` ended at.
fn counted(
    g: &mut ScriptGraph,
    body: impl FnOnce(&mut ScriptGraph, NodeId) -> (NodeId, &'static str),
) -> NodeId {
    g.add_variable("i", PinType::Int, Some(Literal::Int(0)));
    let tick = g.add("event.tick");
    let get_i = var(g, "i");
    let next = op2(g, "int.add", out(get_i, "value"), int(1));
    let store = set_var(g, (tick, "then"), "i");
    g.connect(next, "result", store, "value");
    let end = body(g, store);
    let more = op2(g, "cmp.lt", out(store, "value"), float(LOOPS as f64));
    let branch = then(g, end, "flow.branch", &[]);
    g.connect(more, "result", branch, "condition");
    g.connect(branch, "true", store, "in");
    let reset = set_var(g, (branch, "false"), "i");
    g.set_default(reset, "value", Literal::Int(0));
    store
}

/// A float accumulator through lerp, scale, offset and clamp each time round.
fn float_loop() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    g.add_variable("acc", PinType::Float, Some(Literal::Float(0.0)));
    counted(&mut g, |g, store_i| {
        let acc = var(g, "acc");
        let half = op2(g, "float.mul", out(store_i, "value"), float(0.5));
        let lerp = g.add("float.lerp");
        g.connect(acc, "value", lerp, "a");
        g.connect(half, "result", lerp, "b");
        g.set_default(lerp, "t", Literal::Float(0.25));
        let grow = op2(g, "float.mul", out(lerp, "result"), float(1.01));
        let less = op2(g, "float.sub", out(grow, "result"), float(0.3));
        let clamp = g.add("float.clamp");
        g.connect(less, "result", clamp, "value");
        g.set_default(clamp, "min", Literal::Float(-100.0));
        g.set_default(clamp, "max", Literal::Float(100.0));
        let store = set_var(g, (store_i, "then"), "acc");
        g.connect(clamp, "result", store, "value");
        (store, "then")
    });
    g
}

/// A vector turned, damped and pushed each time round, through make and break.
fn vector_loop() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    g.add_variable("v", PinType::Vec3, Some(Literal::Vec3([1.0, 2.0, 3.0])));
    counted(&mut g, |g, store_i| {
        let v = var(g, "v");
        let parts = g.add("vec3.break");
        g.connect(v, "value", parts, "vector");
        let x = op2(g, "float.add", out(parts, "y"), float(0.125));
        let y = op2(g, "float.sub", out(parts, "z"), out(parts, "x"));
        let z = op2(g, "float.mul", out(parts, "x"), float(0.5));
        let turned = g.add("vec3.make");
        g.connect(x, "result", turned, "x");
        g.connect(y, "result", turned, "y");
        g.connect(z, "result", turned, "z");
        let damped = g.add("vec3.scale");
        g.connect(turned, "vector", damped, "vector");
        g.set_default(damped, "scale", Literal::Float(0.95));
        let length = g.add("vec3.length");
        g.connect(v, "value", length, "vector");
        let push = g.add("vec3.make");
        g.connect(length, "result", push, "x");
        g.set_default(push, "y", Literal::Float(0.01));
        g.set_default(push, "z", Literal::Float(-0.02));
        let sum = op2(g, "vec3.add", out(damped, "result"), out(push, "vector"));
        let store = set_var(g, (store_i, "then"), "v");
        g.connect(sum, "result", store, "value");
        (store, "then")
    });
    g
}

/// A seeded integer stream with a branch on each value, counting the ones that take it.
fn int_branches() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    g.add_variable("n", PinType::Int, Some(Literal::Int(1)));
    g.add_variable("hits", PinType::Int, Some(Literal::Int(0)));
    counted(&mut g, |g, store_i| {
        let n = var(g, "n");
        let mul = op2(g, "int.mul", out(n, "value"), int(1_103_515_245));
        let add = op2(g, "int.add", out(mul, "result"), int(12_345));
        let rem = op2(g, "int.rem", out(add, "result"), int(2_147_483_648));
        let store_n = set_var(g, (store_i, "then"), "n");
        g.connect(rem, "result", store_n, "value");
        let third = op2(g, "int.rem", out(store_n, "value"), int(3));
        let hit = op2(g, "cmp.eq", out(third, "result"), float(0.0));
        let branch = then(g, (store_n, "then"), "flow.branch", &[]);
        g.connect(hit, "result", branch, "condition");
        let hits = var(g, "hits");
        let more = op2(g, "int.add", out(hits, "value"), int(1));
        let store_hits = set_var(g, (branch, "true"), "hits");
        g.connect(more, "result", store_hits, "value");
        // Both ways join at a sequence, which ends the body.
        let join = g.add_with("flow.sequence", &[("outputs", Literal::Int(2))]);
        g.connect(store_hits, "then", join, "in");
        g.connect(branch, "false", join, "in");
        (join, "then_0")
    });
    g
}

/// One block of 48 float ops on a variable and the tick's `dt`, stored once.
fn long_block() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    g.add_variable("x", PinType::Float, Some(Literal::Float(1.0)));
    let tick = g.add("event.tick");
    let x = var(&mut g, "x");
    let mut value = out(x, "value");
    for step in 0..48 {
        let (kind, other) = match step % 6 {
            0 => ("float.add", out(tick, "dt")),
            1 => ("float.mul", float(0.999)),
            2 => ("float.max", float(-50.0)),
            3 => ("float.sub", float(0.0625)),
            4 => ("float.min", float(50.0)),
            _ => ("float.div", float(1.0005)),
        };
        let node = op2(&mut g, kind, value, other);
        value = out(node, "result");
    }
    let store = set_var(&mut g, (tick, "then"), "x");
    value.wire(&mut g, store, "value");
    g
}
