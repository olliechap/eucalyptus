//! Graph `rand_125` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x97453d80dfa134be`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_125`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_125", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x97453d80dfa134be;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(8)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 8: Vec3Scale
    f.charge()?;
    let r7: Vec3 = f.vec3(Reg(8)) * f.float(Reg(9)) as f32;
    f.set(Reg(7), Value::Vec3(r7));
    // node 12: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(13)).map_err(|e| rt::at_node(12, e))?;
    // node 11: BreakVec3
    f.charge()?;
    let r10: f64 = f64::from(f.vec3(Reg(13)).x);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(f.vec3(Reg(13)).y);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(f.vec3(Reg(13)).z);
    f.set(Reg(12), Value::Float(r12));
    // node 7: wind
    f.charge()?;
    let wind = f.wind(r7, r12 as f32);
    let r4: Vec3 = wind.0;
    f.set(Reg(4), Value::Vec3(r4));
    let r5: f64 = wind.1;
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = wind.2;
    f.set(Reg(6), Value::Float(r6));
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(2, Reg(19)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Break Quat
    f.charge()?;
    let r15: f64 = f64::from(f.quat(Reg(19)).x);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(f.quat(Reg(19)).y);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(f.quat(Reg(19)).z);
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = f64::from(f.quat(Reg(19)).w);
    f.set(Reg(18), Value::Float(r18));
    // node 13: FloatDiv
    f.charge()?;
    let r14: f64 = rt::float_div(f.float(Reg(0)), r15);
    f.set(Reg(14), Value::Float(r14));
    // node 6: MakeVec3
    f.charge()?;
    let r3: Vec3 = Vec3::new(r6 as f32, r14 as f32, f.float(Reg(9)) as f32);
    f.set(Reg(3), Value::Vec3(r3));
    // node 5: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(2)), Value::Vec3(r3)], None).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 16.
fn b1(f: &mut F<'_>) -> Step {
    // node 18: Break Quat
    f.charge()?;
    let r21: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.y);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.z);
    f.set(Reg(23), Value::Float(r23));
    let r24: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.w);
    f.set(Reg(24), Value::Float(r24));
    // node 17: Make Vec2
    f.charge()?;
    let r20: Vec2 = Vec2::new(r23 as f32, r24 as f32);
    f.set(Reg(20), Value::Vec2(r20));
    // node 16: set "p.vec2"
    f.charge()?;
    f.host_set(3, Value::Vec2(r20)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 19.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 19.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(7)), Some(BlockId(8))]))
}

/// Block 7, from node 21.
fn b7(f: &mut F<'_>) -> Step {
    // node 22: FloatRound
    f.charge()?;
    let r26: i64 = rt::round_to_int(0.0);
    f.set(Reg(26), Value::Int(r26));
    // node 21: call "probe::bump", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r26;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "tag", e)))?;
    let r25: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(25), Value::Int(r25));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 23.
fn b8(f: &mut F<'_>) -> Step {
    // node 27: get "p.quat"
    f.charge()?;
    f.host_get(2, Reg(31)).map_err(|e| rt::at_node(27, e))?;
    // node 26: QuatMul
    f.charge()?;
    let r30: Quat = f.quat(Reg(31)) * Quat::IDENTITY;
    f.set(Reg(30), Value::Quat(r30));
    // node 25: QuatInverse
    f.charge()?;
    let r29: Quat = r30.inverse();
    f.set(Reg(29), Value::Quat(r29));
    // node 30: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(37)).map_err(|e| rt::at_node(30, e))?;
    // node 29: Break Vec2
    f.charge()?;
    let r35: f64 = f64::from(f.vec2(Reg(37)).x);
    f.set(Reg(35), Value::Float(r35));
    let r36: f64 = f64::from(f.vec2(Reg(37)).y);
    f.set(Reg(36), Value::Float(r36));
    // node 28: wind
    f.charge()?;
    let wind = f.wind(Vec3::new(0.0, 10.0, 0.0), r36 as f32);
    let r32: Vec3 = wind.0;
    f.set(Reg(32), Value::Vec3(r32));
    let r33: f64 = wind.1;
    f.set(Reg(33), Value::Float(r33));
    let r34: f64 = wind.2;
    f.set(Reg(34), Value::Float(r34));
    // node 24: call "probe::turn", directly
    f.charge()?;
    let a0 = r29;
    let a1 = r32;
    f.direct_call();
    let r28: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(28), Value::Vec3(r28));
    // node 23: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Vec3(r28)).map_err(|e| rt::at_node(23, e))?;
    // node 23: Copy
    f.charge()?;
    let r27: Vec3 = r28;
    f.set(Reg(27), Value::Vec3(r27));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 31.
fn b9(f: &mut F<'_>) -> Step {
    // node 33: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(40)).map_err(|e| rt::at_node(33, e))?;
    // node 36: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(43)).map_err(|e| rt::at_node(36, e))?;
    // node 37: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(44)).map_err(|e| rt::at_node(37, e))?;
    // node 35: Vec2Add
    f.charge()?;
    let r42: Vec2 = f.vec2(Reg(43)) + f.vec2(Reg(44));
    f.set(Reg(42), Value::Vec2(r42));
    // node 38: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(45)).map_err(|e| rt::at_node(38, e))?;
    // node 34: Vec2Sub
    f.charge()?;
    let r41: Vec2 = r42 - f.vec2(Reg(45));
    f.set(Reg(41), Value::Vec2(r41));
    // node 39: get "p.vec4"
    f.charge()?;
    f.host_get(7, Reg(46)).map_err(|e| rt::at_node(39, e))?;
    // node 40: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(47)).map_err(|e| rt::at_node(40, e))?;
    // node 32: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(40));
    let a1 = r41;
    let a2 = f.vec4(Reg(46));
    let a3 = f.float(Reg(47));
    f.direct_call();
    let r39: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(39), Value::Transform(r39));
    // node 31: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Transform(r39)).map_err(|e| rt::at_node(31, e))?;
    // node 31: Copy
    f.charge()?;
    let r38: Transform = r39;
    f.set(Reg(38), Value::Transform(r38));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
