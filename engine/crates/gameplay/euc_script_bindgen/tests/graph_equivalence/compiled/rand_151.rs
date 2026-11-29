//! Graph `rand_151` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x60190ea9761ca78a`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_151`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_151", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x60190ea9761ca78a;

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
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 4.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 4.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 5.
fn b4(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(9, e))?;
    // node 10: time
    f.charge()?;
    let r4: f64 = f.game_seconds();
    f.set(Reg(4), Value::Float(r4));
    let r5: i64 = f.tick();
    f.set(Reg(5), Value::Int(r5));
    // node 8: call "probe::scaled", directly
    f.charge()?;
    let a0 = f.int(Reg(3));
    let a1 = r4;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r2: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(2), Value::Float(r2));
    // node 7: FloatFloor
    f.charge()?;
    let r1: i64 = rt::floor_to_int(r2);
    f.set(Reg(1), Value::Int(r1));
    // node 11: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    f.set(Reg(6), Value::Float(r6));
    let r7: i64 = f.tick();
    f.set(Reg(7), Value::Int(r7));
    // node 6: IntDiv
    f.charge()?;
    let r0: i64 = rt::int_div(r1, r7);
    f.set(Reg(0), Value::Int(r0));
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(1, r0, Some(BlockId(5)))
}

/// Block 5, from node 12.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 6, from node 13.
fn b6(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(9, e))?;
    // node 13: Int to Float
    f.charge()?;
    let r9: f64 = f.float(Reg(3));
    f.set(Reg(9), Value::Float(r9));
    // node 13: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Float(r9)).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    let r8: f64 = r9;
    f.set(Reg(8), Value::Float(r8));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 14.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(9)))
}

/// Block 8, from node 14.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(9)))
}

/// Block 9, from node 15.
fn b9(f: &mut F<'_>) -> Step {
    // node 15: set "p.vec2"
    f.charge()?;
    f.host_set(2, Value::Vec2(Vec2::new(-3.25, 0.125))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
