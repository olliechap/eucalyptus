//! Graph `rand_048` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2ed174beb64a6d34`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_048`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_048", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2ed174beb64a6d34;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 8: IntDiv
    f.charge()?;
    let r6: i64 = rt::int_div(0, r8);
    f.set(Reg(6), Value::Int(r6));
    // node 7: IntMax
    f.charge()?;
    let r5: i64 = i64::max(-5, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 6: IntMul
    f.charge()?;
    let r4: i64 = i64::wrapping_mul(r5, 5000000000);
    f.set(Reg(4), Value::Int(r4));
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 10: FloatMin
    f.charge()?;
    let r9: f64 = rt::float_min(f.float(Reg(0)), f.float(Reg(10)));
    f.set(Reg(9), Value::Float(r9));
    // node 5: call "fx.mix"
    f.charge()?;
    f.host_call(0, &[Value::Int(r4), Value::Float(r9)], Some(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}
