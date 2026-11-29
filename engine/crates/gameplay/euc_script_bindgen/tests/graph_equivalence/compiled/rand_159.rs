//! Graph `rand_159` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2a85a3ebe81c7bd1`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_159`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_159", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2a85a3ebe81c7bd1;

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
        10 => b10(f),
        11 => b11(f),
        12 => b12(f),
        13 => b13(f),
        14 => b14(f),
        15 => b15(f),
        16 => b16(f),
        17 => b17(f),
        18 => b18(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), None]))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(3)), Some(BlockId(5))]))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(4))]))
}

/// Block 4, from node 8.
fn b4(f: &mut F<'_>) -> Step {
    // node 8: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    // node 9: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 10.
fn b6(f: &mut F<'_>) -> Step {
    // node 10: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 11.
fn b7(f: &mut F<'_>) -> Step {
    // node 11: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 12.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(13)))
}

/// Block 9, from node 12.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(13)))
}

/// Block 10, from node 13.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(17)))
}

/// Block 11, from node 13.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(17)))
}

/// Block 12, from node 13.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(17)))
}

/// Block 13, from node 13.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(17)))
}

/// Block 14, from node 14.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(2, GateAction::Enter, Some(BlockId(18)))
}

/// Block 15, from node 14.
fn b15(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.gate(2, GateAction::Open, Some(BlockId(18)))
}

/// Block 16, from node 14.
fn b16(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    f.gate(2, GateAction::Close, Some(BlockId(18)))
}

/// Block 17, from node 14.
fn b17(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(17));
    f.charge()?;
    f.gate(2, GateAction::Toggle, Some(BlockId(18)))
}

/// Block 18, from node 15.
fn b18(f: &mut F<'_>) -> Step {
    // node 16: call "probe::ratio", directly
    f.charge()?;
    let a0 = 1;
    let a1 = f.int(Reg(3));
    f.direct_call();
    let r4: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(16, rt::failed("probe::ratio", e)))?;
    f.set(Reg(4), Value::Float(r4));
    // node 15: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r4)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
