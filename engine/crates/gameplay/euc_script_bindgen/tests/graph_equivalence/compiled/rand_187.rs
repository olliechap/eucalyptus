//! Graph `rand_187` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb535ee057ffae688`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_187`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_187", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb535ee057ffae688;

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

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(3)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: IntMax
    f.charge()?;
    let r3: i64 = i64::max(f.int(Reg(1)), f.int(Reg(1)));
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(1, r3, None)
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 10: set "p.int"
    f.charge()?;
    f.host_set(1, f.get(Reg(1))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 11.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(6)), Some(BlockId(7))]))
}

/// Block 6, from node 12.
fn b6(f: &mut F<'_>) -> Step {
    // node 13: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(4)).map_err(|e| rt::at_node(13, e))?;
    // node 12: set "p.transform"
    f.charge()?;
    f.host_set(2, f.get(Reg(4))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 14.
fn b7(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    f.set(Reg(6), Value::Float(r6));
    let r7: i64 = f.tick();
    f.set(Reg(7), Value::Int(r7));
    // node 15: IntMax
    f.charge()?;
    let r5: i64 = i64::max(f.int(Reg(1)), r7);
    f.set(Reg(5), Value::Int(r5));
    // node 14: set "p.int"
    f.charge()?;
    f.host_set(1, Value::Int(r5)).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 17.
fn b8(f: &mut F<'_>) -> Step {
    // node 18: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(18, e))?;
    // node 17: set "p.bool"
    f.charge()?;
    f.host_set(3, f.get(Reg(8))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
