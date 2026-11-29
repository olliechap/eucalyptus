//! Graph `rand_071` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x476248991360febd`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_071`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_071", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x476248991360febd;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.quat"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(7, e))?;
    // node 6: Break Quat
    f.charge()?;
    let r1: f64 = f64::from(f.quat(Reg(5)).x);
    f.set(Reg(1), Value::Float(r1));
    let r2: f64 = f64::from(f.quat(Reg(5)).y);
    f.set(Reg(2), Value::Float(r2));
    let r3: f64 = f64::from(f.quat(Reg(5)).z);
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = f64::from(f.quat(Reg(5)).w);
    f.set(Reg(4), Value::Float(r4));
    // node 5: FloatRound
    f.charge()?;
    let r0: i64 = rt::round_to_int(r1);
    f.set(Reg(0), Value::Int(r0));
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r0, Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 8: set variable "v3"
    f.charge()?;
    f.store_var(3, f.get(Reg(7))).map_err(|e| rt::at_node(8, e))?;
    // node 8: Copy
    f.charge()?;
    f.set(Reg(6), f.get(Reg(7)));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: set "p.entity"
    f.charge()?;
    f.host_set(1, f.get(Reg(6))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    // node 11: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 12.
fn b4(f: &mut F<'_>) -> Step {
    // node 16: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(14)).map_err(|e| rt::at_node(16, e))?;
    // node 15: Break Quat
    f.charge()?;
    let r10: f64 = f64::from(f.quat(Reg(14)).x);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(f.quat(Reg(14)).y);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(f.quat(Reg(14)).z);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(f.quat(Reg(14)).w);
    f.set(Reg(13), Value::Float(r13));
    // node 18: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(18)).map_err(|e| rt::at_node(18, e))?;
    // node 17: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(18)), r13 as f32);
    let r15: Vec3 = wind.0;
    f.set(Reg(15), Value::Vec3(r15));
    let r16: f64 = wind.1;
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = wind.2;
    f.set(Reg(17), Value::Float(r17));
    // node 14: MakeVec3
    f.charge()?;
    let r9: Vec3 = Vec3::new(r10 as f32, 0.0, r16 as f32);
    f.set(Reg(9), Value::Vec3(r9));
    // node 13: call "probe::turn", directly
    f.charge()?;
    let a0 = Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 };
    let a1 = r9;
    f.direct_call();
    let r8: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(8), Value::Vec3(r8));
    // node 12: set "p.vec3"
    f.charge()?;
    f.host_set(2, Value::Vec3(r8)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 19.
fn b5(f: &mut F<'_>) -> Step {
    // node 19: set "p.float"
    f.charge()?;
    f.host_set(4, Value::Float(-3.75)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 7, from node 20.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 8, from node 20.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 9, from node 20.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 10, from node 21.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(12)))
}

/// Block 11, from node 21.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(12)))
}

/// Block 12, from node 22.
fn b12(f: &mut F<'_>) -> Step {
    // node 25: get "p.transform"
    f.charge()?;
    f.host_get(5, Reg(23)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Break Transform
    f.charge()?;
    let r20: Vec3 = f.transform(Reg(23)).translation;
    f.set(Reg(20), Value::Vec3(r20));
    let r21: Quat = f.transform(Reg(23)).rotation;
    f.set(Reg(21), Value::Quat(r21));
    let r22: Vec3 = f.transform(Reg(23)).scale;
    f.set(Reg(22), Value::Vec3(r22));
    // node 28: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(29)).map_err(|e| rt::at_node(28, e))?;
    // node 29: time
    f.charge()?;
    let r30: f64 = f.game_seconds();
    f.set(Reg(30), Value::Float(r30));
    let r31: i64 = f.tick();
    f.set(Reg(31), Value::Int(r31));
    // node 27: QuatFromAxisAngle
    f.charge()?;
    let r28: Quat = rt::quat_from_axis_angle(f.vec3(Reg(29)), r30 as f32);
    f.set(Reg(28), Value::Quat(r28));
    // node 26: Break Quat
    f.charge()?;
    let r24: f64 = f64::from(r28.x);
    f.set(Reg(24), Value::Float(r24));
    let r25: f64 = f64::from(r28.y);
    f.set(Reg(25), Value::Float(r25));
    let r26: f64 = f64::from(r28.z);
    f.set(Reg(26), Value::Float(r26));
    let r27: f64 = f64::from(r28.w);
    f.set(Reg(27), Value::Float(r27));
    // node 23: Vec3Scale
    f.charge()?;
    let r19: Vec3 = r20 * r24 as f32;
    f.set(Reg(19), Value::Vec3(r19));
    // node 22: set "p.vec3"
    f.charge()?;
    f.host_set(2, Value::Vec3(r19)).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(Some(BlockId(13)))
}

/// Block 13, from node 30.
fn b13(f: &mut F<'_>) -> Step {
    // node 34: time
    f.charge()?;
    let r35: f64 = f.game_seconds();
    f.set(Reg(35), Value::Float(r35));
    let r36: i64 = f.tick();
    f.set(Reg(36), Value::Int(r36));
    // node 35: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(37)).map_err(|e| rt::at_node(35, e))?;
    // node 33: IntAdd
    f.charge()?;
    let r34: i64 = i64::wrapping_add(r36, f.int(Reg(37)));
    f.set(Reg(34), Value::Int(r34));
    // node 32: IntMax
    f.charge()?;
    let r33: i64 = i64::max(r34, -1);
    f.set(Reg(33), Value::Int(r33));
    // node 31: IntMul
    f.charge()?;
    let r32: i64 = i64::wrapping_mul(r33, r36);
    f.set(Reg(32), Value::Int(r32));
    f.end_block(BlockId(13));
    f.charge()?;
    f.delay(3, r32, None)
}
