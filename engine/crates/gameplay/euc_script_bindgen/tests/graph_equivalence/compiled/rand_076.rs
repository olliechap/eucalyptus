//! Graph `rand_076` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x98ae204954d1af55`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_076`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_076", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x98ae204954d1af55;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: time
    f.charge()?;
    let r3: f64 = f.game_seconds();
    f.set(Reg(3), Value::Float(r3));
    let r4: i64 = f.tick();
    f.set(Reg(4), Value::Int(r4));
    // node 6: FloatFloor
    f.charge()?;
    let r2: i64 = rt::floor_to_int(r3);
    f.set(Reg(2), Value::Int(r2));
    // node 9: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    f.set(Reg(6), Value::Float(r6));
    let r7: i64 = f.tick();
    f.set(Reg(7), Value::Int(r7));
    // node 10: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 8: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(r7, f.int(Reg(8)));
    f.set(Reg(5), Value::Int(r5));
    // node 5: call "probe::ratio", directly
    f.charge()?;
    let a0 = r2;
    let a1 = r5;
    f.direct_call();
    let r1: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(5, rt::failed("probe::ratio", e)))?;
    f.set(Reg(1), Value::Float(r1));
    // node 4: FloatRound
    f.charge()?;
    let r0: i64 = rt::round_to_int(r1);
    f.set(Reg(0), Value::Int(r0));
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r0, Some(BlockId(1)))
}

/// Block 1, from node 11.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: time
    f.charge()?;
    let r3: f64 = f.game_seconds();
    f.set(Reg(3), Value::Float(r3));
    let r4: i64 = f.tick();
    f.set(Reg(4), Value::Int(r4));
    // node 6: FloatFloor
    f.charge()?;
    let r2: i64 = rt::floor_to_int(r3);
    f.set(Reg(2), Value::Int(r2));
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(1, r2, Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 13.
fn b3(f: &mut F<'_>) -> Step {
    // node 7: time
    f.charge()?;
    let r3: f64 = f.game_seconds();
    f.set(Reg(3), Value::Float(r3));
    let r4: i64 = f.tick();
    f.set(Reg(4), Value::Int(r4));
    // node 6: FloatFloor
    f.charge()?;
    let r2: i64 = rt::floor_to_int(r3);
    f.set(Reg(2), Value::Int(r2));
    // node 9: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    f.set(Reg(6), Value::Float(r6));
    let r7: i64 = f.tick();
    f.set(Reg(7), Value::Int(r7));
    // node 10: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 8: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(r7, f.int(Reg(8)));
    f.set(Reg(5), Value::Int(r5));
    // node 5: call "probe::ratio", directly
    f.charge()?;
    let a0 = r2;
    let a1 = r5;
    f.direct_call();
    let r1: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(5, rt::failed("probe::ratio", e)))?;
    f.set(Reg(1), Value::Float(r1));
    // node 4: FloatRound
    f.charge()?;
    let r0: i64 = rt::round_to_int(r1);
    f.set(Reg(0), Value::Int(r0));
    // node 16: IntSub
    f.charge()?;
    let r12: i64 = i64::wrapping_sub(r2, r0);
    f.set(Reg(12), Value::Int(r12));
    // node 15: IntRem
    f.charge()?;
    let r11: i64 = rt::int_rem(0, r12);
    f.set(Reg(11), Value::Int(r11));
    // node 19: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    f.set(Reg(15), Value::Float(r15));
    let r16: i64 = f.tick();
    f.set(Reg(16), Value::Int(r16));
    // node 18: FloatFloor
    f.charge()?;
    let r14: i64 = rt::floor_to_int(r15);
    f.set(Reg(14), Value::Int(r14));
    // node 17: IntRem
    f.charge()?;
    let r13: i64 = rt::int_rem(r7, r14);
    f.set(Reg(13), Value::Int(r13));
    // node 14: IntAdd
    f.charge()?;
    let r10: i64 = i64::wrapping_add(r11, r13);
    f.set(Reg(10), Value::Int(r10));
    // node 13: call "fx.mix"
    f.charge()?;
    f.host_call(2, &[Value::Int(r10), Value::Float(7.0)], Some(Reg(9))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    // node 24: time
    f.charge()?;
    let r20: f64 = f.game_seconds();
    f.set(Reg(20), Value::Float(r20));
    let r21: i64 = f.tick();
    f.set(Reg(21), Value::Int(r21));
    // node 25: time
    f.charge()?;
    let r22: f64 = f.game_seconds();
    f.set(Reg(22), Value::Float(r22));
    let r23: i64 = f.tick();
    f.set(Reg(23), Value::Int(r23));
    // node 23: Lt
    f.charge()?;
    let r19: bool = r20 < r22;
    f.set(Reg(19), Value::Bool(r19));
    // node 26: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(24)).map_err(|e| rt::at_node(26, e))?;
    // node 22: BoolAnd
    f.charge()?;
    let r18: bool = r19 && f.boolean(Reg(24));
    f.set(Reg(18), Value::Bool(r18));
    // node 21: BoolXor
    f.charge()?;
    let r17: bool = false ^ r18;
    f.set(Reg(17), Value::Bool(r17));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(if r17 { None } else { None })
}
