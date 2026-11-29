//! Graph `rand_013` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x3f33ed02f8700914`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_013`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_013", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x3f33ed02f8700914;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: Int to Float
    f.charge()?;
    let r31: f64 = f.float(Reg(1));
    f.set(Reg(31), Value::Float(r31));
    // node 7: call "fx.mix"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(1)), Value::Float(r31)], Some(Reg(3))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: Break Vec4
    f.charge()?;
    let r5: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).z);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).w);
    f.set(Reg(8), Value::Float(r8));
    // node 9: FloatMax
    f.charge()?;
    let r4: f64 = rt::float_max(r5, 0.0);
    f.set(Reg(4), Value::Float(r4));
    // node 8: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r4)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    // node 15: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 16: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    f.set(Reg(14), Value::Float(r14));
    let r15: i64 = f.tick();
    f.set(Reg(15), Value::Int(r15));
    // node 14: IntMul
    f.charge()?;
    let r11: i64 = i64::wrapping_mul(r13, r15);
    f.set(Reg(11), Value::Int(r11));
    // node 18: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(17)).map_err(|e| rt::at_node(18, e))?;
    // node 17: IntMin
    f.charge()?;
    let r16: i64 = i64::min(r13, f.int(Reg(17)));
    f.set(Reg(16), Value::Int(r16));
    // node 13: IntMin
    f.charge()?;
    let r10: i64 = i64::min(r11, r16);
    f.set(Reg(10), Value::Int(r10));
    // node 12: IntMul
    f.charge()?;
    let r9: i64 = i64::wrapping_mul(r10, f.int(Reg(17)));
    f.set(Reg(9), Value::Int(r9));
    // node 11: set "p.int"
    f.charge()?;
    f.host_set(2, Value::Int(r9)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(23)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(24)).map_err(|e| rt::at_node(24, e))?;
    // node 22: Int to Float
    f.charge()?;
    let r35: f64 = f.float(Reg(24));
    f.set(Reg(35), Value::Float(r35));
    // node 22: Vec3Scale
    f.charge()?;
    let r22: Vec3 = f.vec3(Reg(23)) * r35 as f32;
    f.set(Reg(22), Value::Vec3(r22));
    // node 21: BreakVec3
    f.charge()?;
    let r19: f64 = f64::from(r22.x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(r22.y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(r22.z);
    f.set(Reg(21), Value::Float(r21));
    // node 20: Lt
    f.charge()?;
    let r18: bool = 0.001 < r21;
    f.set(Reg(18), Value::Bool(r18));
    // node 19: set "p.bool"
    f.charge()?;
    f.host_set(3, Value::Bool(r18)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 25.
fn b4(f: &mut F<'_>) -> Step {
    // node 29: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(28)).map_err(|e| rt::at_node(29, e))?;
    // node 28: IntDiv
    f.charge()?;
    let r27: i64 = rt::int_div(5, f.int(Reg(28)));
    f.set(Reg(27), Value::Int(r27));
    // node 27: IntRem
    f.charge()?;
    let r26: i64 = rt::int_rem(2, r27);
    f.set(Reg(26), Value::Int(r26));
    // node 31: IntAdd
    f.charge()?;
    let r30: i64 = i64::wrapping_add(1, 5000000000);
    f.set(Reg(30), Value::Int(r30));
    // node 30: IntSub
    f.charge()?;
    let r29: i64 = i64::wrapping_sub(7, r30);
    f.set(Reg(29), Value::Int(r29));
    // node 26: IntMin
    f.charge()?;
    let r25: i64 = i64::min(r26, r29);
    f.set(Reg(25), Value::Int(r25));
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(0, r25, Some(BlockId(7)))
}

/// Block 5, from node 32.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 6, from node 32.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 7, from node 32.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 8, from node 32.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 9, from node 33.
fn b9(f: &mut F<'_>) -> Step {
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(23)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(24)).map_err(|e| rt::at_node(24, e))?;
    // node 22: Int to Float
    f.charge()?;
    let r41: f64 = f.float(Reg(24));
    f.set(Reg(41), Value::Float(r41));
    // node 22: Vec3Scale
    f.charge()?;
    let r22: Vec3 = f.vec3(Reg(23)) * r41 as f32;
    f.set(Reg(22), Value::Vec3(r22));
    // node 21: BreakVec3
    f.charge()?;
    let r19: f64 = f64::from(r22.x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(r22.y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(r22.z);
    f.set(Reg(21), Value::Float(r21));
    // node 33: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r21)).map_err(|e| rt::at_node(33, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 34.
fn b10(f: &mut F<'_>) -> Step {
    // node 34: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
