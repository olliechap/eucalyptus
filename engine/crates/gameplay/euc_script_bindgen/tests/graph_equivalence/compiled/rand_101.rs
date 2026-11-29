//! Graph `rand_101` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2b71fb1824b1cb8e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_101`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_101", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2b71fb1824b1cb8e;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(6)))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(6)))
}

/// Block 4, from node 7.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(6)))
}

/// Block 5, from node 7.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(6)))
}

/// Block 6, from node 8.
fn b6(f: &mut F<'_>) -> Step {
    // node 8: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 9.
fn b7(f: &mut F<'_>) -> Step {
    // node 11: FloatRound
    f.charge()?;
    let r5: i64 = rt::round_to_int(f.float(Reg(0)));
    f.set(Reg(5), Value::Int(r5));
    // node 10: IntRem
    f.charge()?;
    let r4: i64 = rt::int_rem(r5, r5);
    f.set(Reg(4), Value::Int(r4));
    // node 9: call "fx.fail"
    f.charge()?;
    f.host_call(2, &[Value::Int(r4)], Some(Reg(3))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 12.
fn b8(f: &mut F<'_>) -> Step {
    // node 14: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Vec4
    f.charge()?;
    let r6: f64 = f64::from(f.vec4(Reg(10)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec4(Reg(10)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec4(Reg(10)).z);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.vec4(Reg(10)).w);
    f.set(Reg(9), Value::Float(r9));
    // node 12: set "p.float"
    f.charge()?;
    f.host_set(3, Value::Float(r6)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 15.
fn b9(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(17, e))?;
    // node 16: EntityValid
    f.charge()?;
    let r11: bool = matches!(f.get(Reg(12)), Value::Entity(Some(_)));
    f.set(Reg(11), Value::Bool(r11));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(if r11 { None } else { None })
}

/// Block 10, from node 18.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 11, from node 18.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 12, from node 18.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 13, from node 18.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 14, from node 19.
fn b14(f: &mut F<'_>) -> Step {
    // node 21: Break Vec2
    f.charge()?;
    let r14: f64 = f64::from(Vec2::new(10.0, -3.25).x);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(Vec2::new(10.0, -3.25).y);
    f.set(Reg(15), Value::Float(r15));
    // node 23: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(20)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Break Vec4
    f.charge()?;
    let r16: f64 = f64::from(f.vec4(Reg(20)).x);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(f.vec4(Reg(20)).y);
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = f64::from(f.vec4(Reg(20)).z);
    f.set(Reg(18), Value::Float(r18));
    let r19: f64 = f64::from(f.vec4(Reg(20)).w);
    f.set(Reg(19), Value::Float(r19));
    // node 20: FloatDiv
    f.charge()?;
    let r13: f64 = rt::float_div(r14, r18);
    f.set(Reg(13), Value::Float(r13));
    // node 19: set "p.float"
    f.charge()?;
    f.host_set(3, Value::Float(r13)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 24.
fn b15(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(17, e))?;
    // node 16: EntityValid
    f.charge()?;
    let r11: bool = matches!(f.get(Reg(12)), Value::Entity(Some(_)));
    f.set(Reg(11), Value::Bool(r11));
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(if r11 { Some(BlockId(16)) } else { None })
}

/// Block 16, from node 25.
fn b16(f: &mut F<'_>) -> Step {
    // node 29: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(24)).map_err(|e| rt::at_node(29, e))?;
    // node 30: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(25)).map_err(|e| rt::at_node(30, e))?;
    // node 28: Vec4Dot
    f.charge()?;
    let r23: f64 = f64::from(f.vec4(Reg(24)).dot(f.vec4(Reg(25))));
    f.set(Reg(23), Value::Float(r23));
    // node 31: Vec2Length
    f.charge()?;
    let r26: f64 = f64::from(Vec2::ZERO.length());
    f.set(Reg(26), Value::Float(r26));
    // node 27: FloatSub
    f.charge()?;
    let r22: f64 = rt::float_sub(r23, r26);
    f.set(Reg(22), Value::Float(r22));
    // node 34: time
    f.charge()?;
    let r29: f64 = f.game_seconds();
    f.set(Reg(29), Value::Float(r29));
    let r30: i64 = f.tick();
    f.set(Reg(30), Value::Int(r30));
    // node 33: FloatFloor
    f.charge()?;
    let r28: i64 = rt::floor_to_int(r29);
    f.set(Reg(28), Value::Int(r28));
    // node 35: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(31)).map_err(|e| rt::at_node(35, e))?;
    // node 32: call "probe::scaled", directly
    f.charge()?;
    let a0 = r28;
    let a1 = f.float(Reg(31));
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(32, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r27: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(27), Value::Float(r27));
    // node 26: Ge
    f.charge()?;
    let r21: bool = r22 >= r27;
    f.set(Reg(21), Value::Bool(r21));
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(if r21 { None } else { None })
}
