//! Graph `rand_161` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x715718ad8871d60a`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_161`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_161", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x715718ad8871d60a;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 7: set "p.entity"
    f.charge()?;
    f.host_set(1, Value::Entity(None)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), Some(BlockId(5))]))
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    // node 9: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 10.
fn b5(f: &mut F<'_>) -> Step {
    // node 12: time
    f.charge()?;
    let r2: f64 = f.game_seconds();
    f.set(Reg(2), Value::Float(r2));
    let r3: i64 = f.tick();
    f.set(Reg(3), Value::Int(r3));
    // node 15: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(6)).map_err(|e| rt::at_node(15, e))?;
    // node 14: BoolAnd
    f.charge()?;
    let r5: bool = f.boolean(Reg(6)) && false;
    f.set(Reg(5), Value::Bool(r5));
    // node 13: BoolNot
    f.charge()?;
    let r4: bool = !r5;
    f.set(Reg(4), Value::Bool(r4));
    // node 11: call "probe::id", directly
    f.charge()?;
    let a0 = r3;
    let a1 = r4;
    f.direct_call();
    let r1: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(1), Value::Int(r1));
    f.end_block(BlockId(5));
    f.charge()?;
    f.delay(0, r1, None)
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    // node 16: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 17.
fn b7(f: &mut F<'_>) -> Step {
    // node 17: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
