//! Runs one graph on the interpreter and on its compiled code side by side, with the same
//! seeded host values, events and variable writes, and compares everything after every tick.
//!
//! With [`WriteBack::All`] that is the whole state. With [`WriteBack::Live`] (what a shipped
//! build runs, SCRIPT-25) it is everything observable: every host call with its arguments,
//! event, fault and message, module status and op count, every variable and node slot, and
//! every register except the ones the compiled code keeps only in locals
//! (`RustEmit::local_registers`), which no block reads through the frame.

use std::collections::BTreeSet;

use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};
use euc_script::{
    FaultPolicy, GraphBackend, GraphProgram, GraphState, HostBindings, ScriptEvent, ScriptHost,
    ScriptModuleId, ScriptSettings, TickEnv, TickReport, Value, WriteBack,
};
use euc_weather::{WindField, WindProfile};

use super::corpus::{Rng, FLOATS, INTS, UNIT_QUATS};
use super::probe::{bindings, entity, Entry, Probe, PROPS};

/// One run's setup.
#[derive(Clone, Copy, Debug)]
pub struct Setup {
    pub seed: u64,
    pub ticks: u64,
    pub policy: FaultPolicy,
    pub max_ops: u64,
    pub wind: bool,
    /// What the compiled side writes back.
    pub write_back: WriteBack,
    /// The compiled side loads the graph from its code alone (`load_compiled`), with no
    /// program, until the reload half way gives it the program.
    pub from_code: bool,
}

/// The value's type and bits, so NaNs and signed zeros compare exactly.
pub fn bits(v: &Value) -> (u8, [u64; 10]) {
    let mut out = [0u64; 10];
    let mut f = |xs: &[f32]| {
        for (o, x) in out.iter_mut().zip(xs) {
            *o = u64::from(x.to_bits());
        }
    };
    let tag = match v {
        Value::Bool(b) => {
            f(&[]);
            out[0] = u64::from(*b);
            0
        }
        Value::Int(i) => {
            out[0] = *i as u64;
            1
        }
        Value::Float(x) => {
            out[0] = x.to_bits();
            2
        }
        Value::Vec3(v) => {
            f(&[v.x, v.y, v.z]);
            3
        }
        Value::Entity(e) => {
            out[0] = e.map_or(0, |e| e.to_bits());
            4
        }
        Value::Vec2(v) => {
            f(&[v.x, v.y]);
            5
        }
        Value::Vec4(v) => {
            f(&v.to_array());
            6
        }
        Value::Quat(q) => {
            f(&[q.x, q.y, q.z, q.w]);
            7
        }
        Value::Transform(t) => {
            f(&[
                t.translation.x,
                t.translation.y,
                t.translation.z,
                t.rotation.x,
                t.rotation.y,
                t.rotation.z,
                t.rotation.w,
                t.scale.x,
                t.scale.y,
                t.scale.z,
            ]);
            8
        }
    };
    (tag, out)
}

fn same(a: &[Value], b: &[Value]) -> Option<usize> {
    if a.len() != b.len() {
        return Some(a.len().min(b.len()));
    }
    a.iter().zip(b).position(|(x, y)| bits(x) != bits(y))
}

/// The first differing entry at or after `from`.
fn same_log(a: &[Entry], b: &[Entry], from: usize) -> Option<usize> {
    let n = a.len().min(b.len());
    (from..n)
        .find(|&i| a[i].what != b[i].what || same(&a[i].values, &b[i].values).is_some())
        .or((a.len() != b.len()).then_some(n))
}

/// A host value of `ty` from the driver's stream.
fn host_value(rng: &mut Rng, index: usize) -> Value {
    let part = |rng: &mut Rng| *rng.pick(FLOATS) as f32;
    match PROPS[index].1 {
        euc_script::PinType::Bool => Value::Bool(rng.chance(50)),
        euc_script::PinType::Int => Value::Int(*rng.pick(INTS)),
        euc_script::PinType::Float => Value::Float(*rng.pick(FLOATS)),
        euc_script::PinType::Vec2 => Value::Vec2(Vec2::new(part(rng), part(rng))),
        euc_script::PinType::Vec3 => Value::Vec3(Vec3::new(part(rng), part(rng), part(rng))),
        euc_script::PinType::Vec4 => {
            Value::Vec4(Vec4::new(part(rng), part(rng), part(rng), part(rng)))
        }
        euc_script::PinType::Quat => {
            let [x, y, z, w] = *rng.pick(UNIT_QUATS);
            Value::Quat(Quat { x, y, z, w })
        }
        euc_script::PinType::Transform => {
            let [x, y, z, w] = *rng.pick(UNIT_QUATS);
            Value::Transform(Transform {
                translation: Vec3::new(part(rng), part(rng), part(rng)),
                rotation: Quat { x, y, z, w },
                scale: Vec3::new(1.0, part(rng), 2.0),
            })
        }
        _ => Value::Entity(rng.chance(70).then(|| entity(rng.below(4) as u32))),
    }
}

