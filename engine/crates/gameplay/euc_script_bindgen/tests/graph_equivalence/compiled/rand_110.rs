//! Graph `rand_110` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xffe39bf62d423e82`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_110`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_110", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xffe39bf62d423e82;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        6 => b6(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(8, e))?;
    // node 7: Break Vec2
    f.charge()?;
    let r5: f64 = f64::from(f.vec2(Reg(7)).x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(f.vec2(Reg(7)).y);
    f.set(Reg(6), Value::Float(r6));
    // node 6: FloatAbs
    f.charge()?;
    let r4: f64 = f64::abs(r5);
    f.set(Reg(4), Value::Float(r4));
    // node 5: FloatFloor
    f.charge()?;
    let r3: i64 = rt::floor_to_int(r4);
    f.set(Reg(3), Value::Int(r3));
    // node 4: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[Value::Int(r3)], Some(Reg(2))).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 9.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if true { Some(BlockId(2)) } else { None })
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    // node 13: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Break Transform
    f.charge()?;
    let r8: Vec3 = f.transform(Reg(11)).translation;
    f.set(Reg(8), Value::Vec3(r8));
    let r9: Quat = f.transform(Reg(11)).rotation;
    f.set(Reg(9), Value::Quat(r9));
    let r10: Vec3 = f.transform(Reg(11)).scale;
    f.set(Reg(10), Value::Vec3(r10));
    // node 11: set "p.quat"
    f.charge()?;
    f.host_set(2, Value::Quat(r9)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 14.
fn b4(f: &mut F<'_>) -> Step {
    // node 14: call "probe::twice"
    f.charge()?;
    f.host_call(4, &[], Some(Reg(12))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 15.
fn b5(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(7, Reg(14)).map_err(|e| rt::at_node(17, e))?;
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(14));
    let a1 = f.entity(Reg(14));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r13: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(13), Value::Entity(r13));
    // node 19: TransformInverse
    f.charge()?;
    let r18: Transform = Transform::IDENTITY.inverse();
    f.set(Reg(18), Value::Transform(r18));
    // node 18: Break Transform
    f.charge()?;
    let r15: Vec3 = r18.translation;
    f.set(Reg(15), Value::Vec3(r15));
    let r16: Quat = r18.rotation;
    f.set(Reg(16), Value::Quat(r16));
    let r17: Vec3 = r18.scale;
    f.set(Reg(17), Value::Vec3(r17));
    // node 15: call "fx.note"
    f.charge()?;
    f.host_call(5, &[Value::Entity(r13), Value::Vec3(r17)], None).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(9, Reg(24)).map_err(|e| rt::at_node(23, e))?;
    // node 22: QuatFromEuler
    f.charge()?;
    let r23: Quat = rt::quat_from_euler(f.vec3(Reg(24)));
    f.set(Reg(23), Value::Quat(r23));
    // node 21: Break Quat
    f.charge()?;
    let r19: f64 = f64::from(r23.x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(r23.y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(r23.z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(r23.w);
    f.set(Reg(22), Value::Float(r22));
    // node 20: set "p.float"
    f.charge()?;
    f.host_set(8, Value::Float(r19)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
