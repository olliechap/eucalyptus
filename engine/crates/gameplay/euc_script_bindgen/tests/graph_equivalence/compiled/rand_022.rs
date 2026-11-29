//! Graph `rand_022` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x03fdfd9ebc6f138c`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_022`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_022", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x03fdfd9ebc6f138c;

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
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 4.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 4.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 5.
fn b4(f: &mut F<'_>) -> Step {
    // node 5: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 6, from node 7.
fn b6(f: &mut F<'_>) -> Step {
    // node 8: FloatFloor
    f.charge()?;
    let r3: i64 = rt::floor_to_int(0.5);
    f.set(Reg(3), Value::Int(r3));
    // node 7: call "fx.mix"
    f.charge()?;
    f.host_call(1, &[Value::Int(r3), Value::Float(100.0)], Some(Reg(2))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 9.
fn b7(f: &mut F<'_>) -> Step {
    // node 9: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Vec4(Vec4::new(0.5, 2.0, 1.0, 0.125))).map_err(|e| rt::at_node(9, e))?;
    // node 9: Copy
    f.charge()?;
    let r4: Vec4 = Vec4::new(0.5, 2.0, 1.0, 0.125);
    f.set(Reg(4), Value::Vec4(r4));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 10.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(10)))
}

/// Block 9, from node 10.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(10)))
}

/// Block 10, from node 11.
fn b10(f: &mut F<'_>) -> Step {
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(14, e))?;
    // node 15: Break Quat
    f.charge()?;
    let r9: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.x);
    f.set(Reg(9), Value::Float(r9));
    let r10: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.y);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.z);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.w);
    f.set(Reg(12), Value::Float(r12));
    // node 13: Make Vec2
    f.charge()?;
    let r7: Vec2 = Vec2::new(f.float(Reg(8)) as f32, r9 as f32);
    f.set(Reg(7), Value::Vec2(r7));
    // node 17: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(17, e))?;
    // node 16: Vec2Add
    f.charge()?;
    let r13: Vec2 = f.vec2(Reg(14)) + Vec2::new(-3.25, 1.0);
    f.set(Reg(13), Value::Vec2(r13));
    // node 12: Vec2Dot
    f.charge()?;
    let r6: f64 = f64::from(r7.dot(r13));
    f.set(Reg(6), Value::Float(r6));
    // node 11: call "fx.wrong"
    f.charge()?;
    f.host_call(2, &[Value::Float(r6)], Some(Reg(5))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
