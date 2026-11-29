//! Graph `rand_069` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xf893aa6432d87439`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_069`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_069", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xf893aa6432d87439;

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
    // node 9: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(6)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 8: Make Transform
    f.charge()?;
    let r5: Transform = Transform { translation: f.vec3(Reg(6)), rotation: f.quat(Reg(7)), scale: f.vec3(Reg(8)) };
    f.set(Reg(5), Value::Transform(r5));
    // node 13: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Make Vec2
    f.charge()?;
    let r9: Vec2 = Vec2::new(f.float(Reg(10)) as f32, f.float(Reg(10)) as f32);
    f.set(Reg(9), Value::Vec2(r9));
    // node 15: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(15, e))?;
    // node 16: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    f.set(Reg(13), Value::Float(r13));
    let r14: i64 = f.tick();
    f.set(Reg(14), Value::Int(r14));
    // node 14: Vec4Scale
    f.charge()?;
    let r11: Vec4 = f.vec4(Reg(12)) * r13 as f32;
    f.set(Reg(11), Value::Vec4(r11));
    // node 17: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(1));
    f.set(Reg(30), Value::Float(r30));
    // node 18: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    f.set(Reg(16), Value::Float(r16));
    let r17: i64 = f.tick();
    f.set(Reg(17), Value::Int(r17));
    // node 17: FloatDiv
    f.charge()?;
    let r15: f64 = rt::float_div(r30, r16);
    f.set(Reg(15), Value::Float(r15));
    // node 7: call "probe::place", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r9;
    let a2 = r11;
    let a3 = r15;
    f.direct_call();
    let r4: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(4), Value::Transform(r4));
    // node 6: TransformInverse
    f.charge()?;
    let r3: Transform = r4.inverse();
    f.set(Reg(3), Value::Transform(r3));
    // node 5: set "p.transform"
    f.charge()?;
    f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 1, from node 19.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 19.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    // node 21: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 20: call "fx.mix"
    f.charge()?;
    f.host_call(6, &[Value::Int(r20), Value::Float(0.0)], Some(Reg(18))).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 22.
fn b6(f: &mut F<'_>) -> Step {
    // node 22: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 23.
fn b7(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    f.set(Reg(13), Value::Float(r13));
    let r14: i64 = f.tick();
    f.set(Reg(14), Value::Int(r14));
    // node 27: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(28)).map_err(|e| rt::at_node(27, e))?;
    // node 21: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 26: Int to Float
    f.charge()?;
    let r32: f64 = rt::widen(r20);
    f.set(Reg(32), Value::Float(r32));
    // node 26: Vec4Scale
    f.charge()?;
    let r27: Vec4 = f.vec4(Reg(28)) * r32 as f32;
    f.set(Reg(27), Value::Vec4(r27));
    // node 28: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(29)).map_err(|e| rt::at_node(28, e))?;
    // node 25: Vec4Sub
    f.charge()?;
    let r26: Vec4 = r27 - f.vec4(Reg(29));
    f.set(Reg(26), Value::Vec4(r26));
    // node 24: Break Vec4
    f.charge()?;
    let r22: f64 = f64::from(r26.x);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(r26.y);
    f.set(Reg(23), Value::Float(r23));
    let r24: f64 = f64::from(r26.z);
    f.set(Reg(24), Value::Float(r24));
    let r25: f64 = f64::from(r26.w);
    f.set(Reg(25), Value::Float(r25));
    // node 23: call "fx.mix"
    f.charge()?;
    f.host_call(6, &[Value::Int(r14), Value::Float(r22)], Some(Reg(21))).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
