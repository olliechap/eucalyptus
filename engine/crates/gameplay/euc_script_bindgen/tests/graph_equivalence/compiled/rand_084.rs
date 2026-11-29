//! Graph `rand_084` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x9f8a60074ec47085`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_084`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_084", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x9f8a60074ec47085;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 4: set "p.vec3"
    f.charge()?;
    f.host_set(0, f.get(Reg(3))).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 11: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 9: IntMin
    f.charge()?;
    let r6: i64 = i64::min(r8, r10);
    f.set(Reg(6), Value::Int(r6));
    // node 8: IntMul
    f.charge()?;
    let r5: i64 = i64::wrapping_mul(r6, r10);
    f.set(Reg(5), Value::Int(r5));
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(13)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Vec3Dot
    f.charge()?;
    let r12: f64 = f64::from(Vec3::ZERO.dot(f.vec3(Reg(13))));
    f.set(Reg(12), Value::Float(r12));
    // node 12: FloatRound
    f.charge()?;
    let r11: i64 = rt::round_to_int(r12);
    f.set(Reg(11), Value::Int(r11));
    // node 7: IntDiv
    f.charge()?;
    let r4: i64 = rt::int_div(r5, r11);
    f.set(Reg(4), Value::Int(r4));
    // node 6: set "p.int"
    f.charge()?;
    f.host_set(1, Value::Int(r4)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 15.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 15.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 15.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(7)), None, Some(BlockId(9))]))
}

/// Block 7, from node 17.
fn b7(f: &mut F<'_>) -> Step {
    // node 18: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(15)).map_err(|e| rt::at_node(18, e))?;
    // node 17: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(15))).map_err(|e| rt::at_node(17, e))?;
    // node 17: Copy
    f.charge()?;
    f.set(Reg(14), f.get(Reg(15)));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 19.
fn b8(f: &mut F<'_>) -> Step {
    // node 20: TransformInverse
    f.charge()?;
    let r16: Transform = Transform::IDENTITY.inverse();
    f.set(Reg(16), Value::Transform(r16));
    // node 19: set "p.transform"
    f.charge()?;
    f.host_set(3, Value::Transform(r16)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}

/// Block 9, from node 21.
fn b9(f: &mut F<'_>) -> Step {
    // node 25: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(25, e))?;
    // node 24: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(20));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
    let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(19), Value::Entity(r19));
    // node 23: EntityValid
    f.charge()?;
    let r18: bool = matches!(Value::Entity(r19), Value::Entity(Some(_)));
    f.set(Reg(18), Value::Bool(r18));
    // node 22: BoolNot
    f.charge()?;
    let r17: bool = !r18;
    f.set(Reg(17), Value::Bool(r17));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(if r17 { Some(BlockId(10)) } else { Some(BlockId(12)) })
}

/// Block 10, from node 26.
fn b10(f: &mut F<'_>) -> Step {
    // node 30: get "p.quat"
    f.charge()?;
    f.host_get(7, Reg(28)).map_err(|e| rt::at_node(30, e))?;
    // node 29: Break Quat
    f.charge()?;
    let r24: f64 = f64::from(f.quat(Reg(28)).x);
    f.set(Reg(24), Value::Float(r24));
    let r25: f64 = f64::from(f.quat(Reg(28)).y);
    f.set(Reg(25), Value::Float(r25));
    let r26: f64 = f64::from(f.quat(Reg(28)).z);
    f.set(Reg(26), Value::Float(r26));
    let r27: f64 = f64::from(f.quat(Reg(28)).w);
    f.set(Reg(27), Value::Float(r27));
    // node 28: FloatFloor
    f.charge()?;
    let r23: i64 = rt::floor_to_int(r26);
    f.set(Reg(23), Value::Int(r23));
    // node 27: IntMax
    f.charge()?;
    let r22: i64 = i64::max(r23, r23);
    f.set(Reg(22), Value::Int(r22));
    // node 26: call "fx.fail"
    f.charge()?;
    f.host_call(6, &[Value::Int(r22)], Some(Reg(21))).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}

/// Block 11, from node 31.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 12, from node 31.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(1, true, None)
}

/// Block 13, from node 32.
fn b13(f: &mut F<'_>) -> Step {
    // node 34: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(31)).map_err(|e| rt::at_node(34, e))?;
    // node 37: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(34)).map_err(|e| rt::at_node(37, e))?;
    // node 38: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(35)).map_err(|e| rt::at_node(38, e))?;
    // node 36: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(34));
    let a1 = f.entity(Reg(35));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(36, rt::arg_failed("probe::pick", "b", e)))?;
    let r33: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(33), Value::Entity(r33));
    // node 35: call "probe::pick", directly
    f.charge()?;
    let a0 = r33;
    let a1 = f.entity(Reg(35));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(35, rt::arg_failed("probe::pick", "b", e)))?;
    let r32: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(32), Value::Entity(r32));
    // node 33: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(31));
    let a1 = r32;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(33, rt::arg_failed("probe::pick", "b", e)))?;
    let r30: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(30), Value::Entity(r30));
    // node 25: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(25, e))?;
    // node 24: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(20));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
    let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(19), Value::Entity(r19));
    // node 23: EntityValid
    f.charge()?;
    let r18: bool = matches!(Value::Entity(r19), Value::Entity(Some(_)));
    f.set(Reg(18), Value::Bool(r18));
    // node 22: BoolNot
    f.charge()?;
    let r17: bool = !r18;
    f.set(Reg(17), Value::Bool(r17));
    // node 32: call "probe::tag", directly
    f.charge()?;
    let a0 = r30;
    let a1 = r17;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(32, rt::arg_failed("probe::tag", "e", e)))?;
    let r29: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(29), Value::Entity(r29));
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 39.
fn b14(f: &mut F<'_>) -> Step {
    // node 42: get "p.float"
    f.charge()?;
    f.host_get(10, Reg(38)).map_err(|e| rt::at_node(42, e))?;
    // node 43: get "p.float"
    f.charge()?;
    f.host_get(10, Reg(39)).map_err(|e| rt::at_node(43, e))?;
    // node 41: Ne
    f.charge()?;
    let r37: bool = f.float(Reg(38)) != f.float(Reg(39));
    f.set(Reg(37), Value::Bool(r37));
    // node 44: get "p.bool"
    f.charge()?;
    f.host_get(9, Reg(40)).map_err(|e| rt::at_node(44, e))?;
    // node 40: BoolAnd
    f.charge()?;
    let r36: bool = r37 && f.boolean(Reg(40));
    f.set(Reg(36), Value::Bool(r36));
    // node 39: set "p.bool"
    f.charge()?;
    f.host_set(9, Value::Bool(r36)).map_err(|e| rt::at_node(39, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(None)
}
