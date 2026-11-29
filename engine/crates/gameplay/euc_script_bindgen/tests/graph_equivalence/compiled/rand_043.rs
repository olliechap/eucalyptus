//! Graph `rand_043` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa53ee007cf7740fd`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_043`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_043", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa53ee007cf7740fd;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: time
    f.charge()?;
    let r2: f64 = f.game_seconds();
    f.set(Reg(2), Value::Float(r2));
    let r3: i64 = f.tick();
    f.set(Reg(3), Value::Int(r3));
    // node 4: set "p.int"
    f.charge()?;
    f.host_set(0, Value::Int(r3)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 8: FloatAbs
    f.charge()?;
    let r6: f64 = f64::abs(f.float(Reg(0)));
    f.set(Reg(6), Value::Float(r6));
    // node 7: FloatFloor
    f.charge()?;
    let r5: i64 = rt::floor_to_int(r6);
    f.set(Reg(5), Value::Int(r5));
    // node 6: call "probe::bump", directly
    f.charge()?;
    let a0 = 300;
    let a1 = r5;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "tag", e)))?;
    let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 10.
fn b6(f: &mut F<'_>) -> Step {
    // node 12: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(0, Reg(12)).map_err(|e| rt::at_node(15, e))?;
    // node 5: time
    f.charge()?;
    let r2: f64 = f.game_seconds();
    f.set(Reg(2), Value::Float(r2));
    let r3: i64 = f.tick();
    f.set(Reg(3), Value::Int(r3));
    // node 14: IntDiv
    f.charge()?;
    let r11: i64 = rt::int_div(f.int(Reg(12)), r3);
    f.set(Reg(11), Value::Int(r11));
    // node 17: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    f.set(Reg(14), Value::Float(r14));
    let r15: i64 = f.tick();
    f.set(Reg(15), Value::Int(r15));
    // node 16: FloatFloor
    f.charge()?;
    let r13: i64 = rt::floor_to_int(r14);
    f.set(Reg(13), Value::Int(r13));
    // node 13: IntDiv
    f.charge()?;
    let r10: i64 = rt::int_div(r11, r13);
    f.set(Reg(10), Value::Int(r10));
    // node 11: IntDiv
    f.charge()?;
    let r7: i64 = rt::int_div(r9, r10);
    f.set(Reg(7), Value::Int(r7));
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, r7, None)
}
