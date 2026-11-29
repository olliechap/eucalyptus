//! Graph `rand_122` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc9d6d76471c80ee9`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_122`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_122", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc9d6d76471c80ee9;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: IntMax
    f.charge()?;
    let r5: i64 = i64::max(f.int(Reg(1)), 0);
    f.set(Reg(5), Value::Int(r5));
    // node 10: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 9: IntMax
    f.charge()?;
    let r6: i64 = i64::max(f.int(Reg(7)), r9);
    f.set(Reg(6), Value::Int(r6));
    // node 7: call "probe::ratio", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r6;
    f.direct_call();
    let r4: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(7, rt::failed("probe::ratio", e)))?;
    f.set(Reg(4), Value::Float(r4));
    // node 13: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Vec2Length
    f.charge()?;
    let r10: f64 = f64::from(f.vec2(Reg(11)).length());
    f.set(Reg(10), Value::Float(r10));
    // node 6: Eq
    f.charge()?;
    let r3: bool = r4 == r10;
    f.set(Reg(3), Value::Bool(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(if r3 { Some(BlockId(1)) } else { Some(BlockId(1)) })
}

/// Block 1, from node 14.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 2, from node 14.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, None)
}

/// Block 3, from node 15.
fn b3(f: &mut F<'_>) -> Step {
    // node 10: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 9: IntMax
    f.charge()?;
    let r6: i64 = i64::max(f.int(Reg(7)), r9);
    f.set(Reg(6), Value::Int(r6));
    // node 15: call "fx.fail"
    f.charge()?;
    f.host_call(1, &[Value::Int(r6)], Some(Reg(12))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 16.
fn b4(f: &mut F<'_>) -> Step {
    // node 16: call "probe::twice"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(13))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 17.
fn b5(f: &mut F<'_>) -> Step {
    // node 18: Vec4Length
    f.charge()?;
    let r15: f64 = f64::from(Vec4::new(-3.25, 0.0, 0.125, -1.0).length());
    f.set(Reg(15), Value::Float(r15));
    // node 17: call "fx.wrong"
    f.charge()?;
    f.host_call(3, &[Value::Float(r15)], Some(Reg(14))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 19.
fn b6(f: &mut F<'_>) -> Step {
    // node 19: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 20.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(9)))
}

/// Block 8, from node 20.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(9)))
}

/// Block 9, from node 21.
fn b9(f: &mut F<'_>) -> Step {
    // node 25: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(21)).map_err(|e| rt::at_node(25, e))?;
    // node 24: QuatSlerp
    f.charge()?;
    let r20: Quat = Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.slerp(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, f.float(Reg(21)) as f32);
    f.set(Reg(20), Value::Quat(r20));
    // node 23: QuatToEuler
    f.charge()?;
    let r19: Vec3 = rt::quat_to_euler(r20);
    f.set(Reg(19), Value::Vec3(r19));
    // node 10: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 9: IntMax
    f.charge()?;
    let r6: i64 = i64::max(f.int(Reg(7)), r9);
    f.set(Reg(6), Value::Int(r6));
    // node 22: Int to Float
    f.charge()?;
    let r35: f64 = rt::widen(r6);
    f.set(Reg(35), Value::Float(r35));
    // node 22: wind
    f.charge()?;
    let wind = f.wind(r19, r35 as f32);
    let r16: Vec3 = wind.0;
    f.set(Reg(16), Value::Vec3(r16));
    let r17: f64 = wind.1;
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = wind.2;
    f.set(Reg(18), Value::Float(r18));
    // node 21: set "p.vec3"
    f.charge()?;
    f.host_set(4, Value::Vec3(r16)).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 26.
fn b10(f: &mut F<'_>) -> Step {
    // node 30: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(26)).map_err(|e| rt::at_node(30, e))?;
    // node 31: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(27)).map_err(|e| rt::at_node(31, e))?;
    // node 32: time
    f.charge()?;
    let r28: f64 = f.game_seconds();
    f.set(Reg(28), Value::Float(r28));
    let r29: i64 = f.tick();
    f.set(Reg(29), Value::Int(r29));
    // node 29: Make Vec4
    f.charge()?;
    let r25: Vec4 = Vec4::new(-0.0, f.float(Reg(26)) as f32, f.float(Reg(27)) as f32, r28 as f32);
    f.set(Reg(25), Value::Vec4(r25));
    // node 33: get "p.vec4"
    f.charge()?;
    f.host_get(6, Reg(30)).map_err(|e| rt::at_node(33, e))?;
    // node 28: Vec4Sub
    f.charge()?;
    let r24: Vec4 = r25 - f.vec4(Reg(30));
    f.set(Reg(24), Value::Vec4(r24));
    // node 27: Vec4Length
    f.charge()?;
    let r23: f64 = f64::from(r24.length());
    f.set(Reg(23), Value::Float(r23));
    // node 26: call "fx.wrong"
    f.charge()?;
    f.host_call(3, &[Value::Float(r23)], Some(Reg(22))).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
