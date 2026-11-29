//! Graph `rand_065` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1a5dd9d93036a848`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_065`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_065", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1a5dd9d93036a848;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        6 => b6(f),
        7 => b7(f),
        8 => b8(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3))]))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 2, from node 4.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, None)
}

/// Block 3, from node 5.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: time
    f.charge()?;
    let r5: f64 = f.game_seconds();
    f.set(Reg(5), Value::Float(r5));
    let r6: i64 = f.tick();
    f.set(Reg(6), Value::Int(r6));
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 8: FloatMin
    f.charge()?;
    let r4: f64 = rt::float_min(r5, f.float(Reg(7)));
    f.set(Reg(4), Value::Float(r4));
    // node 7: FloatMax
    f.charge()?;
    let r3: f64 = rt::float_max(r4, 1.0);
    f.set(Reg(3), Value::Float(r3));
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 14: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 12: IntAdd
    f.charge()?;
    let r9: i64 = i64::wrapping_add(f.int(Reg(10)), f.int(Reg(11)));
    f.set(Reg(9), Value::Int(r9));
    // node 15: IntSub
    f.charge()?;
    let r12: i64 = i64::wrapping_sub(r6, r9);
    f.set(Reg(12), Value::Int(r12));
    // node 11: IntMax
    f.charge()?;
    let r8: i64 = i64::max(r9, r12);
    f.set(Reg(8), Value::Int(r8));
    // node 6: Int to Float
    f.charge()?;
    let r15: f64 = rt::widen(r8);
    f.set(Reg(15), Value::Float(r15));
    // node 6: Ne
    f.charge()?;
    let r2: bool = r3 != r15;
    f.set(Reg(2), Value::Bool(r2));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if r2 { None } else { None })
}

/// Block 4, from node 16.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(8)))
}

/// Block 5, from node 16.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(8)))
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(8)))
}

/// Block 7, from node 16.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(8)))
}

/// Block 8, from node 17.
fn b8(f: &mut F<'_>) -> Step {
    // node 17: call "probe::twice"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(13))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
