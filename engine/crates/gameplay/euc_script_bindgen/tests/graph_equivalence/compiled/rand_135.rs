//! Graph `rand_135` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x16c871c7849ec260`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_135`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_135", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x16c871c7849ec260;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(6)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(6));
    let a1 = f.entity(Reg(7));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = r5;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(4), Value::Entity(r4));
    // node 12: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(11));
    let a1 = f.entity(Reg(11));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(10), Value::Entity(r10));
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = r9;
    let a1 = r10;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r8: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(8), Value::Entity(r8));
    // node 6: call "probe::pick", directly
    f.charge()?;
    let a0 = r4;
    let a1 = r8;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(3), Value::Entity(r3));
    // node 15: QuatToEuler
    f.charge()?;
    let r12: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
    f.set(Reg(12), Value::Vec3(r12));
    // node 5: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r12)], None).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 16.
fn b1(f: &mut F<'_>) -> Step {
    // node 17: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    // node 16: set "p.transform"
    f.charge()?;
    f.host_set(3, f.get(Reg(13))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}
