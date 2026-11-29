//! Graph `rand_163` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfaaf2e05d33cc5cf`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_163`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_163", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfaaf2e05d33cc5cf;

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
    // node 7: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(5)).map_err(|e| rt::at_node(7, e))?;
    // node 6: Int to Float
    f.charge()?;
    let r12: f64 = f.float(Reg(1));
    f.set(Reg(12), Value::Float(r12));
    // node 6: Vec2Scale
    f.charge()?;
    let r4: Vec2 = f.vec2(Reg(5)) * r12 as f32;
    f.set(Reg(4), Value::Vec2(r4));
    // node 9: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 8: Vec4Sub
    f.charge()?;
    let r6: Vec4 = f.vec4(Reg(7)) - f.vec4(Reg(7));
    f.set(Reg(6), Value::Vec4(r6));
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Vec3Length
    f.charge()?;
    let r8: f64 = f64::from(f.vec3(Reg(9)).length());
    f.set(Reg(8), Value::Float(r8));
    // node 5: call "probe::place", directly
    f.charge()?;
    let a0 = Transform { translation: Vec3::new(1.0, -1.0, -3.25), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 2.0, 1.0) };
    let a1 = r4;
    let a2 = r6;
    let a3 = r8;
    f.direct_call();
    let r3: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(3), Value::Transform(r3));
    // node 4: TransformMul
    f.charge()?;
    let r2: Transform = Transform { translation: Vec3::new(-1.0, 0.125, 0.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(0.5, -1.0, 2.0) }.mul_transform(&r3);
    f.set(Reg(2), Value::Transform(r2));
    // node 3: set "p.transform"
    f.charge()?;
    f.host_set(0, Value::Transform(r2)).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1(f: &mut F<'_>) -> Step {
    // node 12: set "p.int"
    f.charge()?;
    f.host_set(5, Value::Int(0)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 13.
fn b2(f: &mut F<'_>) -> Step {
    // node 13: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
