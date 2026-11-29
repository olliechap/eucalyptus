//! Graph `rand_037` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5a6080e9ce40a29e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_037`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_037", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5a6080e9ce40a29e;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 5.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 5.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    // node 8: Int to Float
    f.charge()?;
    let r26: f64 = f.float(Reg(1));
    f.set(Reg(26), Value::Float(r26));
    // node 8: Int to Float
    f.charge()?;
    let r27: f64 = f.float(Reg(1));
    f.set(Reg(27), Value::Float(r27));
    // node 10: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 9: BreakVec3
    f.charge()?;
    let r6: f64 = f64::from(f.vec3(Reg(9)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec3(Reg(9)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec3(Reg(9)).z);
    f.set(Reg(8), Value::Float(r8));
    // node 8: MakeVec3
    f.charge()?;
    let r5: Vec3 = Vec3::new(r26 as f32, r27 as f32, r6 as f32);
    f.set(Reg(5), Value::Vec3(r5));
    // node 7: QuatFromEuler
    f.charge()?;
    let r4: Quat = rt::quat_from_euler(r5);
    f.set(Reg(4), Value::Quat(r4));
    // node 6: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r4)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 11.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(14)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Vec2
    f.charge()?;
    let r12: f64 = f64::from(f.vec2(Reg(14)).x);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(f.vec2(Reg(14)).y);
    f.set(Reg(13), Value::Float(r13));
    // node 12: FloatRound
    f.charge()?;
    let r11: i64 = rt::round_to_int(r12);
    f.set(Reg(11), Value::Int(r11));
    // node 15: IntRem
    f.charge()?;
    let r15: i64 = rt::int_rem(f.int(Reg(1)), 0);
    f.set(Reg(15), Value::Int(r15));
    // node 11: call "probe::bump", directly
    f.charge()?;
    let a0 = r11;
    let a1 = r15;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "tag", e)))?;
    let r10: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(10), Value::Int(r10));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 16.
fn b7(f: &mut F<'_>) -> Step {
    // node 8: Int to Float
    f.charge()?;
    let r29: f64 = f.float(Reg(1));
    f.set(Reg(29), Value::Float(r29));
    // node 8: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(1));
    f.set(Reg(30), Value::Float(r30));
    // node 10: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 9: BreakVec3
    f.charge()?;
    let r6: f64 = f64::from(f.vec3(Reg(9)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec3(Reg(9)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec3(Reg(9)).z);
    f.set(Reg(8), Value::Float(r8));
    // node 8: MakeVec3
    f.charge()?;
    let r5: Vec3 = Vec3::new(r29 as f32, r30 as f32, r6 as f32);
    f.set(Reg(5), Value::Vec3(r5));
    // node 7: QuatFromEuler
    f.charge()?;
    let r4: Quat = rt::quat_from_euler(r5);
    f.set(Reg(4), Value::Quat(r4));
    // node 16: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r4)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 17.
fn b8(f: &mut F<'_>) -> Step {
    // node 17: set "p.entity"
    f.charge()?;
    f.host_set(3, Value::Entity(None)).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 18.
fn b9(f: &mut F<'_>) -> Step {
    // node 14: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(14)).map_err(|e| rt::at_node(14, e))?;
    // node 18: set "p.vec2"
    f.charge()?;
    f.host_set(4, f.get(Reg(14))).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 19.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(11)), None, None]))
}

/// Block 11, from node 20.
fn b11(f: &mut F<'_>) -> Step {
    // node 22: get "p.entity"
    f.charge()?;
    f.host_get(3, Reg(17)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.entity"
    f.charge()?;
    f.host_get(3, Reg(18)).map_err(|e| rt::at_node(23, e))?;
    // node 21: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(17));
    let a1 = f.entity(Reg(18));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
    let r16: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(16), Value::Entity(r16));
    // node 8: Int to Float
    f.charge()?;
    let r32: f64 = f.float(Reg(1));
    f.set(Reg(32), Value::Float(r32));
    // node 8: Int to Float
    f.charge()?;
    let r33: f64 = f.float(Reg(1));
    f.set(Reg(33), Value::Float(r33));
    // node 10: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 9: BreakVec3
    f.charge()?;
    let r6: f64 = f64::from(f.vec3(Reg(9)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec3(Reg(9)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec3(Reg(9)).z);
    f.set(Reg(8), Value::Float(r8));
    // node 8: MakeVec3
    f.charge()?;
    let r5: Vec3 = Vec3::new(r32 as f32, r33 as f32, r6 as f32);
    f.set(Reg(5), Value::Vec3(r5));
    // node 7: QuatFromEuler
    f.charge()?;
    let r4: Quat = rt::quat_from_euler(r5);
    f.set(Reg(4), Value::Quat(r4));
    // node 26: Break Transform
    f.charge()?;
    let r23: Vec3 = Transform::IDENTITY.translation;
    f.set(Reg(23), Value::Vec3(r23));
    let r24: Quat = Transform::IDENTITY.rotation;
    f.set(Reg(24), Value::Quat(r24));
    let r25: Vec3 = Transform::IDENTITY.scale;
    f.set(Reg(25), Value::Vec3(r25));
    // node 14: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(14)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Vec2
    f.charge()?;
    let r12: f64 = f64::from(f.vec2(Reg(14)).x);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(f.vec2(Reg(14)).y);
    f.set(Reg(13), Value::Float(r13));
    // node 12: FloatRound
    f.charge()?;
    let r11: i64 = rt::round_to_int(r12);
    f.set(Reg(11), Value::Int(r11));
    // node 25: Int to Float
    f.charge()?;
    let r35: f64 = rt::widen(r11);
    f.set(Reg(35), Value::Float(r35));
    // node 25: wind
    f.charge()?;
    let wind = f.wind(r23, r35 as f32);
    let r20: Vec3 = wind.0;
    f.set(Reg(20), Value::Vec3(r20));
    let r21: f64 = wind.1;
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = wind.2;
    f.set(Reg(22), Value::Float(r22));
    // node 24: call "probe::turn", directly
    f.charge()?;
    let a0 = r4;
    let a1 = r20;
    f.direct_call();
    let r19: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(19), Value::Vec3(r19));
    // node 20: call "fx.note"
    f.charge()?;
    f.host_call(5, &[Value::Entity(r16), Value::Vec3(r19)], None).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
