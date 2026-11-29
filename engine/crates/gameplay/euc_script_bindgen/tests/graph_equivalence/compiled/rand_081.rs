//! Graph `rand_081` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xff7f57aefae3f0d9`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_081`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_081", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xff7f57aefae3f0d9;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), Some(BlockId(2))]))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 6: Int to Float
    f.charge()?;
    let r6: f64 = f.float(Reg(3));
    f.set(Reg(6), Value::Float(r6));
    // node 8: Vec3Length
    f.charge()?;
    let r4: f64 = f64::from(Vec3::ZERO.length());
    f.set(Reg(4), Value::Float(r4));
    // node 6: Lt
    f.charge()?;
    let r2: bool = r6 < r4;
    f.set(Reg(2), Value::Bool(r2));
    // node 5: call "probe::id", directly
    f.charge()?;
    let a0 = 0;
    let a1 = r2;
    f.direct_call();
    let r1: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(1), Value::Int(r1));
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(0, r1, None)
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    // node 9: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
