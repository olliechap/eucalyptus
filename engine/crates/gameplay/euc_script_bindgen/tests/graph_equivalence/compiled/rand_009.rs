//! Graph `rand_009` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4c819d584348a64c`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_009`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_009", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4c819d584348a64c;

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

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(4))]))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 3, from node 5.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 4, from node 5.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 5, from node 6.
fn b5(f: &mut F<'_>) -> Step {
    // node 6: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(None)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 7.
fn b6(f: &mut F<'_>) -> Step {
    // node 7: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 7, from node 8.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(11)))
}

/// Block 8, from node 8.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(11)))
}

/// Block 9, from node 8.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(11)))
}

/// Block 10, from node 8.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(11)))
}

/// Block 11, from node 9.
fn b11(f: &mut F<'_>) -> Step {
    // node 13: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Break Quat
    f.charge()?;
    let r6: f64 = f64::from(f.quat(Reg(10)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.quat(Reg(10)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.quat(Reg(10)).z);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.quat(Reg(10)).w);
    f.set(Reg(9), Value::Float(r9));
    // node 11: Ne
    f.charge()?;
    let r5: bool = f.float(Reg(0)) != r9;
    f.set(Reg(5), Value::Bool(r5));
    // node 10: BoolOr
    f.charge()?;
    let r4: bool = r5 || false;
    f.set(Reg(4), Value::Bool(r4));
    // node 9: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = r4;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::tag", "e", e)))?;
    let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(3), Value::Entity(r3));
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(Some(BlockId(12)))
}

/// Block 12, from node 14.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.delay(2, f.int(Reg(1)), None)
}
