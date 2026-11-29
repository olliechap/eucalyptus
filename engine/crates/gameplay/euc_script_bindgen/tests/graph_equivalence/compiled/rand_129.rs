//! Graph `rand_129` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd86c161616ce9677`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_129`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_129", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd86c161616ce9677;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: set "p.entity"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 8: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(8, e))?;
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 10: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(7));
    let a1 = f.entity(Reg(8));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(10));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = r6;
    let a1 = r9;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 7: EntityEq
    f.charge()?;
    let r3: bool = f.get(Reg(4)) == Value::Entity(r5);
    f.set(Reg(3), Value::Bool(r3));
    // node 6: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    // node 15: call "fx.count"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(11))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 16.
fn b3(f: &mut F<'_>) -> Step {
    // node 17: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(17, e))?;
    // node 16: set "p.vec2"
    f.charge()?;
    f.host_set(4, f.get(Reg(12))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 18.
fn b4(f: &mut F<'_>) -> Step {
    // node 18: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 19.
fn b5(f: &mut F<'_>) -> Step {
    // node 8: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(8, e))?;
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 10: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(7));
    let a1 = f.entity(Reg(8));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(10));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = r6;
    let a1 = r9;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 7: EntityEq
    f.charge()?;
    let r3: bool = f.get(Reg(4)) == Value::Entity(r5);
    f.set(Reg(3), Value::Bool(r3));
    // node 23: get "p.transform"
    f.charge()?;
    f.host_get(7, Reg(16)).map_err(|e| rt::at_node(23, e))?;
    // node 22: TransformInverse
    f.charge()?;
    let r15: Transform = f.transform(Reg(16)).inverse();
    f.set(Reg(15), Value::Transform(r15));
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(17)).map_err(|e| rt::at_node(24, e))?;
    // node 21: TransformPoint
    f.charge()?;
    let r14: Vec3 = r15.transform_point(f.vec3(Reg(17)));
    f.set(Reg(14), Value::Vec3(r14));
    // node 27: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(27, e))?;
    // node 28: get "p.float"
    f.charge()?;
    f.host_get(8, Reg(21)).map_err(|e| rt::at_node(28, e))?;
    // node 26: QuatFromAxisAngle
    f.charge()?;
    let r19: Quat = rt::quat_from_axis_angle(f.vec3(Reg(20)), f.float(Reg(21)) as f32);
    f.set(Reg(19), Value::Quat(r19));
    // node 29: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(22)).map_err(|e| rt::at_node(29, e))?;
    // node 25: QuatRotate
    f.charge()?;
    let r18: Vec3 = r19.rotate(f.vec3(Reg(22)));
    f.set(Reg(18), Value::Vec3(r18));
    // node 20: call "fx.pick"
    f.charge()?;
    f.host_call(6, &[Value::Bool(r3), Value::Vec3(r14), Value::Vec3(r18)], Some(Reg(13))).map_err(|e| rt::at_node(20, e))?;
    // node 19: set "p.vec3"
    f.charge()?;
    f.host_set(5, f.get(Reg(13))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
