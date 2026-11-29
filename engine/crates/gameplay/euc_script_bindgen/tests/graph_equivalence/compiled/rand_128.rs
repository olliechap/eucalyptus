//! Graph `rand_128` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xf990b5b1edb2a250`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_128`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_128", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xf990b5b1edb2a250;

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
        9 => b9(f),
        10 => b10(f),
        11 => b11(f),
        12 => b12(f),
        13 => b13(f),
        14 => b14(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: BreakVec3
    f.charge()?;
    let r6: f64 = f64::from(f.vec3(Reg(9)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec3(Reg(9)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec3(Reg(9)).z);
    f.set(Reg(8), Value::Float(r8));
    // node 13: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    f.set(Reg(11), Value::Float(r11));
    let r12: i64 = f.tick();
    f.set(Reg(12), Value::Int(r12));
    // node 12: IntMax
    f.charge()?;
    let r10: i64 = i64::max(r12, 0);
    f.set(Reg(10), Value::Int(r10));
    // node 9: Int to Float
    f.charge()?;
    let r38: f64 = rt::widen(r10);
    f.set(Reg(38), Value::Float(r38));
    // node 9: Ge
    f.charge()?;
    let r5: bool = r8 >= r38;
    f.set(Reg(5), Value::Bool(r5));
    // node 14: Break Transform
    f.charge()?;
    let r13: Vec3 = Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }.translation;
    f.set(Reg(13), Value::Vec3(r13));
    let r14: Quat = Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }.rotation;
    f.set(Reg(14), Value::Quat(r14));
    let r15: Vec3 = Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }.scale;
    f.set(Reg(15), Value::Vec3(r15));
    // node 8: call "fx.pick"
    f.charge()?;
    f.host_call(2, &[Value::Bool(r5), Value::Vec3(r13), Value::Vec3(Vec3::ZERO)], Some(Reg(4))).map_err(|e| rt::at_node(8, e))?;
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(3)), f.get(Reg(4))], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 15.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(3)))
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(3)))
}

/// Block 3, from node 16.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: set "p.transform"
    f.charge()?;
    f.host_set(4, Value::Transform(Transform::IDENTITY)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 17.
fn b4(f: &mut F<'_>) -> Step {
    // node 17: call "fx.fail"
    f.charge()?;
    f.host_call(5, &[Value::Int(-5)], Some(Reg(16))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 18.
fn b5(f: &mut F<'_>) -> Step {
    // node 22: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(22)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.quat"
    f.charge()?;
    f.host_get(7, Reg(23)).map_err(|e| rt::at_node(23, e))?;
    // node 21: Make Transform
    f.charge()?;
    let r21: Transform = Transform { translation: f.vec3(Reg(22)), rotation: f.quat(Reg(23)), scale: Vec3::new(-3.25, 0.0, 0.5) };
    f.set(Reg(21), Value::Transform(r21));
    // node 20: Break Transform
    f.charge()?;
    let r18: Vec3 = r21.translation;
    f.set(Reg(18), Value::Vec3(r18));
    let r19: Quat = r21.rotation;
    f.set(Reg(19), Value::Quat(r19));
    let r20: Vec3 = r21.scale;
    f.set(Reg(20), Value::Vec3(r20));
    // node 26: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(26)).map_err(|e| rt::at_node(26, e))?;
    // node 25: TransformInverse
    f.charge()?;
    let r25: Transform = f.transform(Reg(26)).inverse();
    f.set(Reg(25), Value::Transform(r25));
    // node 24: TransformPoint
    f.charge()?;
    let r24: Vec3 = r25.transform_point(Vec3::new(-1.0, 0.125, -1.0));
    f.set(Reg(24), Value::Vec3(r24));
    // node 19: call "probe::turn", directly
    f.charge()?;
    let a0 = r19;
    let a1 = r24;
    f.direct_call();
    let r17: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(17), Value::Vec3(r17));
    // node 18: set "p.vec3"
    f.charge()?;
    f.host_set(3, Value::Vec3(r17)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 27.
fn b6(f: &mut F<'_>) -> Step {
    // node 28: get "p.int"
    f.charge()?;
    f.host_get(8, Reg(27)).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, f.int(Reg(27)), Some(BlockId(7)))
}

/// Block 7, from node 29.
fn b7(f: &mut F<'_>) -> Step {
    // node 30: get "p.vec4"
    f.charge()?;
    f.host_get(9, Reg(28)).map_err(|e| rt::at_node(30, e))?;
    // node 29: set "p.vec4"
    f.charge()?;
    f.host_set(9, f.get(Reg(28))).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 8, from node 31.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(2, GateAction::Enter, None)
}

/// Block 9, from node 31.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(2, GateAction::Open, None)
}

/// Block 10, from node 31.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(2, GateAction::Close, None)
}

/// Block 11, from node 31.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(2, GateAction::Toggle, None)
}

/// Block 12, from node 32.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(3, false, Some(BlockId(14)))
}

/// Block 13, from node 32.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(3, true, Some(BlockId(14)))
}

/// Block 14, from node 33.
fn b14(f: &mut F<'_>) -> Step {
    // node 37: get "p.vec4"
    f.charge()?;
    f.host_get(9, Reg(35)).map_err(|e| rt::at_node(37, e))?;
    // node 38: get "p.vec4"
    f.charge()?;
    f.host_get(9, Reg(36)).map_err(|e| rt::at_node(38, e))?;
    // node 36: Vec4Sub
    f.charge()?;
    let r34: Vec4 = f.vec4(Reg(35)) - f.vec4(Reg(36));
    f.set(Reg(34), Value::Vec4(r34));
    // node 35: Break Vec4
    f.charge()?;
    let r30: f64 = f64::from(r34.x);
    f.set(Reg(30), Value::Float(r30));
    let r31: f64 = f64::from(r34.y);
    f.set(Reg(31), Value::Float(r31));
    let r32: f64 = f64::from(r34.z);
    f.set(Reg(32), Value::Float(r32));
    let r33: f64 = f64::from(r34.w);
    f.set(Reg(33), Value::Float(r33));
    // node 34: Le
    f.charge()?;
    let r29: bool = r33 <= r32;
    f.set(Reg(29), Value::Bool(r29));
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(if r29 { None } else { None })
}
