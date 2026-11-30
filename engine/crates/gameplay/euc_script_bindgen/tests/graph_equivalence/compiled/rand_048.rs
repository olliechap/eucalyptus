//! Graph `rand_048` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2ed174beb64a6d34`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_048`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_048", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2ed174beb64a6d34;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(-5),
            Value::Int(0),
            Value::Int(5000000000),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v1", PinType::Int, Value::Int(5))
        .host_items(&["fx.mix", "p.float"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: i64 = f.tick();
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 8: IntDiv
    f.charge()?;
    let r6: i64 = rt::int_div(0, r8);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 7: IntMax
    f.charge()?;
    let r5: i64 = i64::max(-5, r6);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 6: IntMul
    f.charge()?;
    let r4: i64 = i64::wrapping_mul(r5, 5000000000);
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 10: FloatMin
    f.charge()?;
    let r9: f64 = rt::float_min(f.float(Reg(0)), f.float(Reg(10)));
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 5: call "fx.mix"
    f.charge()?;
    f.host_call(0, &[Value::Int(r4), Value::Float(r9)], Some(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}
