//! Graph `rand_057` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb327d5af0205bf6b`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_057`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_057", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb327d5af0205bf6b;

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

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 10: IntSub
    f.charge()?;
    let r7: i64 = i64::wrapping_sub(f.int(Reg(8)), f.int(Reg(9)));
    f.set(Reg(7), Value::Int(r7));
    // node 9: IntSub
    f.charge()?;
    let r6: i64 = i64::wrapping_sub(r7, f.int(Reg(9)));
    f.set(Reg(6), Value::Int(r6));
    // node 8: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(-5, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 7: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[Value::Int(r5)], Some(Reg(4))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1(f: &mut F<'_>) -> Step {
    // node 14: BreakVec3
    f.charge()?;
    let r10: f64 = f64::from(Vec3::ZERO.x);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(Vec3::ZERO.y);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(Vec3::ZERO.z);
    f.set(Reg(12), Value::Float(r12));
    // node 13: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(r10)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 3, from node 16.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if false { Some(BlockId(4)) } else { Some(BlockId(7)) })
}

/// Block 4, from node 17.
fn b4(f: &mut F<'_>) -> Step {
    // node 21: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(19)).map_err(|e| rt::at_node(21, e))?;
    // node 20: BreakVec3
    f.charge()?;
    let r16: f64 = f64::from(f.vec3(Reg(19)).x);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(f.vec3(Reg(19)).y);
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = f64::from(f.vec3(Reg(19)).z);
    f.set(Reg(18), Value::Float(r18));
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(23)).map_err(|e| rt::at_node(23, e))?;
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 10: IntSub
    f.charge()?;
    let r7: i64 = i64::wrapping_sub(f.int(Reg(8)), f.int(Reg(9)));
    f.set(Reg(7), Value::Int(r7));
    // node 9: IntSub
    f.charge()?;
    let r6: i64 = i64::wrapping_sub(r7, f.int(Reg(9)));
    f.set(Reg(6), Value::Int(r6));
    // node 8: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(-5, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 22: Int to Float
    f.charge()?;
    let r48: f64 = rt::widen(r5);
    f.set(Reg(48), Value::Float(r48));
    // node 22: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(23)), r48 as f32);
    let r20: Vec3 = wind.0;
    f.set(Reg(20), Value::Vec3(r20));
    let r21: f64 = wind.1;
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = wind.2;
    f.set(Reg(22), Value::Float(r22));
    // node 19: Make Vec2
    f.charge()?;
    let r15: Vec2 = Vec2::new(r17 as f32, r21 as f32);
    f.set(Reg(15), Value::Vec2(r15));
    // node 18: Vec2Length
    f.charge()?;
    let r14: f64 = f64::from(r15.length());
    f.set(Reg(14), Value::Float(r14));
    // node 17: call "fx.wrong"
    f.charge()?;
    f.host_call(3, &[Value::Float(r14)], Some(Reg(13))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 24.
fn b5(f: &mut F<'_>) -> Step {
    // node 24: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 25.
fn b6(f: &mut F<'_>) -> Step {
    // node 29: get "p.transform"
    f.charge()?;
    f.host_get(6, Reg(29)).map_err(|e| rt::at_node(29, e))?;
    // node 28: TransformInverse
    f.charge()?;
    let r28: Transform = f.transform(Reg(29)).inverse();
    f.set(Reg(28), Value::Transform(r28));
    // node 27: Break Transform
    f.charge()?;
    let r25: Vec3 = r28.translation;
    f.set(Reg(25), Value::Vec3(r25));
    let r26: Quat = r28.rotation;
    f.set(Reg(26), Value::Quat(r26));
    let r27: Vec3 = r28.scale;
    f.set(Reg(27), Value::Vec3(r27));
    // node 32: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(32)).map_err(|e| rt::at_node(32, e))?;
    // node 31: Int to Float
    f.charge()?;
    let r50: f64 = f.float(Reg(32));
    f.set(Reg(50), Value::Float(r50));
    // node 31: QuatFromAxisAngle
    f.charge()?;
    let r31: Quat = rt::quat_from_axis_angle(Vec3::new(10.0, 0.0, 1.0), r50 as f32);
    f.set(Reg(31), Value::Quat(r31));
    // node 30: QuatInverse
    f.charge()?;
    let r30: Quat = r31.inverse();
    f.set(Reg(30), Value::Quat(r30));
    // node 35: get "p.vec2"
    f.charge()?;
    f.host_get(7, Reg(36)).map_err(|e| rt::at_node(35, e))?;
    // node 34: Break Vec2
    f.charge()?;
    let r34: f64 = f64::from(f.vec2(Reg(36)).x);
    f.set(Reg(34), Value::Float(r34));
    let r35: f64 = f64::from(f.vec2(Reg(36)).y);
    f.set(Reg(35), Value::Float(r35));
    // node 37: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(40)).map_err(|e| rt::at_node(37, e))?;
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 10: IntSub
    f.charge()?;
    let r7: i64 = i64::wrapping_sub(f.int(Reg(8)), f.int(Reg(9)));
    f.set(Reg(7), Value::Int(r7));
    // node 36: Int to Float
    f.charge()?;
    let r51: f64 = rt::widen(r7);
    f.set(Reg(51), Value::Float(r51));
    // node 36: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(40)), r51 as f32);
    let r37: Vec3 = wind.0;
    f.set(Reg(37), Value::Vec3(r37));
    let r38: f64 = wind.1;
    f.set(Reg(38), Value::Float(r38));
    let r39: f64 = wind.2;
    f.set(Reg(39), Value::Float(r39));
    // node 33: FloatAdd
    f.charge()?;
    let r33: f64 = rt::float_add(r34, r38);
    f.set(Reg(33), Value::Float(r33));
    // node 26: QuatSlerp
    f.charge()?;
    let r24: Quat = r26.slerp(r30, r33 as f32);
    f.set(Reg(24), Value::Quat(r24));
    // node 25: set "p.quat"
    f.charge()?;
    f.host_set(5, Value::Quat(r24)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 38.
fn b7(f: &mut F<'_>) -> Step {
    // node 38: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(4))], Some(Reg(41))).map_err(|e| rt::at_node(38, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 39.
fn b8(f: &mut F<'_>) -> Step {
    // node 40: get "p.vec4"
    f.charge()?;
    f.host_get(8, Reg(43)).map_err(|e| rt::at_node(40, e))?;
    // node 39: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(43))).map_err(|e| rt::at_node(39, e))?;
    // node 39: Copy
    f.charge()?;
    f.set(Reg(42), f.get(Reg(43)));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
