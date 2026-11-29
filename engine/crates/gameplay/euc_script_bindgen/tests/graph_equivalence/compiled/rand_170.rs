//! Graph `rand_170` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1fb158a583dd7a7e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_170`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_170", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1fb158a583dd7a7e;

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
    // node 11: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Int to Float
    f.charge()?;
    let r41: f64 = f.float(Reg(1));
    f.set(Reg(41), Value::Float(r41));
    // node 10: QuatFromAxisAngle
    f.charge()?;
    let r8: Quat = rt::quat_from_axis_angle(f.vec3(Reg(9)), r41 as f32);
    f.set(Reg(8), Value::Quat(r8));
    // node 9: Break Quat
    f.charge()?;
    let r4: f64 = f64::from(r8.x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r8.y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r8.z);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(r8.w);
    f.set(Reg(7), Value::Float(r7));
    // node 14: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Int to Float
    f.charge()?;
    let r42: f64 = f.float(Reg(12));
    f.set(Reg(42), Value::Float(r42));
    // node 15: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    f.set(Reg(13), Value::Float(r13));
    let r14: i64 = f.tick();
    f.set(Reg(14), Value::Int(r14));
    // node 13: FloatLerp
    f.charge()?;
    let r11: f64 = rt::float_lerp(r5, r42, r13);
    f.set(Reg(11), Value::Float(r11));
    // node 17: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(16)).map_err(|e| rt::at_node(17, e))?;
    // node 18: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(17)).map_err(|e| rt::at_node(18, e))?;
    // node 16: Vec2Dot
    f.charge()?;
    let r15: f64 = f64::from(f.vec2(Reg(16)).dot(f.vec2(Reg(17))));
    f.set(Reg(15), Value::Float(r15));
    // node 12: FloatAdd
    f.charge()?;
    let r10: f64 = rt::float_add(r11, r15);
    f.set(Reg(10), Value::Float(r10));
    // node 8: Le
    f.charge()?;
    let r3: bool = r7 <= r10;
    f.set(Reg(3), Value::Bool(r3));
    // node 7: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    // node 15: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    f.set(Reg(13), Value::Float(r13));
    let r14: i64 = f.tick();
    f.set(Reg(14), Value::Int(r14));
    // node 19: call "fx.fail"
    f.charge()?;
    f.host_call(3, &[Value::Int(r14)], Some(Reg(18))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    // node 20: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 21.
fn b5(f: &mut F<'_>) -> Step {
    // node 21: call "fx.count"
    f.charge()?;
    f.host_call(5, &[], Some(Reg(19))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 22.
fn b6(f: &mut F<'_>) -> Step {
    // node 11: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 22: set "p.vec3"
    f.charge()?;
    f.host_set(6, f.get(Reg(9))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 23.
fn b7(f: &mut F<'_>) -> Step {
    // node 24: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(21)).map_err(|e| rt::at_node(24, e))?;
    // node 26: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(23)).map_err(|e| rt::at_node(26, e))?;
    // node 25: EntityValid
    f.charge()?;
    let r22: bool = matches!(f.get(Reg(23)), Value::Entity(Some(_)));
    f.set(Reg(22), Value::Bool(r22));
    // node 23: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(21));
    let a1 = r22;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(23, rt::arg_failed("probe::tag", "e", e)))?;
    let r20: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(20), Value::Entity(r20));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 27.
fn b8(f: &mut F<'_>) -> Step {
    // node 28: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(25)).map_err(|e| rt::at_node(28, e))?;
    // node 27: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(25))).map_err(|e| rt::at_node(27, e))?;
    // node 27: Copy
    f.charge()?;
    f.set(Reg(24), f.get(Reg(25)));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 29.
fn b9(f: &mut F<'_>) -> Step {
    // node 29: call "probe::twice"
    f.charge()?;
    f.host_call(9, &[], Some(Reg(26))).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 30.
fn b10(f: &mut F<'_>) -> Step {
    // node 31: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(28)).map_err(|e| rt::at_node(31, e))?;
    // node 35: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(33)).map_err(|e| rt::at_node(35, e))?;
    // node 36: time
    f.charge()?;
    let r34: f64 = f.game_seconds();
    f.set(Reg(34), Value::Float(r34));
    let r35: i64 = f.tick();
    f.set(Reg(35), Value::Int(r35));
    // node 34: Vec2Scale
    f.charge()?;
    let r32: Vec2 = f.vec2(Reg(33)) * r34 as f32;
    f.set(Reg(32), Value::Vec2(r32));
    // node 38: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(39)).map_err(|e| rt::at_node(38, e))?;
    // node 39: get "p.float"
    f.charge()?;
    f.host_get(11, Reg(40)).map_err(|e| rt::at_node(39, e))?;
    // node 37: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(39)), f.float(Reg(40)) as f32);
    let r36: Vec3 = wind.0;
    f.set(Reg(36), Value::Vec3(r36));
    let r37: f64 = wind.1;
    f.set(Reg(37), Value::Float(r37));
    let r38: f64 = wind.2;
    f.set(Reg(38), Value::Float(r38));
    // node 33: Vec2Scale
    f.charge()?;
    let r31: Vec2 = r32 * r38 as f32;
    f.set(Reg(31), Value::Vec2(r31));
    // node 32: Break Vec2
    f.charge()?;
    let r29: f64 = f64::from(r31.x);
    f.set(Reg(29), Value::Float(r29));
    let r30: f64 = f64::from(r31.y);
    f.set(Reg(30), Value::Float(r30));
    // node 30: call "fx.mix"
    f.charge()?;
    f.host_call(10, &[f.get(Reg(28)), Value::Float(r30)], Some(Reg(27))).map_err(|e| rt::at_node(30, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 40.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 12, from node 40.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 13, from node 40.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 14, from node 40.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 15, from node 41.
fn b15(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.do_once(2, false, None)
}

/// Block 16, from node 41.
fn b16(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    f.do_once(2, true, None)
}
