//! Graph `rand_179` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xf2b13241df809e29`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_179`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_179", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xf2b13241df809e29;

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
        19 => b19(f),
        20 => b20(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: FloatAbs
    f.charge()?;
    let r4: f64 = f64::abs(f.float(Reg(0)));
    f.set(Reg(4), Value::Float(r4));
    // node 8: Int to Float
    f.charge()?;
    let r21: f64 = f.float(Reg(1));
    f.set(Reg(21), Value::Float(r21));
    // node 8: Ne
    f.charge()?;
    let r3: bool = r4 != r21;
    f.set(Reg(3), Value::Bool(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(if r3 { Some(BlockId(2)) } else { Some(BlockId(7)) })
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 10.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 11.
fn b5(f: &mut F<'_>) -> Step {
    // node 11: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 12.
fn b6(f: &mut F<'_>) -> Step {
    // node 12: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 13.
fn b7(f: &mut F<'_>) -> Step {
    // node 13: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(5))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 8, from node 14.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 9, from node 14.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 10, from node 14.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 11, from node 14.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 12, from node 15.
fn b12(f: &mut F<'_>) -> Step {
    // node 16: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(6)).map_err(|e| rt::at_node(16, e))?;
    // node 15: call "fx.note"
    f.charge()?;
    f.host_call(1, &[f.get(Reg(6)), Value::Vec3(Vec3::new(0.5, 1.0, 1.0))], None).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(Some(BlockId(13)))
}

/// Block 13, from node 17.
fn b13(f: &mut F<'_>) -> Step {
    // node 17: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(7))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 18.
fn b14(f: &mut F<'_>) -> Step {
    // node 22: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(12)).map_err(|e| rt::at_node(23, e))?;
    // node 21: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(12));
    f.set(Reg(23), Value::Float(r23));
    // node 21: Vec2Scale
    f.charge()?;
    let r10: Vec2 = f.vec2(Reg(11)) * r23 as f32;
    f.set(Reg(10), Value::Vec2(r10));
    // node 20: Vec2Sub
    f.charge()?;
    let r9: Vec2 = r10 - r10;
    f.set(Reg(9), Value::Vec2(r9));
    // node 19: Vec2Scale
    f.charge()?;
    let r8: Vec2 = r9 * f.float(Reg(0)) as f32;
    f.set(Reg(8), Value::Vec2(r8));
    // node 18: set "p.vec2"
    f.charge()?;
    f.host_set(2, Value::Vec2(r8)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 24.
fn b15(f: &mut F<'_>) -> Step {
    // node 24: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(None)
}

/// Block 16, from node 25.
fn b16(f: &mut F<'_>) -> Step {
    // node 25: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(13))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(Some(BlockId(17)))
}

/// Block 17, from node 26.
fn b17(f: &mut F<'_>) -> Step {
    // node 27: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(15)).map_err(|e| rt::at_node(27, e))?;
    // node 26: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(15))).map_err(|e| rt::at_node(26, e))?;
    // node 26: Copy
    f.charge()?;
    f.set(Reg(14), f.get(Reg(15)));
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(Some(BlockId(18)))
}

/// Block 18, from node 28.
fn b18(f: &mut F<'_>) -> Step {
    // node 31: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(19)).map_err(|e| rt::at_node(31, e))?;
    // node 30: TransformInverse
    f.charge()?;
    let r18: Transform = f.transform(Reg(19)).inverse();
    f.set(Reg(18), Value::Transform(r18));
    // node 29: TransformMul
    f.charge()?;
    let r17: Transform = Transform { translation: Vec3::new(2.0, 10.0, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(2.0, 0.5, -1.0) }.mul_transform(&r18);
    f.set(Reg(17), Value::Transform(r17));
    // node 28: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Transform(r17)).map_err(|e| rt::at_node(28, e))?;
    // node 28: Copy
    f.charge()?;
    let r16: Transform = r17;
    f.set(Reg(16), Value::Transform(r16));
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(Some(BlockId(19)))
}

/// Block 19, from node 32.
fn b19(f: &mut F<'_>) -> Step {
    // node 32: emit "e0"
    f.charge()?;
    f.emit(2).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(19));
    f.charge()?;
    Ok(None)
}

/// Block 20, from node 33.
fn b20(f: &mut F<'_>) -> Step {
    // node 34: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(20)).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(20));
    f.charge()?;
    Ok(if f.boolean(Reg(20)) { None } else { None })
}
