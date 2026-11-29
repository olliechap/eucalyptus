//! Graph `rand_029` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x925b83a0cdc86c03`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_029`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_029", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x925b83a0cdc86c03;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec3(Vec3::ZERO)).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    let r2: Vec3 = Vec3::ZERO;
    f.set(Reg(2), Value::Vec3(r2));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 5: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    // node 6: set "p.vec3"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: Break Vec4
    f.charge()?;
    let r4: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).z);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).w);
    f.set(Reg(7), Value::Float(r7));
    // node 8: Eq
    f.charge()?;
    let r3: bool = r7 == 0.0;
    f.set(Reg(3), Value::Bool(r3));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if r3 { Some(BlockId(4)) } else { Some(BlockId(6)) })
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 10: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 11.
fn b5(f: &mut F<'_>) -> Step {
    // node 12: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 11: set "p.int"
    f.charge()?;
    f.host_set(1, Value::Int(r9)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 13.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: Break Transform
    f.charge()?;
    let r11: Vec3 = Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }.translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }.rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }.scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 13: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Quat(r12)).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    let r10: Quat = r12;
    f.set(Reg(10), Value::Quat(r10));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 15.
fn b7(f: &mut F<'_>) -> Step {
    // node 15: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(-42.125)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 16.
fn b8(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(4, Reg(15)).map_err(|e| rt::at_node(17, e))?;
    // node 9: Break Vec4
    f.charge()?;
    let r4: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).z);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).w);
    f.set(Reg(7), Value::Float(r7));
    // node 19: Break Quat
    f.charge()?;
    let r17: f64 = f64::from(f.quat(Reg(10)).x);
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = f64::from(f.quat(Reg(10)).y);
    f.set(Reg(18), Value::Float(r18));
    let r19: f64 = f64::from(f.quat(Reg(10)).z);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(f.quat(Reg(10)).w);
    f.set(Reg(20), Value::Float(r20));
    // node 18: Le
    f.charge()?;
    let r16: bool = r7 <= r17;
    f.set(Reg(16), Value::Bool(r16));
    // node 16: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(15));
    let a1 = r16;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(16, rt::arg_failed("probe::tag", "e", e)))?;
    let r14: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(14), Value::Entity(r14));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 20.
fn b9(f: &mut F<'_>) -> Step {
    // node 20: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec4(Vec4::ZERO)).map_err(|e| rt::at_node(20, e))?;
    // node 20: Copy
    f.charge()?;
    let r21: Vec4 = Vec4::ZERO;
    f.set(Reg(21), Value::Vec4(r21));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 21.
fn b10(f: &mut F<'_>) -> Step {
    // node 21: set "p.vec3"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
