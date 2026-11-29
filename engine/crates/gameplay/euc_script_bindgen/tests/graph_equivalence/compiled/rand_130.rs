//! Graph `rand_130` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x70a4f78d3980e8fe`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_130`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_130", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x70a4f78d3980e8fe;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(9, e))?;
    // node 8: Break Transform
    f.charge()?;
    let r5: Vec3 = f.transform(Reg(8)).translation;
    f.set(Reg(5), Value::Vec3(r5));
    let r6: Quat = f.transform(Reg(8)).rotation;
    f.set(Reg(6), Value::Quat(r6));
    let r7: Vec3 = f.transform(Reg(8)).scale;
    f.set(Reg(7), Value::Vec3(r7));
    // node 7: QuatMul
    f.charge()?;
    let r4: Quat = Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 } * r6;
    f.set(Reg(4), Value::Quat(r4));
    // node 6: QuatRotate
    f.charge()?;
    let r3: Vec3 = r4.rotate(Vec3::new(1.0, 0.0, 10.0));
    f.set(Reg(3), Value::Vec3(r3));
    // node 5: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(2)), Value::Vec3(r3)], None).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 3, from node 12.
fn b3(f: &mut F<'_>) -> Step {
    // node 14: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(0, f.int(Reg(11)));
    f.set(Reg(10), Value::Int(r10));
    // node 12: call "fx.fail"
    f.charge()?;
    f.host_call(1, &[Value::Int(r10)], Some(Reg(9))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 15.
fn b4(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(13));
    let a1 = f.entity(Reg(13));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r12: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(12), Value::Entity(r12));
    // node 15: set "p.entity"
    f.charge()?;
    f.host_set(3, Value::Entity(r12)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
