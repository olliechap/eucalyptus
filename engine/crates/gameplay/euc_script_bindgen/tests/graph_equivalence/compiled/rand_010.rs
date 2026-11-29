//! Graph `rand_010` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x900a5554127f72f0`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_010`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_010", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x900a5554127f72f0;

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

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(if true { Some(BlockId(1)) } else { Some(BlockId(2)) })
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Vec2(Vec2::new(1.0, 1.0))).map_err(|e| rt::at_node(7, e))?;
    // node 7: Copy
    f.charge()?;
    let r3: Vec2 = Vec2::new(1.0, 1.0);
    f.set(Reg(3), Value::Vec2(r3));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 11: IntMax
    f.charge()?;
    let r6: i64 = i64::max(f.int(Reg(7)), f.int(Reg(8)));
    f.set(Reg(6), Value::Int(r6));
    // node 10: Int to Float
    f.charge()?;
    let r34: f64 = rt::widen(r6);
    f.set(Reg(34), Value::Float(r34));
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 14: call "probe::ratio", directly
    f.charge()?;
    let a0 = 0;
    let a1 = f.int(Reg(10));
    f.direct_call();
    let r9: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(14, rt::failed("probe::ratio", e)))?;
    f.set(Reg(9), Value::Float(r9));
    // node 10: FloatMax
    f.charge()?;
    let r5: f64 = rt::float_max(r34, r9);
    f.set(Reg(5), Value::Float(r5));
    // node 9: FloatDiv
    f.charge()?;
    let r4: f64 = rt::float_div(0.1, r5);
    f.set(Reg(4), Value::Float(r4));
    // node 8: set "p.float"
    f.charge()?;
    f.host_set(0, Value::Float(r4)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 16.
fn b3(f: &mut F<'_>) -> Step {
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 16: Int to Float
    f.charge()?;
    let r36: f64 = f.float(Reg(10));
    f.set(Reg(36), Value::Float(r36));
    // node 16: set "p.float"
    f.charge()?;
    f.host_set(0, Value::Float(r36)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 17.
fn b4(f: &mut F<'_>) -> Step {
    // node 19: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(19, e))?;
    // node 18: Break Transform
    f.charge()?;
    let r11: Vec3 = f.transform(Reg(14)).translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = f.transform(Reg(14)).rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = f.transform(Reg(14)).scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 17: set "p.quat"
    f.charge()?;
    f.host_set(3, Value::Quat(r12)).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    // node 24: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(19)).map_err(|e| rt::at_node(24, e))?;
    // node 25: get "p.vec2"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(25, e))?;
    // node 23: Vec2Sub
    f.charge()?;
    let r18: Vec2 = f.vec2(Reg(19)) - f.vec2(Reg(20));
    f.set(Reg(18), Value::Vec2(r18));
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 22: Int to Float
    f.charge()?;
    let r37: f64 = f.float(Reg(8));
    f.set(Reg(37), Value::Float(r37));
    // node 22: Vec2Scale
    f.charge()?;
    let r17: Vec2 = r18 * r37 as f32;
    f.set(Reg(17), Value::Vec2(r17));
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 11: IntMax
    f.charge()?;
    let r6: i64 = i64::max(f.int(Reg(7)), f.int(Reg(8)));
    f.set(Reg(6), Value::Int(r6));
    // node 28: time
    f.charge()?;
    let r23: f64 = f.game_seconds();
    f.set(Reg(23), Value::Float(r23));
    let r24: i64 = f.tick();
    f.set(Reg(24), Value::Int(r24));
    // node 27: call "probe::scaled", directly
    f.charge()?;
    let a0 = r6;
    let a1 = r23;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(27, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r22: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(22), Value::Float(r22));
    // node 30: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(26)).map_err(|e| rt::at_node(30, e))?;
    // node 29: Vec3Dot
    f.charge()?;
    let r25: f64 = f64::from(f.vec3(Reg(26)).dot(Vec3::ZERO));
    f.set(Reg(25), Value::Float(r25));
    // node 26: Make Vec2
    f.charge()?;
    let r21: Vec2 = Vec2::new(r22 as f32, r25 as f32);
    f.set(Reg(21), Value::Vec2(r21));
    // node 21: Vec2Sub
    f.charge()?;
    let r16: Vec2 = r17 - r21;
    f.set(Reg(16), Value::Vec2(r16));
    // node 20: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Vec2(r16)).map_err(|e| rt::at_node(20, e))?;
    // node 20: Copy
    f.charge()?;
    let r15: Vec2 = r16;
    f.set(Reg(15), Value::Vec2(r15));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 31.
fn b6(f: &mut F<'_>) -> Step {
    // node 31: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 32.
fn b7(f: &mut F<'_>) -> Step {
    // node 32: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 33.
fn b8(f: &mut F<'_>) -> Step {
    // node 35: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(30)).map_err(|e| rt::at_node(35, e))?;
    // node 34: Break Transform
    f.charge()?;
    let r27: Vec3 = f.transform(Reg(30)).translation;
    f.set(Reg(27), Value::Vec3(r27));
    let r28: Quat = f.transform(Reg(30)).rotation;
    f.set(Reg(28), Value::Quat(r28));
    let r29: Vec3 = f.transform(Reg(30)).scale;
    f.set(Reg(29), Value::Vec3(r29));
    // node 33: set "p.quat"
    f.charge()?;
    f.host_set(3, Value::Quat(r28)).map_err(|e| rt::at_node(33, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
