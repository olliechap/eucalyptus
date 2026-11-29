//! Graph `rand_104` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5b5e5f4873e6a9f0`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_104`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_104", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5b5e5f4873e6a9f0;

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
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(4)))
}

/// Block 3, from node 6.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(4)))
}

/// Block 4, from node 7.
fn b4(f: &mut F<'_>) -> Step {
    // node 8: IntAdd
    f.charge()?;
    let r3: i64 = i64::wrapping_add(f.int(Reg(1)), -1);
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(2, r3, None)
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(3, GateAction::Enter, Some(BlockId(9)))
}

/// Block 6, from node 9.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(3, GateAction::Open, Some(BlockId(9)))
}

/// Block 7, from node 9.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(3, GateAction::Close, Some(BlockId(9)))
}

/// Block 8, from node 9.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(3, GateAction::Toggle, Some(BlockId(9)))
}

/// Block 9, from node 10.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.do_once(4, false, Some(BlockId(11)))
}

/// Block 10, from node 10.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.do_once(4, true, Some(BlockId(11)))
}

/// Block 11, from node 11.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(12)), None]))
}

/// Block 12, from node 12.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(5, false, None)
}

/// Block 13, from node 12.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(5, true, None)
}

/// Block 14, from node 13.
fn b14(f: &mut F<'_>) -> Step {
    // node 15: Int to Float
    f.charge()?;
    let r10: f64 = f.float(Reg(1));
    f.set(Reg(10), Value::Float(r10));
    // node 15: Make Vec2
    f.charge()?;
    let r5: Vec2 = Vec2::new(r10 as f32, 0.0);
    f.set(Reg(5), Value::Vec2(r5));
    // node 14: Vec2Add
    f.charge()?;
    let r4: Vec2 = Vec2::ZERO + r5;
    f.set(Reg(4), Value::Vec2(r4));
    // node 13: set "p.vec2"
    f.charge()?;
    f.host_set(0, Value::Vec2(r4)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 16.
fn b15(f: &mut F<'_>) -> Step {
    // node 17: get "p.vec4"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(17, e))?;
    // node 16: set "p.vec4"
    f.charge()?;
    f.host_set(1, f.get(Reg(6))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(Some(BlockId(16)))
}

/// Block 16, from node 18.
fn b16(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(17)), Some(BlockId(18))]))
}

/// Block 17, from node 19.
fn b17(f: &mut F<'_>) -> Step {
    // node 8: IntAdd
    f.charge()?;
    let r3: i64 = i64::wrapping_add(f.int(Reg(1)), -1);
    f.set(Reg(3), Value::Int(r3));
    // node 19: Int to Float
    f.charge()?;
    let r13: f64 = rt::widen(r3);
    f.set(Reg(13), Value::Float(r13));
    // node 19: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Float(r13)).map_err(|e| rt::at_node(19, e))?;
    // node 19: Copy
    f.charge()?;
    let r7: f64 = r13;
    f.set(Reg(7), Value::Float(r7));
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(None)
}

/// Block 18, from node 20.
fn b18(f: &mut F<'_>) -> Step {
    // node 20: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
