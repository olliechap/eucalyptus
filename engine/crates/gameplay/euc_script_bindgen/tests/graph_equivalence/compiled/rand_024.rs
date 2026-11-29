//! Graph `rand_024` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x73e60f826d4be144`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_024`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_024", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x73e60f826d4be144;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: time
    f.charge()?;
    let r3: f64 = f.game_seconds();
    f.set(Reg(3), Value::Float(r3));
    let r4: i64 = f.tick();
    f.set(Reg(4), Value::Int(r4));
    // node 8: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(8, e))?;
    // node 6: IntSub
    f.charge()?;
    let r2: i64 = i64::wrapping_sub(r4, f.int(Reg(5)));
    f.set(Reg(2), Value::Int(r2));
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 12: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 11: FloatLerp
    f.charge()?;
    let r8: f64 = rt::float_lerp(f.float(Reg(9)), -0.0, f.float(Reg(9)));
    f.set(Reg(8), Value::Float(r8));
    // node 9: Ne
    f.charge()?;
    let r6: bool = f.float(Reg(7)) != r8;
    f.set(Reg(6), Value::Bool(r6));
    // node 5: call "probe::id", directly
    f.charge()?;
    let a0 = r2;
    let a1 = r6;
    f.direct_call();
    let r1: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(1), Value::Int(r1));
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r1, Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1(f: &mut F<'_>) -> Step {
    // node 14: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(11))).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    f.set(Reg(10), f.get(Reg(11)));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(13)).map_err(|e| rt::at_node(16, e))?;
    // node 15: call "fx.wrong"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(13))], Some(Reg(12))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
