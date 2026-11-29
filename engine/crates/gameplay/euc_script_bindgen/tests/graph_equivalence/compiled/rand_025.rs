//! Graph `rand_025` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xffc9467bf074f7a1`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_025`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_025", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xffc9467bf074f7a1;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(5))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(4), f.get(Reg(5)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(6))]))
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    // node 9: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 10.
fn b3(f: &mut F<'_>) -> Step {
    // node 11: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(1));
    f.set(Reg(23), Value::Float(r23));
    // node 14: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(12)), Value::Float(-0.0)], Some(Reg(11))).map_err(|e| rt::at_node(13, e))?;
    // node 12: Break Quat
    f.charge()?;
    let r7: f64 = f64::from(f.quat(Reg(11)).x);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.quat(Reg(11)).y);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.quat(Reg(11)).z);
    f.set(Reg(9), Value::Float(r9));
    let r10: f64 = f64::from(f.quat(Reg(11)).w);
    f.set(Reg(10), Value::Float(r10));
    // node 11: Make Quat
    f.charge()?;
    let r6: Quat = rt::quat_make(r23 as f32, r9 as f32, 0.0, 0.0);
    f.set(Reg(6), Value::Quat(r6));
    // node 10: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r6)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 15.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 5, from node 15.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 6, from node 15.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 7, from node 15.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 8, from node 16.
fn b8(f: &mut F<'_>) -> Step {
    // node 16: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 17.
fn b9(f: &mut F<'_>) -> Step {
    // node 14: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(12)), Value::Float(-0.0)], Some(Reg(11))).map_err(|e| rt::at_node(13, e))?;
    // node 12: Break Quat
    f.charge()?;
    let r7: f64 = f64::from(f.quat(Reg(11)).x);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.quat(Reg(11)).y);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.quat(Reg(11)).z);
    f.set(Reg(9), Value::Float(r9));
    let r10: f64 = f64::from(f.quat(Reg(11)).w);
    f.set(Reg(10), Value::Float(r10));
    // node 18: Le
    f.charge()?;
    let r14: bool = r9 <= r9;
    f.set(Reg(14), Value::Bool(r14));
    // node 17: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Bool(r14)).map_err(|e| rt::at_node(17, e))?;
    // node 17: Copy
    f.charge()?;
    let r13: bool = r14;
    f.set(Reg(13), Value::Bool(r13));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 19.
fn b10(f: &mut F<'_>) -> Step {
    // node 20: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(15)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    f.delay(1, f.int(Reg(15)), Some(BlockId(11)))
}

/// Block 11, from node 21.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(13)))
}

/// Block 12, from node 21.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(13)))
}

/// Block 13, from node 22.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(3, false, Some(BlockId(15)))
}

/// Block 14, from node 22.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.do_once(3, true, Some(BlockId(15)))
}

/// Block 15, from node 23.
fn b15(f: &mut F<'_>) -> Step {
    // node 27: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(19)).map_err(|e| rt::at_node(27, e))?;
    // node 14: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(12)), Value::Float(-0.0)], Some(Reg(11))).map_err(|e| rt::at_node(13, e))?;
    // node 12: Break Quat
    f.charge()?;
    let r7: f64 = f64::from(f.quat(Reg(11)).x);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.quat(Reg(11)).y);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.quat(Reg(11)).z);
    f.set(Reg(9), Value::Float(r9));
    let r10: f64 = f64::from(f.quat(Reg(11)).w);
    f.set(Reg(10), Value::Float(r10));
    // node 26: Make Vec4
    f.charge()?;
    let r18: Vec4 = Vec4::new(100.0, 0.0, f.float(Reg(19)) as f32, r7 as f32);
    f.set(Reg(18), Value::Vec4(r18));
    // node 25: Vec4Add
    f.charge()?;
    let r17: Vec4 = Vec4::ZERO + r18;
    f.set(Reg(17), Value::Vec4(r17));
    // node 30: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(22)).map_err(|e| rt::at_node(30, e))?;
    // node 29: Vec4Add
    f.charge()?;
    let r21: Vec4 = f.vec4(Reg(22)) + Vec4::new(1.0, 0.125, 10.0, 10.0);
    f.set(Reg(21), Value::Vec4(r21));
    // node 28: Vec4Sub
    f.charge()?;
    let r20: Vec4 = r18 - r21;
    f.set(Reg(20), Value::Vec4(r20));
    // node 24: Vec4Add
    f.charge()?;
    let r16: Vec4 = r17 + r20;
    f.set(Reg(16), Value::Vec4(r16));
    // node 23: set "p.vec4"
    f.charge()?;
    f.host_set(4, Value::Vec4(r16)).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(None)
}
