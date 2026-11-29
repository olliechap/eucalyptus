//! Graph `rand_184` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5ce1d78861e28714`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_184`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_184", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5ce1d78861e28714;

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

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 3, from node 5.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(1, true, None)
}

/// Block 4, from node 6.
fn b4(f: &mut F<'_>) -> Step {
    // node 10: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Int to Float
    f.charge()?;
    let r11: f64 = f.float(Reg(4));
    f.set(Reg(11), Value::Float(r11));
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(5)).map_err(|e| rt::at_node(11, e))?;
    // node 12: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    f.set(Reg(6), Value::Float(r6));
    let r7: i64 = f.tick();
    f.set(Reg(7), Value::Int(r7));
    // node 9: Make Vec4
    f.charge()?;
    let r3: Vec4 = Vec4::new(r11 as f32, -42.125, f.float(Reg(5)) as f32, r6 as f32);
    f.set(Reg(3), Value::Vec4(r3));
    // node 14: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(9)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Vec4Sub
    f.charge()?;
    let r8: Vec4 = f.vec4(Reg(9)) - Vec4::new(0.0, 0.0, 0.125, 0.5);
    f.set(Reg(8), Value::Vec4(r8));
    // node 8: Vec4Add
    f.charge()?;
    let r2: Vec4 = r3 + r8;
    f.set(Reg(2), Value::Vec4(r2));
    // node 15: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 7: Vec4Sub
    f.charge()?;
    let r1: Vec4 = r2 - f.vec4(Reg(10));
    f.set(Reg(1), Value::Vec4(r1));
    // node 6: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(r1)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
