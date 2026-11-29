//! Graph `rand_100` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1032143085edb39e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_100`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_100", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1032143085edb39e;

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
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    // node 7: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(3))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(2), f.get(Reg(3)));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 8: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(5))).map_err(|e| rt::at_node(8, e))?;
    // node 8: Copy
    f.charge()?;
    f.set(Reg(4), f.get(Reg(5)));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 11: EntityEq
    f.charge()?;
    let r6: bool = f.get(Reg(7)) == f.get(Reg(7));
    f.set(Reg(6), Value::Bool(r6));
    // node 10: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r6)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 13.
fn b5(f: &mut F<'_>) -> Step {
    // node 13: call "fx.count"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(8))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 14.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: call "probe::twice"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(9))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 15.
fn b7(f: &mut F<'_>) -> Step {
    // node 17: Int to Float
    f.charge()?;
    let r24: f64 = f.float(Reg(1));
    f.set(Reg(24), Value::Float(r24));
    // node 18: Break Vec4
    f.charge()?;
    let r12: f64 = f64::from(f.vec4(Reg(2)).x);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(f.vec4(Reg(2)).y);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(f.vec4(Reg(2)).z);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(f.vec4(Reg(2)).w);
    f.set(Reg(15), Value::Float(r15));
    // node 17: Make Vec2
    f.charge()?;
    let r11: Vec2 = Vec2::new(r24 as f32, r12 as f32);
    f.set(Reg(11), Value::Vec2(r11));
    // node 16: Vec2Scale
    f.charge()?;
    let r10: Vec2 = r11 * 2.25;
    f.set(Reg(10), Value::Vec2(r10));
    // node 15: set "p.vec2"
    f.charge()?;
    f.host_set(4, Value::Vec2(r10)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 19.
fn b8(f: &mut F<'_>) -> Step {
    // node 21: get "p.int"
    f.charge()?;
    f.host_get(5, Reg(17)).map_err(|e| rt::at_node(21, e))?;
    // node 23: IntMin
    f.charge()?;
    let r19: i64 = i64::min(f.int(Reg(8)), f.int(Reg(9)));
    f.set(Reg(19), Value::Int(r19));
    // node 22: IntMax
    f.charge()?;
    let r18: i64 = i64::max(r19, 0);
    f.set(Reg(18), Value::Int(r18));
    // node 20: IntMax
    f.charge()?;
    let r16: i64 = i64::max(f.int(Reg(17)), r18);
    f.set(Reg(16), Value::Int(r16));
    f.end_block(BlockId(8));
    f.charge()?;
    f.delay(1, r16, None)
}

/// Block 9, from node 24.
fn b9(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 11: EntityEq
    f.charge()?;
    let r6: bool = f.get(Reg(7)) == f.get(Reg(7));
    f.set(Reg(6), Value::Bool(r6));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(if r6 { Some(BlockId(10)) } else { None })
}

/// Block 10, from node 25.
fn b10(f: &mut F<'_>) -> Step {
    // node 26: Int to Float
    f.charge()?;
    let r27: f64 = f.float(Reg(9));
    f.set(Reg(27), Value::Float(r27));
    // node 18: Break Vec4
    f.charge()?;
    let r12: f64 = f64::from(f.vec4(Reg(2)).x);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(f.vec4(Reg(2)).y);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(f.vec4(Reg(2)).z);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(f.vec4(Reg(2)).w);
    f.set(Reg(15), Value::Float(r15));
    // node 29: get "p.float"
    f.charge()?;
    f.host_get(7, Reg(23)).map_err(|e| rt::at_node(29, e))?;
    // node 28: FloatMul
    f.charge()?;
    let r22: f64 = rt::float_mul(r14, f.float(Reg(23)));
    f.set(Reg(22), Value::Float(r22));
    // node 27: FloatSub
    f.charge()?;
    let r21: f64 = rt::float_sub(0.5, r22);
    f.set(Reg(21), Value::Float(r21));
    // node 26: MakeVec3
    f.charge()?;
    let r20: Vec3 = Vec3::new(r27 as f32, r15 as f32, r21 as f32);
    f.set(Reg(20), Value::Vec3(r20));
    // node 25: set "p.vec3"
    f.charge()?;
    f.host_set(6, Value::Vec3(r20)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
