//! Graph `rand_120` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7376d8fe23e8552a`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_120`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_120", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7376d8fe23e8552a;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 10: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 12: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 13: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 14: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 11: QuatSlerp
    f.charge()?;
    let r9: Quat = f.quat(Reg(10)).slerp(f.quat(Reg(11)), r12 as f32);
    f.set(Reg(9), Value::Quat(r9));
    // node 9: Make Transform
    f.charge()?;
    let r7: Transform = Transform { translation: f.vec3(Reg(8)), rotation: r9, scale: f.vec3(Reg(8)) };
    f.set(Reg(7), Value::Transform(r7));
    // node 8: Break Transform
    f.charge()?;
    let r4: Vec3 = r7.translation;
    f.set(Reg(4), Value::Vec3(r4));
    let r5: Quat = r7.rotation;
    f.set(Reg(5), Value::Quat(r5));
    let r6: Vec3 = r7.scale;
    f.set(Reg(6), Value::Vec3(r6));
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(3)), Value::Vec3(r4)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 15.
fn b1(f: &mut F<'_>) -> Step {
    // node 15: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 16.
fn b2(f: &mut F<'_>) -> Step {
    // node 18: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    f.set(Reg(15), Value::Float(r15));
    let r16: i64 = f.tick();
    f.set(Reg(16), Value::Int(r16));
    // node 19: time
    f.charge()?;
    let r17: f64 = f.game_seconds();
    f.set(Reg(17), Value::Float(r17));
    let r18: i64 = f.tick();
    f.set(Reg(18), Value::Int(r18));
    // node 17: Ge
    f.charge()?;
    let r14: bool = r15 >= r17;
    f.set(Reg(14), Value::Bool(r14));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r14 { None } else { None })
}
