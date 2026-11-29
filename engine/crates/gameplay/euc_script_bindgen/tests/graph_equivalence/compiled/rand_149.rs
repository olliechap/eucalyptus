//! Graph `rand_149` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x46acd0117b765d83`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_149`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_149", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x46acd0117b765d83;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(6, e))?;
    // node 9: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(9, e))?;
    // node 8: Break Transform
    f.charge()?;
    let r7: Vec3 = f.transform(Reg(10)).translation;
    f.set(Reg(7), Value::Vec3(r7));
    let r8: Quat = f.transform(Reg(10)).rotation;
    f.set(Reg(8), Value::Quat(r8));
    let r9: Vec3 = f.transform(Reg(10)).scale;
    f.set(Reg(9), Value::Vec3(r9));
    // node 7: Vec3Dot
    f.charge()?;
    let r6: f64 = f64::from(r7.dot(r7));
    f.set(Reg(6), Value::Float(r6));
    // node 5: call "fx.mix"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(5)), Value::Float(r6)], Some(Reg(4))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 3, from node 10.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}
