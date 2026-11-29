//! Graph `fx_world` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x74630acff1041ba7`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_world`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_world", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x74630acff1041ba7;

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
    // node 3: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(3, e))?;
    // node 4: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(4, e))?;
    // node 2: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(5)), f.float(Reg(6)) as f32);
    let r2: Vec3 = wind.0;
    f.set(Reg(2), Value::Vec3(r2));
    let r3: f64 = wind.1;
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = wind.2;
    f.set(Reg(4), Value::Float(r4));
    // node 5: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 3: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(3, e))?;
    // node 4: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(4, e))?;
    // node 2: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(5)), f.float(Reg(6)) as f32);
    let r2: Vec3 = wind.0;
    f.set(Reg(2), Value::Vec3(r2));
    let r3: f64 = wind.1;
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = wind.2;
    f.set(Reg(4), Value::Float(r4));
    // node 7: call "fx.mix"
    f.charge()?;
    f.host_call(2, &[Value::Int(r8), Value::Float(r4)], Some(Reg(9))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    // node 6: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 3: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(3, e))?;
    // node 4: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(4, e))?;
    // node 2: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(5)), f.float(Reg(6)) as f32);
    let r2: Vec3 = wind.0;
    f.set(Reg(2), Value::Vec3(r2));
    let r3: f64 = wind.1;
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = wind.2;
    f.set(Reg(4), Value::Float(r4));
    // node 8: FloatAdd
    f.charge()?;
    let r10: f64 = rt::float_add(r7, r3);
    f.set(Reg(10), Value::Float(r10));
    // node 9: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r10)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
