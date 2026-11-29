//! Graph `rand_047` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc0dda2ee281978f5`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_047`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_047", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc0dda2ee281978f5;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(6));
    let a1 = f.entity(Reg(6));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = r5;
    let a1 = f.entity(Reg(7));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(4), Value::Entity(r4));
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = r4;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(3), Value::Entity(r3));
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(4, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(16, e))?;
    // node 14: QuatSlerp
    f.charge()?;
    let r10: Quat = f.quat(Reg(11)).slerp(Quat::IDENTITY, f.float(Reg(12)) as f32);
    f.set(Reg(10), Value::Quat(r10));
    // node 13: QuatMul
    f.charge()?;
    let r9: Quat = r10 * r10;
    f.set(Reg(9), Value::Quat(r9));
    // node 12: call "probe::turn", directly
    f.charge()?;
    let a0 = r9;
    let a1 = Vec3::new(0.5, 1.0, 0.5);
    f.direct_call();
    let r8: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(8), Value::Vec3(r8));
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r8)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 17.
fn b2(f: &mut F<'_>) -> Step {
    // node 17: set "p.int"
    f.charge()?;
    f.host_set(6, f.get(Reg(1))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 18.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(7)))
}

/// Block 4, from node 18.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(7)))
}

/// Block 5, from node 18.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(7)))
}

/// Block 6, from node 18.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(7)))
}

/// Block 7, from node 19.
fn b7(f: &mut F<'_>) -> Step {
    // node 22: Vec4Add
    f.charge()?;
    let r18: Vec4 = Vec4::new(-1.0, 10.0, 0.0, -1.0) + Vec4::new(0.5, 2.0, 0.5, 2.0);
    f.set(Reg(18), Value::Vec4(r18));
    // node 21: Break Vec4
    f.charge()?;
    let r14: f64 = f64::from(r18.x);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(r18.y);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(r18.z);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(r18.w);
    f.set(Reg(17), Value::Float(r17));
    // node 20: Ge
    f.charge()?;
    let r13: bool = -42.125 >= r16;
    f.set(Reg(13), Value::Bool(r13));
    // node 19: set "p.bool"
    f.charge()?;
    f.host_set(7, Value::Bool(r13)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 23.
fn b8(f: &mut F<'_>) -> Step {
    // node 27: get "p.quat"
    f.charge()?;
    f.host_get(4, Reg(22)).map_err(|e| rt::at_node(27, e))?;
    // node 28: get "p.quat"
    f.charge()?;
    f.host_get(4, Reg(23)).map_err(|e| rt::at_node(28, e))?;
    // node 26: QuatMul
    f.charge()?;
    let r21: Quat = f.quat(Reg(22)) * f.quat(Reg(23));
    f.set(Reg(21), Value::Quat(r21));
    // node 25: QuatInverse
    f.charge()?;
    let r20: Quat = r21.inverse();
    f.set(Reg(20), Value::Quat(r20));
    // node 30: Vec4Length
    f.charge()?;
    let r25: f64 = f64::from(Vec4::new(-3.25, 0.5, 10.0, 1.0).length());
    f.set(Reg(25), Value::Float(r25));
    // node 22: Vec4Add
    f.charge()?;
    let r18: Vec4 = Vec4::new(-1.0, 10.0, 0.0, -1.0) + Vec4::new(0.5, 2.0, 0.5, 2.0);
    f.set(Reg(18), Value::Vec4(r18));
    // node 21: Break Vec4
    f.charge()?;
    let r14: f64 = f64::from(r18.x);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(r18.y);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(r18.z);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(r18.w);
    f.set(Reg(17), Value::Float(r17));
    // node 31: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(26)).map_err(|e| rt::at_node(31, e))?;
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(16, e))?;
    // node 29: Make Quat
    f.charge()?;
    let r24: Quat = rt::quat_make(r25 as f32, r17 as f32, f.float(Reg(26)) as f32, f.float(Reg(12)) as f32);
    f.set(Reg(24), Value::Quat(r24));
    // node 24: QuatMul
    f.charge()?;
    let r19: Quat = r20 * r24;
    f.set(Reg(19), Value::Quat(r19));
    // node 23: set "p.quat"
    f.charge()?;
    f.host_set(4, Value::Quat(r19)).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 32.
fn b9(f: &mut F<'_>) -> Step {
    // node 32: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 33.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(11)), Some(BlockId(12))]))
}

/// Block 11, from node 34.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.delay(1, f.int(Reg(1)), None)
}

/// Block 12, from node 35.
fn b12(f: &mut F<'_>) -> Step {
    // node 35: set "p.int"
    f.charge()?;
    f.host_set(6, f.get(Reg(1))).map_err(|e| rt::at_node(35, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(None)
}

/// Block 13, from node 36.
fn b13(f: &mut F<'_>) -> Step {
    // node 37: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(28)).map_err(|e| rt::at_node(37, e))?;
    // node 36: call "fx.fail"
    f.charge()?;
    f.host_call(8, &[f.get(Reg(28))], Some(Reg(27))).map_err(|e| rt::at_node(36, e))?;
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 38.
fn b14(f: &mut F<'_>) -> Step {
    // node 41: time
    f.charge()?;
    let r32: f64 = f.game_seconds();
    f.set(Reg(32), Value::Float(r32));
    let r33: i64 = f.tick();
    f.set(Reg(33), Value::Int(r33));
    // node 40: IntMax
    f.charge()?;
    let r31: i64 = i64::max(r33, r33);
    f.set(Reg(31), Value::Int(r31));
    // node 39: IntDiv
    f.charge()?;
    let r30: i64 = rt::int_div(r31, 65536);
    f.set(Reg(30), Value::Int(r30));
    // node 38: call "fx.fail"
    f.charge()?;
    f.host_call(8, &[Value::Int(r30)], Some(Reg(29))).map_err(|e| rt::at_node(38, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(None)
}