/// Both sides of one run.
struct Side {
    host: ScriptHost,
    bindings: HostBindings<Probe>,
    probe: Probe,
    id: ScriptModuleId,
}

/// Where the run is, for a failure message.
struct At<'a> {
    name: &'a str,
    setup: Setup,
    tick: u64,
    program: &'a GraphProgram,
    /// Registers left out of the comparison: the compiled code's locals under `Live`.
    unobserved: &'a BTreeSet<usize>,
}

impl At<'_> {
    fn fail(&self, what: String) -> String {
        format!(
            "graph {} seed {} ({:?}, budget {}, wind {}, write-back {:?}, from code {}) tick {}: \
             {what}",
            self.name,
            self.setup.seed,
            self.setup.policy,
            self.setup.max_ops,
            self.setup.wind,
            self.setup.write_back,
            self.setup.from_code,
            self.tick
        )
    }

    /// The node behind register `reg`, through the debugger's pin table.
    fn register_node(&self, reg: usize) -> String {
        match self
            .program
            .pin_registers
            .iter()
            .find(|p| p.reg.0 as usize == reg)
        {
            Some(p) => format!(
                "first diverging node {} pin {} (register {reg})",
                p.node.0, p.pin
            ),
            None => format!("register {reg}, a temporary of no pin"),
        }
    }

    /// The nodes that use host item `name`.
    fn item_nodes(&self, name: &str) -> String {
        let Some(item) = self.program.host_items.iter().position(|n| n == name) else {
            return format!("host item {name}");
        };
        let mut nodes = Vec::new();
        for (b, block) in self.program.blocks.iter().enumerate() {
            for (o, op) in block.ops.iter().enumerate() {
                let uses = match op {
                    euc_script::ir::IrOp::HostCall { item: i, .. }
                    | euc_script::ir::IrOp::HostSet { item: i, .. }
                    | euc_script::ir::IrOp::HostGet { item: i, .. } => *i as usize == item,
                    _ => false,
                };
                if uses
                    && let Some(n) = self.program.node_at(euc_script::ir::IrLoc {
                        block: euc_script::ir::BlockId(b as u32),
                        op: o as u32,
                    })
                {
                    nodes.push(n.0.to_string());
                }
            }
        }
        format!(
            "host item {name}, first diverging node one of [{}]",
            nodes.join(", ")
        )
    }
}

fn compare_reports(at: &At, a: &TickReport, b: &TickReport) -> Result<(), String> {
    let faults = |r: &TickReport| r.faults.iter().map(|(_, m)| m.clone()).collect::<Vec<_>>();
    if faults(a) != faults(b) {
        return Err(at.fail(format!(
            "faults differ: interpreter {:?}, compiled {:?}",
            faults(a),
            faults(b)
        )));
    }
    if a.events_dispatched != b.events_dispatched || a.paused != b.paused {
        return Err(at.fail(format!(
            "tick reports differ: interpreter {} events, compiled {}",
            a.events_dispatched, b.events_dispatched
        )));
    }
    if a.breakpoint.as_ref().map(|h| (h.node, h.tick))
        != b.breakpoint.as_ref().map(|h| (h.node, h.tick))
    {
        return Err(at.fail("breakpoint hits differ".to_string()));
    }
    Ok(())
}

