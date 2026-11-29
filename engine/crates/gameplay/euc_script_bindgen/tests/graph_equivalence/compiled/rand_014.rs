//! Graph `rand_014` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfaa32535417daaa0`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_014`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_014", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfaa32535417daaa0;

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
        7 => b7(f),
        8 => b8(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), Some(BlockId(2))]))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 12: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 11: Int to Float
    f.charge()?;
    let r27: f64 = f.float(Reg(8));
    f.set(Reg(27), Value::Float(r27));
    // node 11: FloatMax
    f.charge()?;
    let r7: f64 = rt::float_max(r27, 0.0);
    f.set(Reg(7), Value::Float(r7));
    // node 9: Vec2Scale
    f.charge()?;
    let r5: Vec2 = f.vec2(Reg(6)) * r7 as f32;
    f.set(Reg(5), Value::Vec2(r5));
    // node 8: Break Vec2
    f.charge()?;
    let r3: f64 = f64::from(r5.x);
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = f64::from(r5.y);
    f.set(Reg(4), Value::Float(r4));
    // node 7: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[Value::Float(r3)], Some(Reg(2))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 13.
fn b3(f: &mut F<'_>) -> Step {
    // node 13: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 14.
fn b4(f: &mut F<'_>) -> Step {
    // node 16: Vec2Length
    f.charge()?;
    let r10: f64 = f64::from(Vec2::new(0.5, 10.0).length());
    f.set(Reg(10), Value::Float(r10));
    // node 15: FloatFloor
    f.charge()?;
    let r9: i64 = rt::floor_to_int(r10);
    f.set(Reg(9), Value::Int(r9));
    // node 14: set "p.int"
    f.charge()?;
    f.host_set(2, Value::Int(r9)).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 17.
fn b5(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 12: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 11: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(8));
    f.set(Reg(30), Value::Float(r30));
    // node 11: FloatMax
    f.charge()?;
    let r7: f64 = rt::float_max(r30, 0.0);
    f.set(Reg(7), Value::Float(r7));
    // node 9: Vec2Scale
    f.charge()?;
    let r5: Vec2 = f.vec2(Reg(6)) * r7 as f32;
    f.set(Reg(5), Value::Vec2(r5));
    // node 17: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Vec2(r5)).map_err(|e| rt::at_node(17, e))?;
    // node 17: Copy
    f.charge()?;
    let r11: Vec2 = r5;
    f.set(Reg(11), Value::Vec2(r11));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 18.
fn b6(f: &mut F<'_>) -> Step {
    // node 18: call "fx.count"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(12))).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 19.
fn b7(f: &mut F<'_>) -> Step {
    // node 23: get "p.transform"
    f.charge()?;
    f.host_get(5, Reg(18)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Break Transform
    f.charge()?;
    let r15: Vec3 = f.transform(Reg(18)).translation;
    f.set(Reg(15), Value::Vec3(r15));
    let r16: Quat = f.transform(Reg(18)).rotation;
    f.set(Reg(16), Value::Quat(r16));
    let r17: Vec3 = f.transform(Reg(18)).scale;
    f.set(Reg(17), Value::Vec3(r17));
    // node 21: QuatFromEuler
    f.charge()?;
    let r14: Quat = rt::quat_from_euler(r17);
    f.set(Reg(14), Value::Quat(r14));
    // node 20: QuatToEuler
    f.charge()?;
    let r13: Vec3 = rt::quat_to_euler(r14);
    f.set(Reg(13), Value::Vec3(r13));
    // node 19: set "p.vec3"
    f.charge()?;
    f.host_set(4, Value::Vec3(r13)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 24.
fn b8(f: &mut F<'_>) -> Step {
    // node 28: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(23)).map_err(|e| rt::at_node(28, e))?;
    // node 27: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(23));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(27, rt::arg_failed("probe::pick", "b", e)))?;
    let r22: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(22), Value::Entity(r22));
    // node 29: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(24)).map_err(|e| rt::at_node(29, e))?;
    // node 26: call "probe::pick", directly
    f.charge()?;
    let a0 = r22;
    let a1 = f.entity(Reg(24));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(26, rt::arg_failed("probe::pick", "b", e)))?;
    let r21: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(21), Value::Entity(r21));
    // node 30: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(25)).map_err(|e| rt::at_node(30, e))?;
    // node 25: call "probe::pick", directly
    f.charge()?;
    let a0 = r21;
    let a1 = f.entity(Reg(25));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(25, rt::arg_failed("probe::pick", "b", e)))?;
    let r20: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(20), Value::Entity(r20));
    // node 31: get "p.bool"
    f.charge()?;
    f.host_get(9, Reg(26)).map_err(|e| rt::at_node(31, e))?;
    // node 24: call "probe::tag", directly
    f.charge()?;
    let a0 = r20;
    let a1 = f.boolean(Reg(26));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(24, rt::arg_failed("probe::tag", "e", e)))?;
    let r19: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(19), Value::Entity(r19));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
