//! Graph `rand_108` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x77bc98fd3ca8759d`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_108`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_108", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x77bc98fd3ca8759d;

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
    // node 11: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 10: TransformInverse
    f.charge()?;
    let r6: Transform = f.transform(Reg(7)).inverse();
    f.set(Reg(6), Value::Transform(r6));
    // node 9: TransformMul
    f.charge()?;
    let r5: Transform = r6.mul_transform(&r6);
    f.set(Reg(5), Value::Transform(r5));
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 13: Vec3Scale
    f.charge()?;
    let r9: Vec3 = f.vec3(Reg(10)) * f.float(Reg(11)) as f32;
    f.set(Reg(9), Value::Vec3(r9));
    // node 12: Vec3Add
    f.charge()?;
    let r8: Vec3 = Vec3::new(0.125, 0.5, 2.0) + r9;
    f.set(Reg(8), Value::Vec3(r8));
    // node 8: TransformPoint
    f.charge()?;
    let r4: Vec3 = r5.transform_point(r8);
    f.set(Reg(4), Value::Vec3(r4));
    // node 7: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r4)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 16.
fn b3(f: &mut F<'_>) -> Step {
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 18: Break Vec2
    f.charge()?;
    let r13: f64 = f64::from(Vec2::new(0.5, 0.125).x);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(Vec2::new(0.5, 0.125).y);
    f.set(Reg(14), Value::Float(r14));
    // node 17: Lt
    f.charge()?;
    let r12: bool = f.float(Reg(11)) < r13;
    f.set(Reg(12), Value::Bool(r12));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if r12 { None } else { None })
}

/// Block 4, from node 19.
fn b4(f: &mut F<'_>) -> Step {
    // node 20: IntDiv
    f.charge()?;
    let r15: i64 = rt::int_div(f.int(Reg(1)), f.int(Reg(1)));
    f.set(Reg(15), Value::Int(r15));
    // node 19: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(r15)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 5, from node 21.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(9)))
}

/// Block 6, from node 21.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(9)))
}

/// Block 7, from node 21.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(9)))
}

/// Block 8, from node 21.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(9)))
}

/// Block 9, from node 22.
fn b9(f: &mut F<'_>) -> Step {
    // node 22: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 23.
fn b10(f: &mut F<'_>) -> Step {
    // node 23: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 24.
fn b11(f: &mut F<'_>) -> Step {
    // node 24: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(1234.5678)).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(Some(BlockId(13)))
}

/// Block 12, from node 25.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(2, false, None)
}

/// Block 13, from node 25.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(2, true, None)
}

/// Block 14, from node 26.
fn b14(f: &mut F<'_>) -> Step {
    // node 29: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(22)).map_err(|e| rt::at_node(29, e))?;
    // node 28: Break Transform
    f.charge()?;
    let r19: Vec3 = f.transform(Reg(22)).translation;
    f.set(Reg(19), Value::Vec3(r19));
    let r20: Quat = f.transform(Reg(22)).rotation;
    f.set(Reg(20), Value::Quat(r20));
    let r21: Vec3 = f.transform(Reg(22)).scale;
    f.set(Reg(21), Value::Vec3(r21));
    // node 31: get "p.vec2"
    f.charge()?;
    f.host_get(5, Reg(24)).map_err(|e| rt::at_node(31, e))?;
    // node 30: Vec2Dot
    f.charge()?;
    let r23: f64 = f64::from(f.vec2(Reg(24)).dot(f.vec2(Reg(24))));
    f.set(Reg(23), Value::Float(r23));
    // node 27: wind
    f.charge()?;
    let wind = f.wind(r19, r23 as f32);
    let r16: Vec3 = wind.0;
    f.set(Reg(16), Value::Vec3(r16));
    let r17: f64 = wind.1;
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = wind.2;
    f.set(Reg(18), Value::Float(r18));
    // node 26: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(r17)).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 32.
fn b15(f: &mut F<'_>) -> Step {
    // node 18: Break Vec2
    f.charge()?;
    let r13: f64 = f64::from(Vec2::new(0.5, 0.125).x);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(Vec2::new(0.5, 0.125).y);
    f.set(Reg(14), Value::Float(r14));
    // node 32: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(r14)).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(Some(BlockId(16)))
}

/// Block 16, from node 33.
fn b16(f: &mut F<'_>) -> Step {
    // node 34: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(26)).map_err(|e| rt::at_node(34, e))?;
    // node 33: call "fx.fail"
    f.charge()?;
    f.host_call(6, &[f.get(Reg(26))], Some(Reg(25))).map_err(|e| rt::at_node(33, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(Some(BlockId(17)))
}

/// Block 17, from node 35.
fn b17(f: &mut F<'_>) -> Step {
    // node 36: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(28)).map_err(|e| rt::at_node(36, e))?;
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 18: Break Vec2
    f.charge()?;
    let r13: f64 = f64::from(Vec2::new(0.5, 0.125).x);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(Vec2::new(0.5, 0.125).y);
    f.set(Reg(14), Value::Float(r14));
    // node 17: Lt
    f.charge()?;
    let r12: bool = f.float(Reg(11)) < r13;
    f.set(Reg(12), Value::Bool(r12));
    // node 38: BoolNot
    f.charge()?;
    let r30: bool = !r12;
    f.set(Reg(30), Value::Bool(r30));
    // node 37: BoolXor
    f.charge()?;
    let r29: bool = r12 ^ r30;
    f.set(Reg(29), Value::Bool(r29));
    // node 35: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(28));
    let a1 = r29;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(35, rt::arg_failed("probe::tag", "e", e)))?;
    let r27: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(27), Value::Entity(r27));
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(None)
}

/// Block 18, from node 39.
fn b18(f: &mut F<'_>) -> Step {
    // node 39: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