fn compare_states(at: &At, a: &GraphState, b: &GraphState) -> Result<(), String> {
    // Registers are not public; the debugger's view of them is.
    if let Some(i) = same(a.variables(), b.variables()) {
        let name = at
            .program
            .state_layout
            .variables
            .get(i)
            .map_or("?", |v| v.name.as_str());
        return Err(at.fail(format!(
            "variable {name} differs: interpreter {:?}, compiled {:?}",
            a.variables().get(i),
            b.variables().get(i)
        )));
    }
    if a.slots() != b.slots() || a.begun() != b.begun() {
        return Err(at.fail(format!(
            "node state differs: interpreter {:?}, compiled {:?}",
            a.slots(),
            b.slots()
        )));
    }
    if a.registers().len() != b.registers().len() {
        return Err(at.fail("register files differ in size".to_string()));
    }
    let differs = a
        .registers()
        .iter()
        .zip(b.registers())
        .enumerate()
        .position(|(i, (x, y))| !at.unobserved.contains(&i) && bits(x) != bits(y));
    if let Some(i) = differs {
        return Err(at.fail(format!(
            "{}: interpreter {:?}, compiled {:?}",
            at.register_node(i),
            a.registers().get(i),
            b.registers().get(i)
        )));
    }
    Ok(())
}

fn compare_probes(at: &At, a: &Probe, b: &Probe, from: usize) -> Result<(), String> {
    if let Some(i) = same_log(&a.log.0, &b.log.0, from) {
        let what = a
            .log
            .0
            .get(i)
            .or(b.log.0.get(i))
            .map_or("?", |e| e.what.as_str());
        return Err(at.fail(format!(
            "host call {i} differs ({}): interpreter {:?}, compiled {:?}",
            at.item_nodes(what),
            a.log.0.get(i),
            b.log.0.get(i)
        )));
    }
    if let Some(i) = same(&a.props, &b.props) {
        return Err(at.fail(format!("host property {} differs", PROPS[i].0)));
    }
    if a.counter != b.counter {
        return Err(at.fail("host counter differs".to_string()));
    }
    Ok(())
}

fn compare_hosts(at: &At, a: &Side, b: &Side) -> Result<(), String> {
    let (sa, sb) = (a.host.stats(a.id), b.host.stats(b.id));
    if (
        sa.ticks,
        sa.ops_last_tick,
        sa.ops_total,
        sa.host_calls,
        sa.faults,
        &sa.last_fault,
    ) != (
        sb.ticks,
        sb.ops_last_tick,
        sb.ops_total,
        sb.host_calls,
        sb.faults,
        &sb.last_fault,
    ) {
        return Err(at.fail(format!(
            "counters differ: interpreter {} ops {} calls, compiled {} ops {} calls",
            sa.ops_total, sa.host_calls, sb.ops_total, sb.host_calls
        )));
    }
    let info = |s: &Side| {
        s.host
            .modules()
            .find(|m| m.id == s.id)
            .map(|m| (m.status.clone(), m.version))
    };
    if info(a) != info(b) {
        return Err(at.fail(format!(
            "module status differs: interpreter {:?}, compiled {:?}",
            info(a),
            info(b)
        )));
    }
    Ok(())
}

/// The wind both sides sample.
fn wind() -> WindField {
    WindField::new(WindProfile {
        gust_strength: 0.5,
        turbulence_strength: 0.25,
        seed: 7,
        ..WindProfile::default()
    })
    .unwrap()
}

