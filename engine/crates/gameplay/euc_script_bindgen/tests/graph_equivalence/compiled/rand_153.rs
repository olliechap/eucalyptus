//! Graph `rand_153` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcf366366ce1e6bd9`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_153`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_153", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcf366366ce1e6bd9;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 5: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    // node 6: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 7: call "probe::twice"
    f.charge()?;
    f.host_call(1, &[], Some(Reg(2))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 8.
fn b4(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(3)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(0, f.int(Reg(3)), Some(BlockId(5)))
}

/// Block 5, from node 10.
fn b5(f: &mut F<'_>) -> Step {
    // node 14: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(7)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Lt
    f.charge()?;
    let r6: bool = f.float(Reg(7)) < f.float(Reg(0));
    f.set(Reg(6), Value::Bool(r6));
    // node 12: BoolXor
    f.charge()?;
    let r5: bool = r6 ^ false;
    f.set(Reg(5), Value::Bool(r5));
    // node 16: BoolXor
    f.charge()?;
    let r9: bool = false ^ r5;
    f.set(Reg(9), Value::Bool(r9));
    // node 15: BoolAnd
    f.charge()?;
    let r8: bool = r6 && r9;
    f.set(Reg(8), Value::Bool(r8));
    // node 11: BoolOr
    f.charge()?;
    let r4: bool = r5 || r8;
    f.set(Reg(4), Value::Bool(r4));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(if r4 { None } else { None })
}
