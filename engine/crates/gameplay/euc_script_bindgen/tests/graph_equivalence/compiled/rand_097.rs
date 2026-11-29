//! Graph `rand_097` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x369f4d04d0fa03e5`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_097`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_097", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x369f4d04d0fa03e5;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 3, from node 5.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 4, from node 6.
fn b4(f: &mut F<'_>) -> Step {
    // node 6: set "p.int"
    f.charge()?;
    f.host_set(0, f.get(Reg(1))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 7.
fn b5(f: &mut F<'_>) -> Step {
    // node 11: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 10: call "fx.pick"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(7)), f.get(Reg(8)), Value::Vec3(Vec3::ZERO)], Some(Reg(6))).map_err(|e| rt::at_node(10, e))?;
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 13: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(12)), 0.5);
    let r9: Vec3 = wind.0;
    f.set(Reg(9), Value::Vec3(r9));
    let r10: f64 = wind.1;
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = wind.2;
    f.set(Reg(11), Value::Float(r11));
    // node 9: Vec3Scale
    f.charge()?;
    let r5: Vec3 = f.vec3(Reg(6)) * r11 as f32;
    f.set(Reg(5), Value::Vec3(r5));
    // node 17: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(15)).map_err(|e| rt::at_node(17, e))?;
    // node 16: QuatRotate
    f.charge()?;
    let r14: Vec3 = f.quat(Reg(15)).rotate(Vec3::ZERO);
    f.set(Reg(14), Value::Vec3(r14));
    // node 15: Int to Float
    f.charge()?;
    let r25: f64 = f.float(Reg(1));
    f.set(Reg(25), Value::Float(r25));
    // node 15: QuatFromAxisAngle
    f.charge()?;
    let r13: Quat = rt::quat_from_axis_angle(r14, r25 as f32);
    f.set(Reg(13), Value::Quat(r13));
    // node 8: Make Transform
    f.charge()?;
    let r4: Transform = Transform { translation: r5, rotation: r13, scale: Vec3::ZERO };
    f.set(Reg(4), Value::Transform(r4));
    // node 7: set "p.transform"
    f.charge()?;
    f.host_set(1, Value::Transform(r4)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 18.
fn b6(f: &mut F<'_>) -> Step {
    // node 18: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 19.
fn b7(f: &mut F<'_>) -> Step {
    // node 22: IntMin
    f.charge()?;
    let r19: i64 = i64::min(65536, f.int(Reg(1)));
    f.set(Reg(19), Value::Int(r19));
    // node 21: IntSub
    f.charge()?;
    let r18: i64 = i64::wrapping_sub(f.int(Reg(1)), r19);
    f.set(Reg(18), Value::Int(r18));
    // node 23: time
    f.charge()?;
    let r20: f64 = f.game_seconds();
    f.set(Reg(20), Value::Float(r20));
    let r21: i64 = f.tick();
    f.set(Reg(21), Value::Int(r21));
    // node 20: IntAdd
    f.charge()?;
    let r17: i64 = i64::wrapping_add(r18, r21);
    f.set(Reg(17), Value::Int(r17));
    // node 19: call "fx.fail"
    f.charge()?;
    f.host_call(6, &[Value::Int(r17)], Some(Reg(16))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
