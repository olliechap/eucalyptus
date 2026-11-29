//! Graph `rand_142` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfe25e6aba548a774`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_142`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_142", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfe25e6aba548a774;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 5: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(Vec4::new(1.0, -3.25, -1.0, 1.0))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 6.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 6.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 7.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(7)), Some(BlockId(10)), Some(BlockId(13))]))
}

/// Block 7, from node 8.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(9)))
}

/// Block 8, from node 8.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(9)))
}

/// Block 9, from node 9.
fn b9(f: &mut F<'_>) -> Step {
    // node 12: IntMax
    f.charge()?;
    let r4: i64 = i64::max(f.int(Reg(1)), 300);
    f.set(Reg(4), Value::Int(r4));
    // node 11: Int to Float
    f.charge()?;
    let r18: f64 = rt::widen(r4);
    f.set(Reg(18), Value::Float(r18));
    // node 11: FloatFloor
    f.charge()?;
    let r3: i64 = rt::floor_to_int(r18);
    f.set(Reg(3), Value::Int(r3));
    // node 10: IntRem
    f.charge()?;
    let r2: i64 = rt::int_rem(i64::MIN, r3);
    f.set(Reg(2), Value::Int(r2));
    f.end_block(BlockId(9));
    f.charge()?;
    f.delay(2, r2, None)
}

/// Block 10, from node 13.
fn b10(f: &mut F<'_>) -> Step {
    // node 13: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 14.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(3, false, None)
}

/// Block 12, from node 14.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(3, true, None)
}

/// Block 13, from node 15.
fn b13(f: &mut F<'_>) -> Step {
    // node 15: call "fx.count"
    f.charge()?;
    f.host_call(1, &[], Some(Reg(5))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 16.
fn b14(f: &mut F<'_>) -> Step {
    // node 17: TransformInverse
    f.charge()?;
    let r6: Transform = Transform { translation: Vec3::new(0.0, -3.25, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, 2.0, -1.0) }.inverse();
    f.set(Reg(6), Value::Transform(r6));
    // node 16: set "p.transform"
    f.charge()?;
    f.host_set(2, Value::Transform(r6)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(None)
}

/// Block 15, from node 18.
fn b15(f: &mut F<'_>) -> Step {
    // node 19: Break Transform
    f.charge()?;
    let r7: Vec3 = Transform::IDENTITY.translation;
    f.set(Reg(7), Value::Vec3(r7));
    let r8: Quat = Transform::IDENTITY.rotation;
    f.set(Reg(8), Value::Quat(r8));
    let r9: Vec3 = Transform::IDENTITY.scale;
    f.set(Reg(9), Value::Vec3(r9));
    // node 18: set "p.quat"
    f.charge()?;
    f.host_set(3, Value::Quat(r8)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(Some(BlockId(16)))
}

/// Block 16, from node 20.
fn b16(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(17)), None]))
}

/// Block 17, from node 21.
fn b17(f: &mut F<'_>) -> Step {
    // node 25: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(13)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Vec4Length
    f.charge()?;
    let r12: f64 = f64::from(f.vec4(Reg(13)).length());
    f.set(Reg(12), Value::Float(r12));
    // node 23: FloatLerp
    f.charge()?;
    let r11: f64 = rt::float_lerp(r12, f.float(Reg(0)), -3.75);
    f.set(Reg(11), Value::Float(r11));
    // node 26: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(26, e))?;
    // node 22: Lt
    f.charge()?;
    let r10: bool = r11 < f.float(Reg(14));
    f.set(Reg(10), Value::Bool(r10));
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(if r10 { None } else { None })
}
