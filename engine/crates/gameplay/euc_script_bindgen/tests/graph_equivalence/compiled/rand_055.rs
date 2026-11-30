//! Graph `rand_055` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x731d3c77fe86cdac`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_055`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_055", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x731d3c77fe86cdac;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::new(-1.0, 0.5, 2.0)),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(-1))
        .host_items(&["fx.fail", "p.bool", "probe::twice"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(0)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(1)), &[])
        .block(5)
        .block(6)
        .block(12)
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(1))], Some(Reg(2))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: BreakVec3
    f.charge()?;
    let r5: f64 = f64::from(Vec3::new(-1.0, 0.5, 2.0).x);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: f64 = f64::from(Vec3::new(-1.0, 0.5, 2.0).y);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: f64 = f64::from(Vec3::new(-1.0, 0.5, 2.0).z);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 11: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Int to Float
    f.charge()?;
    let r13: f64 = f.float(Reg(9));
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 10: FloatMax
    f.charge()?;
    let r8: f64 = rt::float_max(0.0, r13);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 8: Eq
    f.charge()?;
    let r4: bool = r6 == r8;
    if ALL {
        f.set(Reg(4), Value::Bool(r4));
    }
    // node 7: BoolXor
    f.charge()?;
    let r3: bool = r4 ^ r4;
    if ALL {
        f.set(Reg(3), Value::Bool(r3));
    }
    // node 6: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: call "probe::twice"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(10))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
