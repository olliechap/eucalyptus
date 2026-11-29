//! Graph `rand_055` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x731d3c77fe86cdac`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_055`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_055", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x731d3c77fe86cdac;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(1))], Some(Reg(2))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: BreakVec3
    f.charge()?;
    let r5: f64 = f64::from(Vec3::new(-1.0, 0.5, 2.0).x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(Vec3::new(-1.0, 0.5, 2.0).y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(Vec3::new(-1.0, 0.5, 2.0).z);
    f.set(Reg(7), Value::Float(r7));
    // node 11: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Int to Float
    f.charge()?;
    let r13: f64 = f.float(Reg(9));
    f.set(Reg(13), Value::Float(r13));
    // node 10: FloatMax
    f.charge()?;
    let r8: f64 = rt::float_max(0.0, r13);
    f.set(Reg(8), Value::Float(r8));
    // node 8: Eq
    f.charge()?;
    let r4: bool = r6 == r8;
    f.set(Reg(4), Value::Bool(r4));
    // node 7: BoolXor
    f.charge()?;
    let r3: bool = r4 ^ r4;
    f.set(Reg(3), Value::Bool(r3));
    // node 6: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: call "probe::twice"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(10))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