/// Runs `program` on both back ends; `Err` names the graph, the seed, the tick and the first
/// diverging node. `add_compiled` adds the compiled graphs to a set of bindings, and `locals` is
/// what the compiled code keeps only in locals (`RustEmit::local_registers`). Returns the
/// interpreter's final state and probe, for hashing.
pub fn run_both(
    name: &str,
    program: &GraphProgram,
    setup: Setup,
    add_compiled: fn(&mut HostBindings<Probe>),
    locals: &[euc_script::ir::Reg],
) -> Result<(GraphState, Probe), String> {
    let unobserved: BTreeSet<usize> = match setup.write_back {
        WriteBack::All => BTreeSet::new(),
        WriteBack::Live => locals.iter().map(|r| r.0 as usize).collect(),
    };
    let settings = ScriptSettings {
        fault_policy: setup.policy,
        max_ops_per_tick: setup.max_ops,
        interpret_in_pie: true,
        ..ScriptSettings::default()
    };
    let side = |compiled: bool| {
        let mut host = ScriptHost::with_settings(settings.clone());
        // In Play the setting asks for the interpreter; outside it, for compiled code.
        host.set_in_play(!compiled);
        let mut bindings = bindings();
        let id = if compiled {
            add_compiled(&mut bindings);
            host.set_write_back(setup.write_back);
            if setup.from_code {
                let code = *bindings
                    .compiled_graphs()
                    .iter()
                    .find(|c| c.name() == name)
                    .unwrap_or_else(|| panic!("no compiled code named {name}"));
                host.load_compiled(&code).unwrap()
            } else {
                host.load_graph(program).unwrap()
            }
        } else {
            host.load_graph(program).unwrap()
        };
        Side {
            host,
            bindings,
            probe: Probe::default(),
            id,
        }
    };
    let (mut a, mut b) = (side(false), side(true));
    let field = wind();
    let mut rng = Rng::new(setup.seed.wrapping_mul(7919).wrapping_add(17));
    let mut logged = 0;
    for tick in 0..setup.ticks {
        let at = At {
            name,
            setup,
            tick,
            program,
            unobserved: &unobserved,
        };
        // The same host changes on both sides.
        for index in 0..PROPS.len() {
            if rng.chance(40) {
                let v = host_value(&mut rng, index);
                a.probe.props[index] = v;
                b.probe.props[index] = v;
            }
        }
        for _ in 0..rng.below(3) {
            let event = match rng.below(4) {
                0 => ScriptEvent::TriggerEnter {
                    trigger: rng.pick(&["t1", "t2", "x"]).to_string(),
                    other: rng.chance(80).then(|| entity(rng.below(4) as u32)),
                },
                1 => ScriptEvent::TriggerExit {
                    trigger: rng.pick(&["t1", "t2"]).to_string(),
                    other: rng.chance(80).then(|| entity(rng.below(4) as u32)),
                },
                _ => ScriptEvent::Custom(rng.pick(&["e0", "e1", "e2"]).to_string()),
            };
            a.host.raise(event.clone());
            b.host.raise(event);
        }
        let vars = &program.state_layout.variables;
        if !vars.is_empty() && rng.chance(20) {
            let var = &vars[rng.below(vars.len())];
            let index = PROPS.iter().position(|(_, ty)| *ty == var.ty).unwrap();
            let v = host_value(&mut rng, index);
            let ra = a.host.set_variable(a.id, &var.name, v);
            let rb = b.host.set_variable(b.id, &var.name, v);
            assert_eq!(ra.is_ok(), rb.is_ok());
        }
        // Half way, both reload the same program: the compiled side finds its code again, and a
        // later fault can roll back to the last good copy.
        if tick == setup.ticks / 2 {
            let ra = a.host.reload_graph(a.id, program).map(|r| r.kept);
            let rb = b.host.reload_graph(b.id, program).map(|r| r.kept);
            assert_eq!(ra.ok(), rb.ok(), "{}", at.fail("reloads differ".into()));
        }
        let env = TickEnv {
            wind: setup.wind.then_some(&field),
            ..TickEnv::fixed(tick, 1.0 / 30.0)
        };
        let ra = a.host.tick(&mut a.probe, &mut a.bindings, &env);
        let rb = b.host.tick(&mut b.probe, &mut b.bindings, &env);
        // Whenever the compiled side's module ran a whole tick, it ran its code. (A rollback
        // during a tick swaps the program, and the code is looked up again next tick.)
        let running = b
            .host
            .modules()
            .any(|m| m.id == b.id && matches!(m.status, euc_script::ModuleStatus::Running));
        if tick == 0 || (running && rb.faults.is_empty()) {
            let backends = (a.host.module_backend(a.id), b.host.module_backend(b.id));
            if backends
                != (
                    Some(GraphBackend::Interpreter),
                    Some(GraphBackend::Compiled),
                )
            {
                return Err(at.fail(format!(
                    "back ends are {backends:?}: is the compiled code stale? Run the freshness \
                     test with EUC_BLESS=1"
                )));
            }
        }
        compare_reports(&at, &ra, &rb)?;
        compare_probes(&at, &a.probe, &b.probe, logged)?;
        logged = a.probe.log.0.len();
        compare_states(
            &at,
            a.host.graph_state(a.id).unwrap(),
            b.host.graph_state(b.id).unwrap(),
        )?;
        compare_hosts(&at, &a, &b)?;
    }
    Ok((a.host.graph_state(a.id).unwrap().clone(), a.probe))
}
