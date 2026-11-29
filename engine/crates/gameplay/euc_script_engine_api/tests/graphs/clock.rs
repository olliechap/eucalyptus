//! Graph `clock` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd475bffc41965d55`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `clock`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<euc_ecs::World> = CompiledGraph::new("clock", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd475bffc41965d55;

type F<'r> = Frame<'r, euc_ecs::World>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 1: call "euc_weather::time::seconds", directly
    f.charge()?;
    let cx = f.direct_call();
    let r0: f64 = euc_weather::time::seconds(rt::lend(&*cx)).map_err(|e| rt::at_node(1, rt::failed("euc_weather::time::seconds", e)))?;
    f.set(Reg(0), Value::Float(r0));
    // node 6: set variable "seconds"
    f.charge()?;
    f.store_var(0, Value::Float(r0)).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    let r6: f64 = r0;
    f.set(Reg(6), Value::Float(r6));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 2: call "euc_weather::time::hour", directly
    f.charge()?;
    let cx = f.direct_call();
    let r1: f64 = f64::from(euc_weather::time::hour(rt::lend(&*cx)).map_err(|e| rt::at_node(2, rt::failed("euc_weather::time::hour", e)))?);
    f.set(Reg(1), Value::Float(r1));
    // node 7: set variable "hour"
    f.charge()?;
    f.store_var(1, Value::Float(r1)).map_err(|e| rt::at_node(7, e))?;
    // node 7: Copy
    f.charge()?;
    let r7: f64 = r1;
    f.set(Reg(7), Value::Float(r7));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 3: call "euc_weather::time::day_of_year", directly
    f.charge()?;
    let cx = f.direct_call();
    let r2: i64 = i64::from(euc_weather::time::day_of_year(rt::lend(&*cx)).map_err(|e| rt::at_node(3, rt::failed("euc_weather::time::day_of_year", e)))?);
    f.set(Reg(2), Value::Int(r2));
    // node 8: set variable "day_of_year"
    f.charge()?;
    f.store_var(2, Value::Int(r2)).map_err(|e| rt::at_node(8, e))?;
    // node 8: Copy
    f.charge()?;
    let r8: i64 = r2;
    f.set(Reg(8), Value::Int(r8));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    // node 4: call "euc_weather::time::year", directly
    f.charge()?;
    let cx = f.direct_call();
    let r3: i64 = i64::from(euc_weather::time::year(rt::lend(&*cx)).map_err(|e| rt::at_node(4, rt::failed("euc_weather::time::year", e)))?);
    f.set(Reg(3), Value::Int(r3));
    // node 9: set variable "year"
    f.charge()?;
    f.store_var(3, Value::Int(r3)).map_err(|e| rt::at_node(9, e))?;
    // node 9: Copy
    f.charge()?;
    let r9: i64 = r3;
    f.set(Reg(9), Value::Int(r9));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
