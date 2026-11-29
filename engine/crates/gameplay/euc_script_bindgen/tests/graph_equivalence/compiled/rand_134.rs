//! Graph `rand_134` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x05764f58ea0795d7`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_134`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_134", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x05764f58ea0795d7;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(6)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 10: call "fx.pick"
    f.charge()?;
    f.host_call(1, &[Value::Bool(false), f.get(Reg(6)), f.get(Reg(7))], Some(Reg(5))).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec3Sub
    f.charge()?;
    let r4: Vec3 = f.vec3(Reg(5)) - f.vec3(Reg(5));
    f.set(Reg(4), Value::Vec3(r4));
    // node 8: QuatFromAxisAngle
    f.charge()?;
    let r3: Quat = rt::quat_from_axis_angle(r4, 0.0);
    f.set(Reg(3), Value::Quat(r3));
    // node 7: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 13.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(10), Value::Entity(r10));
    // node 15: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = r10;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 14: EntityValid
    f.charge()?;
    let r8: bool = matches!(Value::Entity(r9), Value::Entity(Some(_)));
    f.set(Reg(8), Value::Bool(r8));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if r8 { None } else { None })
}

/// Block 4, from node 17.
fn b4(f: &mut F<'_>) -> Step {
    // node 19: Int to Float
    f.charge()?;
    let r29: f64 = f.float(Reg(1));
    f.set(Reg(29), Value::Float(r29));
    // node 19: FloatRound
    f.charge()?;
    let r13: i64 = rt::round_to_int(r29);
    f.set(Reg(13), Value::Int(r13));
    // node 18: IntDiv
    f.charge()?;
    let r12: i64 = rt::int_div(r13, -1);
    f.set(Reg(12), Value::Int(r12));
    // node 17: call "fx.mix"
    f.charge()?;
    f.host_call(4, &[Value::Int(r12), Value::Float(0.0)], Some(Reg(11))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    // node 22: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    f.set(Reg(16), Value::Float(r16));
    let r17: i64 = f.tick();
    f.set(Reg(17), Value::Int(r17));
    // node 21: IntAdd
    f.charge()?;
    let r15: i64 = i64::wrapping_add(r17, 0);
    f.set(Reg(15), Value::Int(r15));
    // node 20: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Int(r15)).map_err(|e| rt::at_node(20, e))?;
    // node 20: Copy
    f.charge()?;
    let r14: i64 = r15;
    f.set(Reg(14), Value::Int(r14));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 23.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, f.int(Reg(1)), Some(BlockId(7)))
}

/// Block 7, from node 24.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.delay(2, f.int(Reg(14)), Some(BlockId(8)))
}

/// Block 8, from node 25.
fn b8(f: &mut F<'_>) -> Step {
    // node 28: get "p.quat"
    f.charge()?;
    f.host_get(0, Reg(23)).map_err(|e| rt::at_node(28, e))?;
    // node 27: Break Quat
    f.charge()?;
    let r19: f64 = f64::from(f.quat(Reg(23)).x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(f.quat(Reg(23)).y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(f.quat(Reg(23)).z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(f.quat(Reg(23)).w);
    f.set(Reg(22), Value::Float(r22));
    // node 26: Le
    f.charge()?;
    let r18: bool = 1e-7 <= r20;
    f.set(Reg(18), Value::Bool(r18));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(if r18 { None } else { None })
}

/// Block 9, from node 29.
fn b9(f: &mut F<'_>) -> Step {
    // node 30: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(24)).map_err(|e| rt::at_node(30, e))?;
    // node 29: set "p.transform"
    f.charge()?;
    f.host_set(5, f.get(Reg(24))).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(12)))
}

/// Block 10, from node 31.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(3, GateAction::Enter, Some(BlockId(14)))
}

/// Block 11, from node 31.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(3, GateAction::Open, Some(BlockId(14)))
}

/// Block 12, from node 31.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(3, GateAction::Close, Some(BlockId(14)))
}

/// Block 13, from node 31.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(3, GateAction::Toggle, Some(BlockId(14)))
}

/// Block 14, from node 32.
fn b14(f: &mut F<'_>) -> Step {
    // node 32: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 33.
fn b15(f: &mut F<'_>) -> Step {
    // node 33: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(33, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(None)
}
