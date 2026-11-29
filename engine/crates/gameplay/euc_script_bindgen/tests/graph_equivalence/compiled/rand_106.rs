//! Graph `rand_106` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdeeb169e121e4865`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_106`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_106", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdeeb169e121e4865;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 8.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    // node 10: Vec4Add
    f.charge()?;
    let r3: Vec4 = Vec4::ZERO + Vec4::new(0.0, 0.0, 10.0, 0.125);
    f.set(Reg(3), Value::Vec4(r3));
    // node 9: set "p.vec4"
    f.charge()?;
    f.host_set(1, Value::Vec4(r3)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 11.
fn b6(f: &mut F<'_>) -> Step {
    // node 11: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 7, from node 12.
fn b7(f: &mut F<'_>) -> Step {
    // node 12: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 13.
fn b8(f: &mut F<'_>) -> Step {
    // node 14: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(5)).map_err(|e| rt::at_node(14, e))?;
    // node 13: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(5))).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    f.set(Reg(4), f.get(Reg(5)));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 15.
fn b9(f: &mut F<'_>) -> Step {
    // node 18: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(8)).map_err(|e| rt::at_node(18, e))?;
    // node 19: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(9)).map_err(|e| rt::at_node(19, e))?;
    // node 17: EntityEq
    f.charge()?;
    let r7: bool = f.get(Reg(8)) == f.get(Reg(9));
    f.set(Reg(7), Value::Bool(r7));
    // node 20: Break Transform
    f.charge()?;
    let r10: Vec3 = Transform::IDENTITY.translation;
    f.set(Reg(10), Value::Vec3(r10));
    let r11: Quat = Transform::IDENTITY.rotation;
    f.set(Reg(11), Value::Quat(r11));
    let r12: Vec3 = Transform::IDENTITY.scale;
    f.set(Reg(12), Value::Vec3(r12));
    // node 22: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(14)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(15)).map_err(|e| rt::at_node(23, e))?;
    // node 21: call "fx.pick"
    f.charge()?;
    f.host_call(3, &[Value::Bool(r7), f.get(Reg(14)), f.get(Reg(15))], Some(Reg(13))).map_err(|e| rt::at_node(21, e))?;
    // node 16: call "fx.pick"
    f.charge()?;
    f.host_call(3, &[Value::Bool(r7), Value::Vec3(r12), f.get(Reg(13))], Some(Reg(6))).map_err(|e| rt::at_node(16, e))?;
    // node 15: set "p.vec3"
    f.charge()?;
    f.host_set(2, f.get(Reg(6))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
