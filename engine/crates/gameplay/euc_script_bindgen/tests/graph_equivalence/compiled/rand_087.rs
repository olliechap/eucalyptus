//! Graph `rand_087` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x18b308c9a6dfb9d2`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_087`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_087", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x18b308c9a6dfb9d2;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.bool"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 4: set "p.bool"
    f.charge()?;
    f.host_set(0, f.get(Reg(3))).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 8: time
    f.charge()?;
    let r4: f64 = f.game_seconds();
    f.set(Reg(4), Value::Float(r4));
    let r5: i64 = f.tick();
    f.set(Reg(5), Value::Int(r5));
    // node 7: set "p.int"
    f.charge()?;
    f.host_set(1, Value::Int(r5)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    // node 13: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(9)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Vec2Length
    f.charge()?;
    let r8: f64 = f64::from(f.vec2(Reg(9)).length());
    f.set(Reg(8), Value::Float(r8));
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 16: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 14: FloatClamp
    f.charge()?;
    let r10: f64 = rt::float_clamp(f.float(Reg(0)), f.float(Reg(11)), r12);
    f.set(Reg(10), Value::Float(r10));
    // node 18: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(15)).map_err(|e| rt::at_node(18, e))?;
    // node 19: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(19, e))?;
    // node 17: FloatMul
    f.charge()?;
    let r14: f64 = rt::float_mul(f.float(Reg(15)), f.float(Reg(16)));
    f.set(Reg(14), Value::Float(r14));
    // node 11: Make Vec4
    f.charge()?;
    let r7: Vec4 = Vec4::new(r8 as f32, r10 as f32, -42.125, r14 as f32);
    f.set(Reg(7), Value::Vec4(r7));
    // node 10: Vec4Sub
    f.charge()?;
    let r6: Vec4 = Vec4::new(10.0, 0.5, 2.0, 2.0) - r7;
    f.set(Reg(6), Value::Vec4(r6));
    // node 9: set "p.vec4"
    f.charge()?;
    f.host_set(2, Value::Vec4(r6)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
