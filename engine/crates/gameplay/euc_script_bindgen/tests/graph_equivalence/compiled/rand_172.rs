//! Graph `rand_172` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5186f44123bdd548`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_172`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_172", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5186f44123bdd548;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 3: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(0))).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    // node 4: set "p.vec3"
    f.charge()?;
    f.host_set(1, Value::Vec3(Vec3::ZERO)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 6.
fn b3(f: &mut F<'_>) -> Step {
    // node 8: get "p.quat"
    f.charge()?;
    f.host_get(2, Reg(2)).map_err(|e| rt::at_node(8, e))?;
    // node 7: call "fx.spin"
    f.charge()?;
    f.host_call(3, &[f.get(Reg(2)), Value::Float(-0.0)], Some(Reg(1))).map_err(|e| rt::at_node(7, e))?;
    // node 6: set "p.quat"
    f.charge()?;
    f.host_set(2, f.get(Reg(1))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    // node 9: Int to Float
    f.charge()?;
    let r9: f64 = f.float(Reg(0));
    f.set(Reg(9), Value::Float(r9));
    // node 9: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Float(r9)).map_err(|e| rt::at_node(9, e))?;
    // node 9: Copy
    f.charge()?;
    let r3: f64 = r9;
    f.set(Reg(3), Value::Float(r3));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 10.
fn b5(f: &mut F<'_>) -> Step {
    // node 10: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 11.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: IntMul
    f.charge()?;
    let r6: i64 = i64::wrapping_mul(0, 0);
    f.set(Reg(6), Value::Int(r6));
    // node 13: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(13, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 12: IntRem
    f.charge()?;
    let r4: i64 = rt::int_rem(f.int(Reg(0)), r5);
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(0, r4, None)
}
