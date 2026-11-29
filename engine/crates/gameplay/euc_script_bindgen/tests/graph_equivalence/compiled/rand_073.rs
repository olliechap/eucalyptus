//! Graph `rand_073` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcf53b449e2b62fc5`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_073`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_073", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcf53b449e2b62fc5;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 9: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 10: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 8: FloatDiv
    f.charge()?;
    let r6: f64 = rt::float_div(r7, r9);
    f.set(Reg(6), Value::Float(r6));
    // node 11: Int to Float
    f.charge()?;
    let r24: f64 = rt::widen(r10);
    f.set(Reg(24), Value::Float(r24));
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(12)).map_err(|e| rt::at_node(12, e))?;
    // node 11: call "probe::weigh", directly
    f.charge()?;
    let a0 = r24;
    let a1 = f.int(Reg(12));
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
    let r11: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(11), Value::Float(r11));
    // node 13: Int to Float
    f.charge()?;
    let r25: f64 = f.float(Reg(1));
    f.set(Reg(25), Value::Float(r25));
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(14, e))?;
    // node 13: FloatMax
    f.charge()?;
    let r13: f64 = rt::float_max(r25, f.float(Reg(14)));
    f.set(Reg(13), Value::Float(r13));
    // node 7: MakeVec3
    f.charge()?;
    let r5: Vec3 = Vec3::new(r6 as f32, r11 as f32, r13 as f32);
    f.set(Reg(5), Value::Vec3(r5));
    // node 6: QuatRotate
    f.charge()?;
    let r4: Vec3 = Quat::IDENTITY.rotate(r5);
    f.set(Reg(4), Value::Vec3(r4));
    // node 4: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(3)), Value::Vec3(r4)], None).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 15.
fn b1(f: &mut F<'_>) -> Step {
    // node 15: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 2, from node 16.
fn b2(f: &mut F<'_>) -> Step {
    // node 19: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(17)).map_err(|e| rt::at_node(19, e))?;
    // node 18: Vec4Add
    f.charge()?;
    let r16: Vec4 = Vec4::new(10.0, -3.25, 10.0, 0.125) + f.vec4(Reg(17));
    f.set(Reg(16), Value::Vec4(r16));
    // node 9: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 10: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 8: FloatDiv
    f.charge()?;
    let r6: f64 = rt::float_div(r7, r9);
    f.set(Reg(6), Value::Float(r6));
    // node 20: FloatMax
    f.charge()?;
    let r18: f64 = rt::float_max(r6, f.float(Reg(0)));
    f.set(Reg(18), Value::Float(r18));
    // node 17: Vec4Scale
    f.charge()?;
    let r15: Vec4 = r16 * r18 as f32;
    f.set(Reg(15), Value::Vec4(r15));
    // node 16: set "p.vec4"
    f.charge()?;
    f.host_set(5, Value::Vec4(r15)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 21.
fn b3(f: &mut F<'_>) -> Step {
    // node 21: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 4, from node 22.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(8)))
}

/// Block 5, from node 22.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(8)))
}

/// Block 6, from node 22.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(8)))
}

/// Block 7, from node 22.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(8)))
}

/// Block 8, from node 23.
fn b8(f: &mut F<'_>) -> Step {
    // node 25: get "p.transform"
    f.charge()?;
    f.host_get(7, Reg(22)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Break Transform
    f.charge()?;
    let r19: Vec3 = f.transform(Reg(22)).translation;
    f.set(Reg(19), Value::Vec3(r19));
    let r20: Quat = f.transform(Reg(22)).rotation;
    f.set(Reg(20), Value::Quat(r20));
    let r21: Vec3 = f.transform(Reg(22)).scale;
    f.set(Reg(21), Value::Vec3(r21));
    // node 23: set "p.quat"
    f.charge()?;
    f.host_set(6, Value::Quat(r20)).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
