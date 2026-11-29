//! Graph `rand_171` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x60c765b233fcd448`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_171`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_171", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x60c765b233fcd448;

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

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: FloatFloor
    f.charge()?;
    let r4: i64 = rt::floor_to_int(f.float(Reg(0)));
    f.set(Reg(4), Value::Int(r4));
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 7: IntAdd
    f.charge()?;
    let r3: i64 = i64::wrapping_add(r4, f.int(Reg(5)));
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r3, Some(BlockId(1)))
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    // node 11: IntMin
    f.charge()?;
    let r6: i64 = i64::min(5000000000, -1);
    f.set(Reg(6), Value::Int(r6));
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(1, r6, Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2(f: &mut F<'_>) -> Step {
    // node 13: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(8))).map_err(|e| rt::at_node(12, e))?;
    // node 12: Copy
    f.charge()?;
    f.set(Reg(7), f.get(Reg(8)));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 14.
fn b3(f: &mut F<'_>) -> Step {
    // node 17: Break Transform
    f.charge()?;
    let r11: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 16: QuatSlerp
    f.charge()?;
    let r10: Quat = r12.slerp(r12, 0.1);
    f.set(Reg(10), Value::Quat(r10));
    // node 18: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 15: QuatMul
    f.charge()?;
    let r9: Quat = r10 * f.quat(Reg(14));
    f.set(Reg(9), Value::Quat(r9));
    // node 14: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r9)).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 19.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), None]))
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    // node 24: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(18)).map_err(|e| rt::at_node(24, e))?;
    // node 25: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(19)).map_err(|e| rt::at_node(25, e))?;
    // node 26: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(26, e))?;
    // node 23: call "fx.pick"
    f.charge()?;
    f.host_call(3, &[f.get(Reg(18)), f.get(Reg(19)), f.get(Reg(20))], Some(Reg(17))).map_err(|e| rt::at_node(23, e))?;
    // node 17: Break Transform
    f.charge()?;
    let r11: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 27: BreakVec3
    f.charge()?;
    let r21: f64 = f64::from(r11.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(r11.y);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(r11.z);
    f.set(Reg(23), Value::Float(r23));
    // node 22: Vec3Scale
    f.charge()?;
    let r16: Vec3 = f.vec3(Reg(17)) * r21 as f32;
    f.set(Reg(16), Value::Vec3(r16));
    // node 28: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(24)).map_err(|e| rt::at_node(28, e))?;
    // node 21: Make Transform
    f.charge()?;
    let r15: Transform = Transform { translation: r16, rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: f.vec3(Reg(24)) };
    f.set(Reg(15), Value::Transform(r15));
    // node 20: set "p.transform"
    f.charge()?;
    f.host_set(2, Value::Transform(r15)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 29.
fn b6(f: &mut F<'_>) -> Step {
    // node 33: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(28)).map_err(|e| rt::at_node(33, e))?;
    // node 32: Vec4Dot
    f.charge()?;
    let r27: f64 = f64::from(f.vec4(Reg(28)).dot(f.vec4(Reg(7))));
    f.set(Reg(27), Value::Float(r27));
    // node 17: Break Transform
    f.charge()?;
    let r11: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 27: BreakVec3
    f.charge()?;
    let r21: f64 = f64::from(r11.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(r11.y);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(r11.z);
    f.set(Reg(23), Value::Float(r23));
    // node 31: Make Vec2
    f.charge()?;
    let r26: Vec2 = Vec2::new(r27 as f32, r22 as f32);
    f.set(Reg(26), Value::Vec2(r26));
    // node 36: get "p.vec2"
    f.charge()?;
    f.host_get(7, Reg(31)).map_err(|e| rt::at_node(36, e))?;
    // node 37: get "p.vec2"
    f.charge()?;
    f.host_get(7, Reg(32)).map_err(|e| rt::at_node(37, e))?;
    // node 35: Vec2Dot
    f.charge()?;
    let r30: f64 = f64::from(f.vec2(Reg(31)).dot(f.vec2(Reg(32))));
    f.set(Reg(30), Value::Float(r30));
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 38: Int to Float
    f.charge()?;
    let r46: f64 = f.float(Reg(5));
    f.set(Reg(46), Value::Float(r46));
    // node 39: time
    f.charge()?;
    let r34: f64 = f.game_seconds();
    f.set(Reg(34), Value::Float(r34));
    let r35: i64 = f.tick();
    f.set(Reg(35), Value::Int(r35));
    // node 38: FloatMul
    f.charge()?;
    let r33: f64 = rt::float_mul(r46, r34);
    f.set(Reg(33), Value::Float(r33));
    // node 34: Int to Float
    f.charge()?;
    let r47: f64 = f.float(Reg(1));
    f.set(Reg(47), Value::Float(r47));
    // node 41: get "p.vec4"
    f.charge()?;
    f.host_get(8, Reg(37)).map_err(|e| rt::at_node(41, e))?;
    // node 40: Vec4Length
    f.charge()?;
    let r36: f64 = f64::from(f.vec4(Reg(37)).length());
    f.set(Reg(36), Value::Float(r36));
    // node 34: Make Vec4
    f.charge()?;
    let r29: Vec4 = Vec4::new(r30 as f32, r33 as f32, r47 as f32, r36 as f32);
    f.set(Reg(29), Value::Vec4(r29));
    // node 30: call "probe::place", directly
    f.charge()?;
    let a0 = Transform::IDENTITY;
    let a1 = r26;
    let a2 = r29;
    let a3 = r34;
    f.direct_call();
    let r25: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(25), Value::Transform(r25));
    // node 29: set "p.transform"
    f.charge()?;
    f.host_set(2, Value::Transform(r25)).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
