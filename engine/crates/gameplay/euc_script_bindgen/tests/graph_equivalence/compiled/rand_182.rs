//! Graph `rand_182` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdbae3bcc1482898b`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_182`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_182", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdbae3bcc1482898b;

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
    // node 5: Break Transform
    f.charge()?;
    let r2: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.translation;
    f.set(Reg(2), Value::Vec3(r2));
    let r3: Quat = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.rotation;
    f.set(Reg(3), Value::Quat(r3));
    let r4: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.scale;
    f.set(Reg(4), Value::Vec3(r4));
    // node 4: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 5: Break Transform
    f.charge()?;
    let r2: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.translation;
    f.set(Reg(2), Value::Vec3(r2));
    let r3: Quat = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.rotation;
    f.set(Reg(3), Value::Quat(r3));
    let r4: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.scale;
    f.set(Reg(4), Value::Vec3(r4));
    // node 6: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 7: call "fx.fail"
    f.charge()?;
    f.host_call(2, &[Value::Int(1)], Some(Reg(5))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if false { None } else { Some(BlockId(4)) })
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), Some(BlockId(6))]))
}

/// Block 5, from node 10.
fn b5(f: &mut F<'_>) -> Step {
    // node 10: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 11.
fn b6(f: &mut F<'_>) -> Step {
    // node 12: Int to Float
    f.charge()?;
    let r21: f64 = f.float(Reg(5));
    f.set(Reg(21), Value::Float(r21));
    // node 12: Int to Float
    f.charge()?;
    let r22: f64 = f.float(Reg(1));
    f.set(Reg(22), Value::Float(r22));
    // node 12: FloatMul
    f.charge()?;
    let r6: f64 = rt::float_mul(r21, r22);
    f.set(Reg(6), Value::Float(r6));
    // node 11: set "p.float"
    f.charge()?;
    f.host_set(3, Value::Float(r6)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 13.
fn b7(f: &mut F<'_>) -> Step {
    // node 13: set "p.float"
    f.charge()?;
    f.host_set(3, Value::Float(0.0)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 14.
fn b8(f: &mut F<'_>) -> Step {
    // node 18: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 17: IntMin
    f.charge()?;
    let r9: i64 = i64::min(f.int(Reg(5)), r11);
    f.set(Reg(9), Value::Int(r9));
    // node 16: IntRem
    f.charge()?;
    let r8: i64 = rt::int_rem(f.int(Reg(5)), r9);
    f.set(Reg(8), Value::Int(r8));
    // node 20: IntAdd
    f.charge()?;
    let r13: i64 = i64::wrapping_add(r8, 65536);
    f.set(Reg(13), Value::Int(r13));
    // node 22: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    f.set(Reg(15), Value::Float(r15));
    let r16: i64 = f.tick();
    f.set(Reg(16), Value::Int(r16));
    // node 21: IntSub
    f.charge()?;
    let r14: i64 = i64::wrapping_sub(r16, 300);
    f.set(Reg(14), Value::Int(r14));
    // node 19: IntMin
    f.charge()?;
    let r12: i64 = i64::min(r13, r14);
    f.set(Reg(12), Value::Int(r12));
    // node 15: IntSub
    f.charge()?;
    let r7: i64 = i64::wrapping_sub(r8, r12);
    f.set(Reg(7), Value::Int(r7));
    f.end_block(BlockId(8));
    f.charge()?;
    f.delay(0, r7, None)
}
