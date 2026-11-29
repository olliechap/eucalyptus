//! Graph `rand_042` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x60e44e16ef5593fd`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_042`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_042", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x60e44e16ef5593fd;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(8, e))?;
    // node 7: Int to Float
    f.charge()?;
    let r39: f64 = f.float(Reg(3));
    f.set(Reg(39), Value::Float(r39));
    // node 10: time
    f.charge()?;
    let r5: f64 = f.game_seconds();
    f.set(Reg(5), Value::Float(r5));
    let r6: i64 = f.tick();
    f.set(Reg(6), Value::Int(r6));
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 9: FloatMin
    f.charge()?;
    let r4: f64 = rt::float_min(r5, f.float(Reg(7)));
    f.set(Reg(4), Value::Float(r4));
    // node 13: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 14: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    f.set(Reg(11), Value::Float(r11));
    let r12: i64 = f.tick();
    f.set(Reg(12), Value::Int(r12));
    // node 12: IntMax
    f.charge()?;
    let r8: i64 = i64::max(r10, r12);
    f.set(Reg(8), Value::Int(r8));
    // node 7: Int to Float
    f.charge()?;
    let r40: f64 = rt::widen(r8);
    f.set(Reg(40), Value::Float(r40));
    // node 7: MakeVec3
    f.charge()?;
    let r2: Vec3 = Vec3::new(r39 as f32, r4 as f32, r40 as f32);
    f.set(Reg(2), Value::Vec3(r2));
    // node 17: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(15)).map_err(|e| rt::at_node(17, e))?;
    // node 16: TransformPoint
    f.charge()?;
    let r14: Vec3 = f.transform(Reg(15)).transform_point(Vec3::ZERO);
    f.set(Reg(14), Value::Vec3(r14));
    // node 15: QuatFromEuler
    f.charge()?;
    let r13: Quat = rt::quat_from_euler(r14);
    f.set(Reg(13), Value::Quat(r13));
    // node 20: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(18)).map_err(|e| rt::at_node(20, e))?;
    // node 21: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(19)).map_err(|e| rt::at_node(21, e))?;
    // node 19: TransformPoint
    f.charge()?;
    let r17: Vec3 = f.transform(Reg(18)).transform_point(f.vec3(Reg(19)));
    f.set(Reg(17), Value::Vec3(r17));
    // node 18: QuatRotate
    f.charge()?;
    let r16: Vec3 = r13.rotate(r17);
    f.set(Reg(16), Value::Vec3(r16));
    // node 6: Make Transform
    f.charge()?;
    let r1: Transform = Transform { translation: r2, rotation: r13, scale: r16 };
    f.set(Reg(1), Value::Transform(r1));
    // node 5: set "p.transform"
    f.charge()?;
    f.host_set(0, Value::Transform(r1)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 22.
fn b1(f: &mut F<'_>) -> Step {
    // node 26: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(25)).map_err(|e| rt::at_node(26, e))?;
    // node 27: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(26)).map_err(|e| rt::at_node(27, e))?;
    // node 25: TransformPoint
    f.charge()?;
    let r24: Vec3 = f.transform(Reg(25)).transform_point(f.vec3(Reg(26)));
    f.set(Reg(24), Value::Vec3(r24));
    // node 24: BreakVec3
    f.charge()?;
    let r21: f64 = f64::from(r24.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(r24.y);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(r24.z);
    f.set(Reg(23), Value::Float(r23));
    // node 30: time
    f.charge()?;
    let r29: f64 = f.game_seconds();
    f.set(Reg(29), Value::Float(r29));
    let r30: i64 = f.tick();
    f.set(Reg(30), Value::Int(r30));
    // node 31: time
    f.charge()?;
    let r31: f64 = f.game_seconds();
    f.set(Reg(31), Value::Float(r31));
    let r32: i64 = f.tick();
    f.set(Reg(32), Value::Int(r32));
    // node 29: IntDiv
    f.charge()?;
    let r28: i64 = rt::int_div(r30, r32);
    f.set(Reg(28), Value::Int(r28));
    // node 28: call "probe::ratio", directly
    f.charge()?;
    let a0 = i64::MIN;
    let a1 = r28;
    f.direct_call();
    let r27: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(28, rt::failed("probe::ratio", e)))?;
    f.set(Reg(27), Value::Float(r27));
    // node 23: Make Vec4
    f.charge()?;
    let r20: Vec4 = Vec4::new(r21 as f32, r23 as f32, 0.0, r27 as f32);
    f.set(Reg(20), Value::Vec4(r20));
    // node 22: set "p.vec4"
    f.charge()?;
    f.host_set(4, Value::Vec4(r20)).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 32.
fn b2(f: &mut F<'_>) -> Step {
    // node 26: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(25)).map_err(|e| rt::at_node(26, e))?;
    // node 27: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(26)).map_err(|e| rt::at_node(27, e))?;
    // node 25: TransformPoint
    f.charge()?;
    let r24: Vec3 = f.transform(Reg(25)).transform_point(f.vec3(Reg(26)));
    f.set(Reg(24), Value::Vec3(r24));
    // node 24: BreakVec3
    f.charge()?;
    let r21: f64 = f64::from(r24.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(r24.y);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(r24.z);
    f.set(Reg(23), Value::Float(r23));
    // node 30: time
    f.charge()?;
    let r29: f64 = f.game_seconds();
    f.set(Reg(29), Value::Float(r29));
    let r30: i64 = f.tick();
    f.set(Reg(30), Value::Int(r30));
    // node 31: time
    f.charge()?;
    let r31: f64 = f.game_seconds();
    f.set(Reg(31), Value::Float(r31));
    let r32: i64 = f.tick();
    f.set(Reg(32), Value::Int(r32));
    // node 29: IntDiv
    f.charge()?;
    let r28: i64 = rt::int_div(r30, r32);
    f.set(Reg(28), Value::Int(r28));
    // node 28: call "probe::ratio", directly
    f.charge()?;
    let a0 = i64::MIN;
    let a1 = r28;
    f.direct_call();
    let r27: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(28, rt::failed("probe::ratio", e)))?;
    f.set(Reg(27), Value::Float(r27));
    // node 23: Make Vec4
    f.charge()?;
    let r20: Vec4 = Vec4::new(r21 as f32, r23 as f32, 0.0, r27 as f32);
    f.set(Reg(20), Value::Vec4(r20));
    // node 33: Break Vec4
    f.charge()?;
    let r34: f64 = f64::from(r20.x);
    f.set(Reg(34), Value::Float(r34));
    let r35: f64 = f64::from(r20.y);
    f.set(Reg(35), Value::Float(r35));
    let r36: f64 = f64::from(r20.z);
    f.set(Reg(36), Value::Float(r36));
    let r37: f64 = f64::from(r20.w);
    f.set(Reg(37), Value::Float(r37));
    // node 32: call "fx.wrong"
    f.charge()?;
    f.host_call(6, &[Value::Float(r34)], Some(Reg(33))).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 34.
fn b3(f: &mut F<'_>) -> Step {
    // node 35: get "p.entity"
    f.charge()?;
    f.host_get(7, Reg(38)).map_err(|e| rt::at_node(35, e))?;
    // node 34: set "p.entity"
    f.charge()?;
    f.host_set(7, f.get(Reg(38))).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
