//! Graph `fx_latent_flow` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x58b2c2c5bdb7e962`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_latent_flow`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_latent_flow", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x58b2c2c5bdb7e962;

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

/// Block 0, from node 2.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 2.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 2.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 2.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 6.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(6)))
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(6)))
}

/// Block 6, from node 8.
fn b6(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(9, e))?;
    // node 10: IntRem
    f.charge()?;
    let r4: i64 = rt::int_rem(f.int(Reg(3)), 4);
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(2, r4, Some(BlockId(7)))
}

/// Block 7, from node 11.
fn b7(f: &mut F<'_>) -> Step {
    // node 11: call "fx.count"
    f.charge()?;
    f.host_call(1, &[], Some(Reg(5))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 12.
fn b8(f: &mut F<'_>) -> Step {
    // node 12: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
