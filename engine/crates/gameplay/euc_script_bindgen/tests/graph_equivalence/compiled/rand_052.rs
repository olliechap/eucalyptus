//! Graph `rand_052` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb7fc571870bf81fe`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_052`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_052", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb7fc571870bf81fe;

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

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 9: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(6)).map_err(|e| rt::at_node(9, e))?;
    // node 8: BoolXor
    f.charge()?;
    let r5: bool = true ^ f.boolean(Reg(6));
    f.set(Reg(5), Value::Bool(r5));
    // node 6: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(4));
    let a1 = r5;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::tag", "e", e)))?;
    let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(3), Value::Entity(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(4))]))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    // node 11: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 12.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 17: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 15: FloatAdd
    f.charge()?;
    let r9: f64 = rt::float_add(r10, r12);
    f.set(Reg(9), Value::Float(r9));
    // node 14: FloatNeg
    f.charge()?;
    let r8: f64 = -r9;
    f.set(Reg(8), Value::Float(r8));
    // node 13: call "probe::weigh", directly
    f.charge()?;
    let a0 = r8;
    let a1 = f.int(Reg(1));
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::weigh", "y", e)))?;
    let r7: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(7), Value::Float(r7));
    // node 12: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(r7)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 18.
fn b4(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 19: IntAdd
    f.charge()?;
    let r15: i64 = i64::wrapping_add(r11, r11);
    f.set(Reg(15), Value::Int(r15));
    // node 23: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(19)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(24, e))?;
    // node 22: QuatRotate
    f.charge()?;
    let r18: Vec3 = f.quat(Reg(19)).rotate(f.vec3(Reg(20)));
    f.set(Reg(18), Value::Vec3(r18));
    // node 26: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(22)).map_err(|e| rt::at_node(26, e))?;
    // node 25: QuatToEuler
    f.charge()?;
    let r21: Vec3 = rt::quat_to_euler(f.quat(Reg(22)));
    f.set(Reg(21), Value::Vec3(r21));
    // node 21: Vec3Sub
    f.charge()?;
    let r17: Vec3 = r18 - r21;
    f.set(Reg(17), Value::Vec3(r17));
    // node 20: Vec3Dot
    f.charge()?;
    let r16: f64 = f64::from(Vec3::new(-3.25, -1.0, 10.0).dot(r17));
    f.set(Reg(16), Value::Float(r16));
    // node 18: call "fx.mix"
    f.charge()?;
    f.host_call(4, &[Value::Int(r15), Value::Float(r16)], Some(Reg(14))).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 27.
fn b5(f: &mut F<'_>) -> Step {
    // node 29: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(24)).map_err(|e| rt::at_node(29, e))?;
    // node 30: time
    f.charge()?;
    let r25: f64 = f.game_seconds();
    f.set(Reg(25), Value::Float(r25));
    let r26: i64 = f.tick();
    f.set(Reg(26), Value::Int(r26));
    // node 28: IntMul
    f.charge()?;
    let r23: i64 = i64::wrapping_mul(f.int(Reg(24)), r26);
    f.set(Reg(23), Value::Int(r23));
    // node 27: set "p.int"
    f.charge()?;
    f.host_set(6, Value::Int(r23)).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 31.
fn b6(f: &mut F<'_>) -> Step {
    // node 31: call "probe::twice"
    f.charge()?;
    f.host_call(7, &[], Some(Reg(27))).map_err(|e| rt::at_node(31, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 32.
fn b7(f: &mut F<'_>) -> Step {
    // node 36: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(31)).map_err(|e| rt::at_node(36, e))?;
    // node 37: time
    f.charge()?;
    let r32: f64 = f.game_seconds();
    f.set(Reg(32), Value::Float(r32));
    let r33: i64 = f.tick();
    f.set(Reg(33), Value::Int(r33));
    // node 35: IntDiv
    f.charge()?;
    let r30: i64 = rt::int_div(f.int(Reg(31)), r33);
    f.set(Reg(30), Value::Int(r30));
    // node 34: IntSub
    f.charge()?;
    let r29: i64 = i64::wrapping_sub(r30, 5000000000);
    f.set(Reg(29), Value::Int(r29));
    // node 33: call "probe::ratio", directly
    f.charge()?;
    let a0 = r29;
    let a1 = f.int(Reg(27));
    f.direct_call();
    let r28: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(33, rt::failed("probe::ratio", e)))?;
    f.set(Reg(28), Value::Float(r28));
    // node 32: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(r28)).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 38.
fn b8(f: &mut F<'_>) -> Step {
    // node 23: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(19)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(24, e))?;
    // node 22: QuatRotate
    f.charge()?;
    let r18: Vec3 = f.quat(Reg(19)).rotate(f.vec3(Reg(20)));
    f.set(Reg(18), Value::Vec3(r18));
    // node 26: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(22)).map_err(|e| rt::at_node(26, e))?;
    // node 25: QuatToEuler
    f.charge()?;
    let r21: Vec3 = rt::quat_to_euler(f.quat(Reg(22)));
    f.set(Reg(21), Value::Vec3(r21));
    // node 21: Vec3Sub
    f.charge()?;
    let r17: Vec3 = r18 - r21;
    f.set(Reg(17), Value::Vec3(r17));
    // node 42: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(39)).map_err(|e| rt::at_node(42, e))?;
    // node 41: Vec3Sub
    f.charge()?;
    let r38: Vec3 = r17 - f.vec3(Reg(39));
    f.set(Reg(38), Value::Vec3(r38));
    // node 40: BreakVec3
    f.charge()?;
    let r35: f64 = f64::from(r38.x);
    f.set(Reg(35), Value::Float(r35));
    let r36: f64 = f64::from(r38.y);
    f.set(Reg(36), Value::Float(r36));
    let r37: f64 = f64::from(r38.z);
    f.set(Reg(37), Value::Float(r37));
    // node 36: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(31)).map_err(|e| rt::at_node(36, e))?;
    // node 37: time
    f.charge()?;
    let r32: f64 = f.game_seconds();
    f.set(Reg(32), Value::Float(r32));
    let r33: i64 = f.tick();
    f.set(Reg(33), Value::Int(r33));
    // node 35: IntDiv
    f.charge()?;
    let r30: i64 = rt::int_div(f.int(Reg(31)), r33);
    f.set(Reg(30), Value::Int(r30));
    // node 43: Int to Float
    f.charge()?;
    let r47: f64 = rt::widen(r30);
    f.set(Reg(47), Value::Float(r47));
    // node 30: time
    f.charge()?;
    let r25: f64 = f.game_seconds();
    f.set(Reg(25), Value::Float(r25));
    let r26: i64 = f.tick();
    f.set(Reg(26), Value::Int(r26));
    // node 43: Int to Float
    f.charge()?;
    let r48: f64 = rt::widen(r26);
    f.set(Reg(48), Value::Float(r48));
    // node 16: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 17: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 15: FloatAdd
    f.charge()?;
    let r9: f64 = rt::float_add(r10, r12);
    f.set(Reg(9), Value::Float(r9));
    // node 14: FloatNeg
    f.charge()?;
    let r8: f64 = -r9;
    f.set(Reg(8), Value::Float(r8));
    // node 13: call "probe::weigh", directly
    f.charge()?;
    let a0 = r8;
    let a1 = f.int(Reg(1));
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::weigh", "y", e)))?;
    let r7: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(7), Value::Float(r7));
    // node 43: FloatLerp
    f.charge()?;
    let r40: f64 = rt::float_lerp(r47, r48, r7);
    f.set(Reg(40), Value::Float(r40));
    // node 39: Eq
    f.charge()?;
    let r34: bool = r37 == r40;
    f.set(Reg(34), Value::Bool(r34));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(if r34 { Some(BlockId(9)) } else { None })
}

/// Block 9, from node 44.
fn b9(f: &mut F<'_>) -> Step {
    // node 45: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(42)).map_err(|e| rt::at_node(45, e))?;
    // node 46: get "p.bool"
    f.charge()?;
    f.host_get(9, Reg(43)).map_err(|e| rt::at_node(46, e))?;
    // node 44: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(42));
    let a1 = f.boolean(Reg(43));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(44, rt::arg_failed("probe::tag", "e", e)))?;
    let r41: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(41), Value::Entity(r41));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
