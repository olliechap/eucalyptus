//! Graph `rand_143` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x73568a5947768e12`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_143`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_143", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x73568a5947768e12;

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

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(6)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Vec2Add
    f.charge()?;
    let r5: Vec2 = Vec2::ZERO + f.vec2(Reg(6));
    f.set(Reg(5), Value::Vec2(r5));
    // node 13: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: FloatMul
    f.charge()?;
    let r7: f64 = rt::float_mul(0.0, f.float(Reg(8)));
    f.set(Reg(7), Value::Float(r7));
    // node 9: Vec2Scale
    f.charge()?;
    let r4: Vec2 = r5 * r7 as f32;
    f.set(Reg(4), Value::Vec2(r4));
    // node 8: Vec2Add
    f.charge()?;
    let r3: Vec2 = r4 + r5;
    f.set(Reg(3), Value::Vec2(r3));
    // node 7: set "p.vec2"
    f.charge()?;
    f.host_set(0, Value::Vec2(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 14.
fn b1(f: &mut F<'_>) -> Step {
    // node 18: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(18, e))?;
    // node 19: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(14)).map_err(|e| rt::at_node(19, e))?;
    // node 17: IntMin
    f.charge()?;
    let r12: i64 = i64::min(f.int(Reg(13)), f.int(Reg(14)));
    f.set(Reg(12), Value::Int(r12));
    // node 16: IntMax
    f.charge()?;
    let r11: i64 = i64::max(r12, f.int(Reg(14)));
    f.set(Reg(11), Value::Int(r11));
    // node 15: Int to Float
    f.charge()?;
    let r29: f64 = rt::widen(r11);
    f.set(Reg(29), Value::Float(r29));
    // node 15: FloatRound
    f.charge()?;
    let r10: i64 = rt::round_to_int(r29);
    f.set(Reg(10), Value::Int(r10));
    // node 23: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(18)).map_err(|e| rt::at_node(23, e))?;
    // node 24: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 22: call "probe::weigh", directly
    f.charge()?;
    let a0 = f.float(Reg(18));
    let a1 = r20;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(22, rt::arg_failed("probe::weigh", "y", e)))?;
    let r17: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(17), Value::Float(r17));
    // node 21: FloatAbs
    f.charge()?;
    let r16: f64 = f64::abs(r17);
    f.set(Reg(16), Value::Float(r16));
    // node 20: FloatNeg
    f.charge()?;
    let r15: f64 = -r16;
    f.set(Reg(15), Value::Float(r15));
    // node 14: call "fx.mix"
    f.charge()?;
    f.host_call(2, &[Value::Int(r10), Value::Float(r15)], Some(Reg(9))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 25.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 3, from node 26.
fn b3(f: &mut F<'_>) -> Step {
    // node 26: call "probe::twice"
    f.charge()?;
    f.host_call(5, &[], Some(Reg(21))).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 27.
fn b4(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(6)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Vec2Add
    f.charge()?;
    let r5: Vec2 = Vec2::ZERO + f.vec2(Reg(6));
    f.set(Reg(5), Value::Vec2(r5));
    // node 13: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: FloatMul
    f.charge()?;
    let r7: f64 = rt::float_mul(0.0, f.float(Reg(8)));
    f.set(Reg(7), Value::Float(r7));
    // node 9: Vec2Scale
    f.charge()?;
    let r4: Vec2 = r5 * r7 as f32;
    f.set(Reg(4), Value::Vec2(r4));
    // node 28: Break Vec2
    f.charge()?;
    let r23: f64 = f64::from(r4.x);
    f.set(Reg(23), Value::Float(r23));
    let r24: f64 = f64::from(r4.y);
    f.set(Reg(24), Value::Float(r24));
    // node 27: call "fx.mix"
    f.charge()?;
    f.host_call(2, &[Value::Int(5), Value::Float(r24)], Some(Reg(22))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 29.
fn b5(f: &mut F<'_>) -> Step {
    // node 30: get "p.entity"
    f.charge()?;
    f.host_get(7, Reg(25)).map_err(|e| rt::at_node(30, e))?;
    // node 31: get "p.vec3"
    f.charge()?;
    f.host_get(8, Reg(26)).map_err(|e| rt::at_node(31, e))?;
    // node 29: call "fx.note"
    f.charge()?;
    f.host_call(6, &[f.get(Reg(25)), f.get(Reg(26))], None).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
