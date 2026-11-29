//! Graph `rand_157` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x030fa720f4166e6e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_157`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_157", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x030fa720f4166e6e;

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

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(5, e))?;
    // node 4: Vec4Add
    f.charge()?;
    let r3: Vec4 = Vec4::new(-1.0, 10.0, -3.25, 10.0) + f.vec4(Reg(4));
    f.set(Reg(3), Value::Vec4(r3));
    // node 3: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec4(r3)).map_err(|e| rt::at_node(3, e))?;
    // node 3: Copy
    f.charge()?;
    let r2: Vec4 = r3;
    f.set(Reg(2), Value::Vec4(r2));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 6.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 6.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 7.
fn b5(f: &mut F<'_>) -> Step {
    // node 10: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec2Add
    f.charge()?;
    let r7: Vec2 = Vec2::ZERO + f.vec2(Reg(8));
    f.set(Reg(7), Value::Vec2(r7));
    // node 8: Vec2Sub
    f.charge()?;
    let r6: Vec2 = Vec2::ZERO - r7;
    f.set(Reg(6), Value::Vec2(r6));
    // node 7: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec2(r6)).map_err(|e| rt::at_node(7, e))?;
    // node 7: Copy
    f.charge()?;
    let r5: Vec2 = r6;
    f.set(Reg(5), Value::Vec2(r5));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 11.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(7)), Some(BlockId(9))]))
}

/// Block 7, from node 12.
fn b7(f: &mut F<'_>) -> Step {
    // node 5: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(5, e))?;
    // node 4: Vec4Add
    f.charge()?;
    let r3: Vec4 = Vec4::new(-1.0, 10.0, -3.25, 10.0) + f.vec4(Reg(4));
    f.set(Reg(3), Value::Vec4(r3));
    // node 12: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec4(r3)).map_err(|e| rt::at_node(12, e))?;
    // node 12: Copy
    f.charge()?;
    let r9: Vec4 = r3;
    f.set(Reg(9), Value::Vec4(r9));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 13.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(if false { None } else { None })
}

/// Block 9, from node 14.
fn b9(f: &mut F<'_>) -> Step {
    // node 15: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Int to Float
    f.charge()?;
    let r17: f64 = f.float(Reg(1));
    f.set(Reg(17), Value::Float(r17));
    // node 14: call "fx.mix"
    f.charge()?;
    f.host_call(1, &[f.get(Reg(11)), Value::Float(r17)], Some(Reg(10))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
