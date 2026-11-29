//! Graph `rand_090` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4e2b56c24f493926`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_090`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_090", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4e2b56c24f493926;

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
        9 => b9(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, 0, None)
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(4)))
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(4)))
}

/// Block 3, from node 5.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(4)))
}

/// Block 4, from node 5.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(8, e))?;
    // node 7: Break Vec2
    f.charge()?;
    let r3: f64 = f64::from(f.vec2(Reg(5)).x);
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = f64::from(f.vec2(Reg(5)).y);
    f.set(Reg(4), Value::Float(r4));
    // node 6: call "fx.mix"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(1)), Value::Float(r4)], Some(Reg(2))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 9.
fn b6(f: &mut F<'_>) -> Step {
    // node 10: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: set "p.int"
    f.charge()?;
    f.host_set(2, f.get(Reg(6))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 11.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(9)))
}

/// Block 8, from node 11.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(9)))
}

/// Block 9, from node 12.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}
