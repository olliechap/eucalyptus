//! Graph `rand_070` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0ac70569b969436c`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_070`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_070", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0ac70569b969436c;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 2.
fn b0(f: &mut F<'_>) -> Step {
    // node 3: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(1)).map_err(|e| rt::at_node(3, e))?;
    // node 2: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(1))).map_err(|e| rt::at_node(2, e))?;
    // node 2: Copy
    f.charge()?;
    f.set(Reg(0), f.get(Reg(1)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    // node 8: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(8, e))?;
    // node 7: Break Vec4
    f.charge()?;
    let r5: f64 = f64::from(f.vec4(Reg(9)).x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(f.vec4(Reg(9)).y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec4(Reg(9)).z);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec4(Reg(9)).w);
    f.set(Reg(8), Value::Float(r8));
    // node 6: FloatSub
    f.charge()?;
    let r4: f64 = rt::float_sub(r6, r8);
    f.set(Reg(4), Value::Float(r4));
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(13)).map_err(|e| rt::at_node(12, e))?;
    // node 10: FloatMin
    f.charge()?;
    let r11: f64 = rt::float_min(f.float(Reg(12)), f.float(Reg(13)));
    f.set(Reg(11), Value::Float(r11));
    // node 14: get "p.quat"
    f.charge()?;
    f.host_get(2, Reg(18)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Quat
    f.charge()?;
    let r14: f64 = f64::from(f.quat(Reg(18)).x);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(f.quat(Reg(18)).y);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(f.quat(Reg(18)).z);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(f.quat(Reg(18)).w);
    f.set(Reg(17), Value::Float(r17));
    // node 9: FloatDiv
    f.charge()?;
    let r10: f64 = rt::float_div(r11, r17);
    f.set(Reg(10), Value::Float(r10));
    // node 5: FloatDiv
    f.charge()?;
    let r3: f64 = rt::float_div(r4, r10);
    f.set(Reg(3), Value::Float(r3));
    // node 4: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[Value::Float(r3)], Some(Reg(2))).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}
