//! Graph `rand_138` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x98040d804257f695`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_138`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_138", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x98040d804257f695;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(2)).map_err(|e| rt::at_node(4, e))?;
    // node 3: set "p.entity"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(6)).map_err(|e| rt::at_node(9, e))?;
    // node 8: TransformPoint
    f.charge()?;
    let r5: Vec3 = Transform { translation: Vec3::new(2.0, -3.25, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(1.0, 1.0, 2.0) }.transform_point(f.vec3(Reg(6)));
    f.set(Reg(5), Value::Vec3(r5));
    // node 7: QuatFromEuler
    f.charge()?;
    let r4: Quat = rt::quat_from_euler(r5);
    f.set(Reg(4), Value::Quat(r4));
    // node 6: QuatMul
    f.charge()?;
    let r3: Quat = Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 } * r4;
    f.set(Reg(3), Value::Quat(r3));
    // node 5: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r3)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}
