//! Graph `rand_165` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xda2027872932b5ef`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_165`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_165", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xda2027872932b5ef;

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

/// Block 0, from node 8.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), Some(BlockId(2)), Some(BlockId(3))]))
}

/// Block 1, from node 9.
fn b1(f: &mut F<'_>) -> Step {
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(13, e))?;
    // node 12: IntSub
    f.charge()?;
    let r6: i64 = i64::wrapping_sub(f.int(Reg(7)), 0);
    f.set(Reg(6), Value::Int(r6));
    // node 11: IntDiv
    f.charge()?;
    let r5: i64 = rt::int_div(9223372036854775807, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 16: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(13)).map_err(|e| rt::at_node(16, e))?;
    // node 15: Break Vec4
    f.charge()?;
    let r9: f64 = f64::from(f.vec4(Reg(13)).x);
    f.set(Reg(9), Value::Float(r9));
    let r10: f64 = f64::from(f.vec4(Reg(13)).y);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(f.vec4(Reg(13)).z);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(f.vec4(Reg(13)).w);
    f.set(Reg(12), Value::Float(r12));
    // node 17: Int to Float
    f.charge()?;
    let r38: f64 = rt::widen(r5);
    f.set(Reg(38), Value::Float(r38));
    // node 17: FloatNeg
    f.charge()?;
    let r14: f64 = -r38;
    f.set(Reg(14), Value::Float(r14));
    // node 14: Lt
    f.charge()?;
    let r8: bool = r12 < r14;
    f.set(Reg(8), Value::Bool(r8));
    // node 10: call "probe::id", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r8;
    f.direct_call();
    let r4: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(0, r4, None)
}

/// Block 2, from node 18.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 4, from node 19.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(1, true, None)
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(9)), None]))
}

/// Block 6, from node 21.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(2, GateAction::Enter, Some(BlockId(10)))
}

/// Block 7, from node 21.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(2, GateAction::Open, Some(BlockId(10)))
}

/// Block 8, from node 21.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(2, GateAction::Close, Some(BlockId(10)))
}

/// Block 9, from node 21.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(2, GateAction::Toggle, Some(BlockId(10)))
}

/// Block 10, from node 22.
fn b10(f: &mut F<'_>) -> Step {
    // node 23: FloatRound
    f.charge()?;
    let r16: i64 = rt::round_to_int(100.0);
    f.set(Reg(16), Value::Int(r16));
    // node 22: call "fx.fail"
    f.charge()?;
    f.host_call(2, &[Value::Int(r16)], Some(Reg(15))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(12)))
}

/// Block 11, from node 24.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(3, false, None)
}

/// Block 12, from node 24.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(3, true, None)
}

/// Block 13, from node 25.
fn b13(f: &mut F<'_>) -> Step {
    // node 26: EntityValid
    f.charge()?;
    let r18: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
    f.set(Reg(18), Value::Bool(r18));
    // node 25: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Bool(r18)).map_err(|e| rt::at_node(25, e))?;
    // node 25: Copy
    f.charge()?;
    let r17: bool = r18;
    f.set(Reg(17), Value::Bool(r17));
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 27.
fn b14(f: &mut F<'_>) -> Step {
    // node 30: FloatFloor
    f.charge()?;
    let r22: i64 = rt::floor_to_int(0.0);
    f.set(Reg(22), Value::Int(r22));
    // node 31: time
    f.charge()?;
    let r23: f64 = f.game_seconds();
    f.set(Reg(23), Value::Float(r23));
    let r24: i64 = f.tick();
    f.set(Reg(24), Value::Int(r24));
    // node 29: IntDiv
    f.charge()?;
    let r21: i64 = rt::int_div(r22, r24);
    f.set(Reg(21), Value::Int(r21));
    // node 34: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(27)).map_err(|e| rt::at_node(34, e))?;
    // node 35: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(28)).map_err(|e| rt::at_node(35, e))?;
    // node 33: IntSub
    f.charge()?;
    let r26: i64 = i64::wrapping_sub(f.int(Reg(27)), f.int(Reg(28)));
    f.set(Reg(26), Value::Int(r26));
    // node 32: IntMin
    f.charge()?;
    let r25: i64 = i64::min(13, r26);
    f.set(Reg(25), Value::Int(r25));
    // node 28: IntAdd
    f.charge()?;
    let r20: i64 = i64::wrapping_add(r21, r25);
    f.set(Reg(20), Value::Int(r20));
    // node 27: call "fx.fail"
    f.charge()?;
    f.host_call(2, &[Value::Int(r20)], Some(Reg(19))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 36.
fn b15(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(16)), None, None]))
}

/// Block 16, from node 37.
fn b16(f: &mut F<'_>) -> Step {
    // node 39: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(2));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(39, rt::arg_failed("probe::pick", "b", e)))?;
    let r30: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(30), Value::Entity(r30));
    // node 40: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(31)).map_err(|e| rt::at_node(40, e))?;
    // node 38: call "probe::pick", directly
    f.charge()?;
    let a0 = r30;
    let a1 = f.entity(Reg(31));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(38, rt::arg_failed("probe::pick", "b", e)))?;
    let r29: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(29), Value::Entity(r29));
    // node 43: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(34)).map_err(|e| rt::at_node(43, e))?;
    // node 44: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(35)).map_err(|e| rt::at_node(44, e))?;
    // node 42: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(34));
    let a1 = f.vec3(Reg(35));
    f.direct_call();
    let r33: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(33), Value::Vec3(r33));
    // node 41: Vec3Sub
    f.charge()?;
    let r32: Vec3 = r33 - r33;
    f.set(Reg(32), Value::Vec3(r32));
    // node 37: call "fx.note"
    f.charge()?;
    f.host_call(3, &[Value::Entity(r29), Value::Vec3(r32)], None).map_err(|e| rt::at_node(37, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(None)
}
