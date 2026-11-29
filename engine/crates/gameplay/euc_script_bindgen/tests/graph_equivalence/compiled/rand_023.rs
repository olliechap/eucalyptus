//! Graph `rand_023` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x71f0e0efad57c988`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_023`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_023", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x71f0e0efad57c988;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 6: Break Vec2
    f.charge()?;
    let r2: f64 = f64::from(f.vec2(Reg(4)).x);
    f.set(Reg(2), Value::Float(r2));
    let r3: f64 = f64::from(f.vec2(Reg(4)).y);
    f.set(Reg(3), Value::Float(r3));
    // node 5: set "p.float"
    f.charge()?;
    f.host_set(0, Value::Float(r2)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(3)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(3)))
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    // node 13: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Vec4Length
    f.charge()?;
    let r7: f64 = f64::from(f.vec4(Reg(8)).length());
    f.set(Reg(7), Value::Float(r7));
    // node 11: FloatFloor
    f.charge()?;
    let r6: i64 = rt::floor_to_int(r7);
    f.set(Reg(6), Value::Int(r6));
    // node 14: IntSub
    f.charge()?;
    let r9: i64 = i64::wrapping_sub(r6, -1);
    f.set(Reg(9), Value::Int(r9));
    // node 10: IntSub
    f.charge()?;
    let r5: i64 = i64::wrapping_sub(r6, r9);
    f.set(Reg(5), Value::Int(r5));
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(1, r5, Some(BlockId(4)))
}

/// Block 4, from node 15.
fn b4(f: &mut F<'_>) -> Step {
    // node 15: set "p.vec2"
    f.charge()?;
    f.host_set(1, Value::Vec2(Vec2::ZERO)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 16.
fn b5(f: &mut F<'_>) -> Step {
    // node 20: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 21: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(17)).map_err(|e| rt::at_node(21, e))?;
    // node 19: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(16));
    let a1 = f.vec3(Reg(17));
    f.direct_call();
    let r15: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(15), Value::Vec3(r15));
    // node 22: QuatToEuler
    f.charge()?;
    let r18: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
    f.set(Reg(18), Value::Vec3(r18));
    // node 18: Vec3Add
    f.charge()?;
    let r14: Vec3 = r15 + r18;
    f.set(Reg(14), Value::Vec3(r14));
    // node 17: BreakVec3
    f.charge()?;
    let r11: f64 = f64::from(r14.x);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(r14.y);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(r14.z);
    f.set(Reg(13), Value::Float(r13));
    // node 16: call "fx.wrong"
    f.charge()?;
    f.host_call(3, &[Value::Float(r11)], Some(Reg(10))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 23.
fn b6(f: &mut F<'_>) -> Step {
    // node 24: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
    let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(19), Value::Entity(r19));
    // node 20: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 21: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(17)).map_err(|e| rt::at_node(21, e))?;
    // node 19: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(16));
    let a1 = f.vec3(Reg(17));
    f.direct_call();
    let r15: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(15), Value::Vec3(r15));
    // node 23: call "fx.note"
    f.charge()?;
    f.host_call(6, &[Value::Entity(r19), Value::Vec3(r15)], None).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 7, from node 25.
fn b7(f: &mut F<'_>) -> Step {
    // node 13: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Vec4Length
    f.charge()?;
    let r7: f64 = f64::from(f.vec4(Reg(8)).length());
    f.set(Reg(7), Value::Float(r7));
    // node 11: FloatFloor
    f.charge()?;
    let r6: i64 = rt::floor_to_int(r7);
    f.set(Reg(6), Value::Int(r6));
    // node 14: IntSub
    f.charge()?;
    let r9: i64 = i64::wrapping_sub(r6, -1);
    f.set(Reg(9), Value::Int(r9));
    // node 10: IntSub
    f.charge()?;
    let r5: i64 = i64::wrapping_sub(r6, r9);
    f.set(Reg(5), Value::Int(r5));
    f.end_block(BlockId(7));
    f.charge()?;
    f.delay(2, r5, Some(BlockId(8)))
}

/// Block 8, from node 26.
fn b8(f: &mut F<'_>) -> Step {
    // node 26: call "probe::twice"
    f.charge()?;
    f.host_call(8, &[], Some(Reg(20))).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 27.
fn b9(f: &mut F<'_>) -> Step {
    // node 20: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 21: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(17)).map_err(|e| rt::at_node(21, e))?;
    // node 19: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(16));
    let a1 = f.vec3(Reg(17));
    f.direct_call();
    let r15: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(15), Value::Vec3(r15));
    // node 22: QuatToEuler
    f.charge()?;
    let r18: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
    f.set(Reg(18), Value::Vec3(r18));
    // node 18: Vec3Add
    f.charge()?;
    let r14: Vec3 = r15 + r18;
    f.set(Reg(14), Value::Vec3(r14));
    // node 27: call "fx.note"
    f.charge()?;
    f.host_call(6, &[f.get(Reg(0)), Value::Vec3(r14)], None).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 28.
fn b10(f: &mut F<'_>) -> Step {
    // node 20: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 30: Break Quat
    f.charge()?;
    let r23: f64 = f64::from(f.quat(Reg(16)).x);
    f.set(Reg(23), Value::Float(r23));
    let r24: f64 = f64::from(f.quat(Reg(16)).y);
    f.set(Reg(24), Value::Float(r24));
    let r25: f64 = f64::from(f.quat(Reg(16)).z);
    f.set(Reg(25), Value::Float(r25));
    let r26: f64 = f64::from(f.quat(Reg(16)).w);
    f.set(Reg(26), Value::Float(r26));
    // node 29: FloatLerp
    f.charge()?;
    let r22: f64 = rt::float_lerp(1234.5678, 0.0, r24);
    f.set(Reg(22), Value::Float(r22));
    // node 28: call "fx.mix"
    f.charge()?;
    f.host_call(9, &[f.get(Reg(20)), Value::Float(r22)], Some(Reg(21))).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
