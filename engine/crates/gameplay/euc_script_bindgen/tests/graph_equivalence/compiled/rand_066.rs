//! Graph `rand_066` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0033e7522f8f0b53`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_066`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_066", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0033e7522f8f0b53;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), None]))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: Int to Float
    f.charge()?;
    let r13: f64 = f.float(Reg(1));
    f.set(Reg(13), Value::Float(r13));
    // node 6: Gt
    f.charge()?;
    let r3: bool = r13 > f.float(Reg(0));
    f.set(Reg(3), Value::Bool(r3));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r3 { None } else { None })
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 7: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(4))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: Int to Float
    f.charge()?;
    let r14: f64 = f.float(Reg(1));
    f.set(Reg(14), Value::Float(r14));
    // node 12: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 11: Vec3Sub
    f.charge()?;
    let r9: Vec3 = f.vec3(Reg(10)) - f.vec3(Reg(10));
    f.set(Reg(9), Value::Vec3(r9));
    // node 10: BreakVec3
    f.charge()?;
    let r6: f64 = f64::from(r9.x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(r9.y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(r9.z);
    f.set(Reg(8), Value::Float(r8));
    // node 9: Ge
    f.charge()?;
    let r5: bool = r14 >= r7;
    f.set(Reg(5), Value::Bool(r5));
    // node 8: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(r5)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 4, from node 13.
fn b4(f: &mut F<'_>) -> Step {
    // node 14: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: set "p.quat"
    f.charge()?;
    f.host_set(3, f.get(Reg(11))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 15.
fn b5(f: &mut F<'_>) -> Step {
    // node 16: BoolOr
    f.charge()?;
    let r12: bool = false || false;
    f.set(Reg(12), Value::Bool(r12));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(if r12 { Some(BlockId(8)) } else { Some(BlockId(10)) })
}

/// Block 6, from node 17.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 7, from node 17.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 8, from node 17.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 9, from node 17.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 10, from node 18.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 11, from node 18.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(1, true, None)
}
