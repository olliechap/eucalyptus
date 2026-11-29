//! Graph `rand_083` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb8aea1262a7a492a`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_083`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_083", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb8aea1262a7a492a;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(0)), Some(BlockId(1)), Some(BlockId(3))]))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    // node 5: Ge
    f.charge()?;
    let r3: bool = -3.75 >= 0.0;
    f.set(Reg(3), Value::Bool(r3));
    // node 4: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Bool(r3)).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    let r2: bool = r3;
    f.set(Reg(2), Value::Bool(r2));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 6.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 6.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 7.
fn b6(f: &mut F<'_>) -> Step {
    // node 7: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Bool(false)).map_err(|e| rt::at_node(7, e))?;
    // node 7: Copy
    f.charge()?;
    let r4: bool = false;
    f.set(Reg(4), Value::Bool(r4));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 8.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(8)), Some(BlockId(10))]))
}

/// Block 8, from node 9.
fn b8(f: &mut F<'_>) -> Step {
    // node 9: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(0))], Some(Reg(5))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 10.
fn b9(f: &mut F<'_>) -> Step {
    // node 10: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 11.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(12)))
}

/// Block 11, from node 11.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(12)))
}

/// Block 12, from node 12.
fn b12(f: &mut F<'_>) -> Step {
    // node 16: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(16, e))?;
    // node 15: IntAdd
    f.charge()?;
    let r9: i64 = i64::wrapping_add(f.int(Reg(10)), -1);
    f.set(Reg(9), Value::Int(r9));
    // node 14: call "probe::id", directly
    f.charge()?;
    let a0 = r9;
    let a1 = false;
    f.direct_call();
    let r8: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(8), Value::Int(r8));
    // node 18: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(12)).map_err(|e| rt::at_node(18, e))?;
    // node 20: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(20, e))?;
    // node 19: BoolNot
    f.charge()?;
    let r13: bool = !f.boolean(Reg(14));
    f.set(Reg(13), Value::Bool(r13));
    // node 17: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(12));
    let a1 = r13;
    f.direct_call();
    let r11: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(11), Value::Int(r11));
    // node 13: IntRem
    f.charge()?;
    let r7: i64 = rt::int_rem(r8, r11);
    f.set(Reg(7), Value::Int(r7));
    // node 12: call "fx.fail"
    f.charge()?;
    f.host_call(1, &[Value::Int(r7)], Some(Reg(6))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(None)
}
