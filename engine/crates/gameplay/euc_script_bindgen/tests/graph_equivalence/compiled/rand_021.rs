//! Graph `rand_021` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd9ef7f11a56a5895`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_021`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_021", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd9ef7f11a56a5895;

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
    // node 6: set "p.vec2"
    f.charge()?;
    f.host_set(0, Value::Vec2(Vec2::new(0.5, 10.0))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: FloatRound
    f.charge()?;
    let r5: i64 = rt::round_to_int(0.0);
    f.set(Reg(5), Value::Int(r5));
    // node 8: IntMax
    f.charge()?;
    let r4: i64 = i64::max(f.int(Reg(1)), r5);
    f.set(Reg(4), Value::Int(r4));
    // node 7: call "probe::bump", directly
    f.charge()?;
    let a0 = r4;
    let a1 = 0;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
    let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    // node 11: set "p.vec2"
    f.charge()?;
    f.host_set(0, Value::Vec2(Vec2::ZERO)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 12.
fn b4(f: &mut F<'_>) -> Step {
    // node 14: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(14, e))?;
    // node 15: BoolNot
    f.charge()?;
    let r8: bool = !true;
    f.set(Reg(8), Value::Bool(r8));
    // node 13: BoolAnd
    f.charge()?;
    let r6: bool = f.boolean(Reg(7)) && r8;
    f.set(Reg(6), Value::Bool(r6));
    // node 12: set "p.bool"
    f.charge()?;
    f.host_set(2, Value::Bool(r6)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 16.
fn b5(f: &mut F<'_>) -> Step {
    // node 17: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    f.end_block(BlockId(5));
    f.charge()?;
    f.delay(0, r10, Some(BlockId(6)))
}

/// Block 6, from node 18.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, f.int(Reg(3)), Some(BlockId(7)))
}

/// Block 7, from node 19.
fn b7(f: &mut F<'_>) -> Step {
    // node 19: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 20.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}
