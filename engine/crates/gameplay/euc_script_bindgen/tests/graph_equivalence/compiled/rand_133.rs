//! Graph `rand_133` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbae689e897484666`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_133`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_133", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbae689e897484666;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 8: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(3)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    f.delay(0, f.int(Reg(3)), None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), Some(BlockId(7))]))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 11: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(5)).map_err(|e| rt::at_node(11, e))?;
    // node 10: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(5))).map_err(|e| rt::at_node(10, e))?;
    // node 10: Copy
    f.charge()?;
    f.set(Reg(4), f.get(Reg(5)));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 12.
fn b5(f: &mut F<'_>) -> Step {
    // node 12: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(true)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 13.
fn b6(f: &mut F<'_>) -> Step {
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(15, e))?;
    // node 14: IntDiv
    f.charge()?;
    let r6: i64 = rt::int_div(f.int(Reg(7)), f.int(Reg(4)));
    f.set(Reg(6), Value::Int(r6));
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, r6, None)
}

/// Block 7, from node 16.
fn b7(f: &mut F<'_>) -> Step {
    // node 17: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(17, e))?;
    // node 16: call "fx.fail"
    f.charge()?;
    f.host_call(3, &[f.get(Reg(9))], Some(Reg(8))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 18.
fn b8(f: &mut F<'_>) -> Step {
    // node 20: Int to Float
    f.charge()?;
    let r33: f64 = f.float(Reg(8));
    f.set(Reg(33), Value::Float(r33));
    // node 21: IntMul
    f.charge()?;
    let r12: i64 = i64::wrapping_mul(f.int(Reg(1)), f.int(Reg(1)));
    f.set(Reg(12), Value::Int(r12));
    // node 20: Int to Float
    f.charge()?;
    let r34: f64 = rt::widen(r12);
    f.set(Reg(34), Value::Float(r34));
    // node 20: FloatMax
    f.charge()?;
    let r11: f64 = rt::float_max(r33, r34);
    f.set(Reg(11), Value::Float(r11));
    // node 19: Eq
    f.charge()?;
    let r10: bool = 0.0 == r11;
    f.set(Reg(10), Value::Bool(r10));
    // node 18: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(r10)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 22.
fn b9(f: &mut F<'_>) -> Step {
    // node 24: Int to Float
    f.charge()?;
    let r36: f64 = f.float(Reg(8));
    f.set(Reg(36), Value::Float(r36));
    // node 24: Int to Float
    f.charge()?;
    let r37: f64 = f.float(Reg(1));
    f.set(Reg(37), Value::Float(r37));
    // node 24: FloatClamp
    f.charge()?;
    let r14: f64 = rt::float_clamp(0.001, r36, r37);
    f.set(Reg(14), Value::Float(r14));
    // node 27: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(18)).map_err(|e| rt::at_node(27, e))?;
    // node 26: Vec2Sub
    f.charge()?;
    let r17: Vec2 = Vec2::new(-1.0, 0.125) - f.vec2(Reg(18));
    f.set(Reg(17), Value::Vec2(r17));
    // node 25: Break Vec2
    f.charge()?;
    let r15: f64 = f64::from(r17.x);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(r17.y);
    f.set(Reg(16), Value::Float(r16));
    // node 23: Make Vec2
    f.charge()?;
    let r13: Vec2 = Vec2::new(r14 as f32, r16 as f32);
    f.set(Reg(13), Value::Vec2(r13));
    // node 22: set "p.vec2"
    f.charge()?;
    f.host_set(4, Value::Vec2(r13)).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 28.
fn b10(f: &mut F<'_>) -> Step {
    // node 21: IntMul
    f.charge()?;
    let r12: i64 = i64::wrapping_mul(f.int(Reg(1)), f.int(Reg(1)));
    f.set(Reg(12), Value::Int(r12));
    f.end_block(BlockId(10));
    f.charge()?;
    f.delay(2, r12, Some(BlockId(11)))
}

/// Block 11, from node 29.
fn b11(f: &mut F<'_>) -> Step {
    // node 30: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(19)).map_err(|e| rt::at_node(30, e))?;
    // node 29: set "p.int"
    f.charge()?;
    f.host_set(2, f.get(Reg(19))).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 12, from node 31.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(3, GateAction::Enter, Some(BlockId(16)))
}

/// Block 13, from node 31.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(3, GateAction::Open, Some(BlockId(16)))
}

/// Block 14, from node 31.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(3, GateAction::Close, Some(BlockId(16)))
}

/// Block 15, from node 31.
fn b15(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.gate(3, GateAction::Toggle, Some(BlockId(16)))
}

/// Block 16, from node 32.
fn b16(f: &mut F<'_>) -> Step {
    // node 33: time
    f.charge()?;
    let r21: f64 = f.game_seconds();
    f.set(Reg(21), Value::Float(r21));
    let r22: i64 = f.tick();
    f.set(Reg(22), Value::Int(r22));
    // node 32: call "fx.wrong"
    f.charge()?;
    f.host_call(5, &[Value::Float(r21)], Some(Reg(20))).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(None)
}

/// Block 17, from node 34.
fn b17(f: &mut F<'_>) -> Step {
    // node 36: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(24)).map_err(|e| rt::at_node(36, e))?;
    // node 35: IntDiv
    f.charge()?;
    let r23: i64 = rt::int_div(f.int(Reg(24)), 0);
    f.set(Reg(23), Value::Int(r23));
    f.end_block(BlockId(17));
    f.charge()?;
    f.delay(4, r23, Some(BlockId(18)))
}

/// Block 18, from node 37.
fn b18(f: &mut F<'_>) -> Step {
    // node 38: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(25)).map_err(|e| rt::at_node(38, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    f.delay(5, f.int(Reg(25)), Some(BlockId(19)))
}

/// Block 19, from node 39.
fn b19(f: &mut F<'_>) -> Step {
    // node 42: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(29)).map_err(|e| rt::at_node(42, e))?;
    // node 41: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(29));
    let a1 = true;
    f.direct_call();
    let r28: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(28), Value::Int(r28));
    // node 30: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(19)).map_err(|e| rt::at_node(30, e))?;
    // node 43: IntMax
    f.charge()?;
    let r30: i64 = i64::max(f.int(Reg(19)), f.int(Reg(8)));
    f.set(Reg(30), Value::Int(r30));
    // node 40: IntMax
    f.charge()?;
    let r27: i64 = i64::max(r28, r30);
    f.set(Reg(27), Value::Int(r27));
    // node 39: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Int(r27)).map_err(|e| rt::at_node(39, e))?;
    // node 39: Copy
    f.charge()?;
    let r26: i64 = r27;
    f.set(Reg(26), Value::Int(r26));
    f.end_block(BlockId(19));
    f.charge()?;
    Ok(None)
}
