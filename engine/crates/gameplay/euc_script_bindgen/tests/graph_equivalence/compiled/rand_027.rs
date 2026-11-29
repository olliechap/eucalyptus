//! Graph `rand_027` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8f49b7f592fd09ec`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_027`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_027", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8f49b7f592fd09ec;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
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
    // node 6: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 8: Vec2Scale
    f.charge()?;
    let r2: Vec2 = Vec2::new(10.0, 10.0) * 0.1;
    f.set(Reg(2), Value::Vec2(r2));
    // node 7: set "p.vec2"
    f.charge()?;
    f.host_set(1, Value::Vec2(r2)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    // node 9: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 10.
fn b5(f: &mut F<'_>) -> Step {
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(9)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 13: Vec3Add
    f.charge()?;
    let r8: Vec3 = f.vec3(Reg(9)) + f.vec3(Reg(10));
    f.set(Reg(8), Value::Vec3(r8));
    // node 12: wind
    f.charge()?;
    let wind = f.wind(r8, f.float(Reg(0)) as f32);
    let r5: Vec3 = wind.0;
    f.set(Reg(5), Value::Vec3(r5));
    let r6: f64 = wind.1;
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = wind.2;
    f.set(Reg(7), Value::Float(r7));
    // node 11: FloatRound
    f.charge()?;
    let r4: i64 = rt::round_to_int(r6);
    f.set(Reg(4), Value::Int(r4));
    // node 19: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    f.set(Reg(14), Value::Float(r14));
    let r15: i64 = f.tick();
    f.set(Reg(15), Value::Int(r15));
    // node 18: IntSub
    f.charge()?;
    let r13: i64 = i64::wrapping_sub(r15, 1);
    f.set(Reg(13), Value::Int(r13));
    // node 17: IntAdd
    f.charge()?;
    let r12: i64 = i64::wrapping_add(r4, r13);
    f.set(Reg(12), Value::Int(r12));
    // node 22: get "p.int"
    f.charge()?;
    f.host_get(5, Reg(18)).map_err(|e| rt::at_node(22, e))?;
    // node 23: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 21: IntMul
    f.charge()?;
    let r17: i64 = i64::wrapping_mul(f.int(Reg(18)), r20);
    f.set(Reg(17), Value::Int(r17));
    // node 20: Int to Float
    f.charge()?;
    let r24: f64 = rt::widen(r17);
    f.set(Reg(24), Value::Float(r24));
    // node 20: Le
    f.charge()?;
    let r16: bool = r24 <= -0.0;
    f.set(Reg(16), Value::Bool(r16));
    // node 16: call "probe::id", directly
    f.charge()?;
    let a0 = r12;
    let a1 = r16;
    f.direct_call();
    let r11: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(11), Value::Int(r11));
    // node 10: call "probe::bump", directly
    f.charge()?;
    let a0 = r4;
    let a1 = r11;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(10, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::bump", "tag", e)))?;
    let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
