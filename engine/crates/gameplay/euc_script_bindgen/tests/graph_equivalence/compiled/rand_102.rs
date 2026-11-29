//! Graph `rand_102` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1ce77eeb8006675f`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_102`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_102", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1ce77eeb8006675f;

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

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 8: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(8, e))?;
    // node 7: Break Transform
    f.charge()?;
    let r5: Vec3 = f.transform(Reg(8)).translation;
    f.set(Reg(5), Value::Vec3(r5));
    let r6: Quat = f.transform(Reg(8)).rotation;
    f.set(Reg(6), Value::Quat(r6));
    let r7: Vec3 = f.transform(Reg(8)).scale;
    f.set(Reg(7), Value::Vec3(r7));
    // node 6: QuatToEuler
    f.charge()?;
    let r4: Vec3 = rt::quat_to_euler(r6);
    f.set(Reg(4), Value::Vec3(r4));
    // node 4: QuatRotate
    f.charge()?;
    let r2: Vec3 = f.quat(Reg(3)).rotate(r4);
    f.set(Reg(2), Value::Vec3(r2));
    // node 3: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 1, from node 9.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}
