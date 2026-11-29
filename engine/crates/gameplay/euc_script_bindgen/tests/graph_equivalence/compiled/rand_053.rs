//! Graph `rand_053` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x00a0b6b5fcabfae5`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_053`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_053", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x00a0b6b5fcabfae5;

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

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 10: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = f.boolean(Reg(6));
    f.direct_call();
    let r5: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(5), Value::Int(r5));
    // node 8: IntRem
    f.charge()?;
    let r4: i64 = rt::int_rem(r5, 2);
    f.set(Reg(4), Value::Int(r4));
    // node 7: IntMul
    f.charge()?;
    let r3: i64 = i64::wrapping_mul(r4, 9223372036854775807);
    f.set(Reg(3), Value::Int(r3));
    // node 6: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[Value::Int(r3)], Some(Reg(2))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 1, from node 11.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 11.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 12.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 6, from node 12.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 7, from node 12.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 8, from node 12.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 9, from node 13.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(2, GateAction::Enter, Some(BlockId(16)))
}

/// Block 10, from node 13.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(2, GateAction::Open, Some(BlockId(16)))
}

/// Block 11, from node 13.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(2, GateAction::Close, Some(BlockId(16)))
}

/// Block 12, from node 13.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(2, GateAction::Toggle, Some(BlockId(16)))
}

/// Block 13, from node 14.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(3, GateAction::Enter, Some(BlockId(17)))
}

/// Block 14, from node 14.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(3, GateAction::Open, Some(BlockId(17)))
}

/// Block 15, from node 14.
fn b15(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.gate(3, GateAction::Close, Some(BlockId(17)))
}

/// Block 16, from node 14.
fn b16(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    f.gate(3, GateAction::Toggle, Some(BlockId(17)))
}

/// Block 17, from node 15.
fn b17(f: &mut F<'_>) -> Step {
    // node 15: call "fx.count"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(7))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(Some(BlockId(18)))
}

/// Block 18, from node 16.
fn b18(f: &mut F<'_>) -> Step {
    // node 20: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(20, e))?;
    // node 19: QuatFromAxisAngle
    f.charge()?;
    let r13: Quat = rt::quat_from_axis_angle(f.vec3(Reg(14)), -0.0);
    f.set(Reg(13), Value::Quat(r13));
    // node 18: Break Quat
    f.charge()?;
    let r9: f64 = f64::from(r13.x);
    f.set(Reg(9), Value::Float(r9));
    let r10: f64 = f64::from(r13.y);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(r13.z);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(r13.w);
    f.set(Reg(12), Value::Float(r12));
    // node 22: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    f.set(Reg(16), Value::Float(r16));
    let r17: i64 = f.tick();
    f.set(Reg(17), Value::Int(r17));
    // node 23: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    f.set(Reg(18), Value::Float(r18));
    let r19: i64 = f.tick();
    f.set(Reg(19), Value::Int(r19));
    // node 21: call "probe::weigh", directly
    f.charge()?;
    let a0 = r16;
    let a1 = r19;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::weigh", "y", e)))?;
    let r15: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(15), Value::Float(r15));
    // node 17: Ne
    f.charge()?;
    let r8: bool = r12 != r15;
    f.set(Reg(8), Value::Bool(r8));
    // node 16: set "p.bool"
    f.charge()?;
    f.host_set(2, Value::Bool(r8)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
