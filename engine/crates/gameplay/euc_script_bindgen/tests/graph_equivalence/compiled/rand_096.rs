//! Graph `rand_096` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5aa7fd9a5f845287`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_096`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_096", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5aa7fd9a5f845287;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::new(-1.0, -1.0, 0.125, 0.0)),
            Value::Int(5),
            Value::Bool(false),
            Value::Vec3(Vec3::new(2.0, -1.0, 0.5)),
            Value::Int(5),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.5, -3.25)))
        .delay(15)
        .host_items(&["p.vec4", "p.transform", "p.vec2", "p.vec3", "fx.note", "p.entity", "p.quat"])
        .events(&["e2", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(3)])
        .block(5)
        .block(6)
        .block(7)
        .block(14)
        .delay_block(15, 0, Some(BlockId(5)))
        .block(20)
        .block(21)
        .block(25)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        4 => b4::<ALL>(f),
        5 => b5::<ALL>(f),
        6 => b6::<ALL>(f),
        7 => b7::<ALL>(f),
        8 => b8::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(Vec4::new(-1.0, -1.0, 0.125, 0.0))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 10: TransformInverse
    f.charge()?;
    let r9: Transform = f.transform(Reg(10)).inverse();
    if ALL {
        f.set(Reg(9), Value::Transform(r9));
    }
    // node 13: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 12: TransformInverse
    f.charge()?;
    let r11: Transform = f.transform(Reg(12)).inverse();
    if ALL {
        f.set(Reg(11), Value::Transform(r11));
    }
    // node 9: TransformMul
    f.charge()?;
    let r8: Transform = r9.mul_transform(&r11);
    if ALL {
        f.set(Reg(8), Value::Transform(r8));
    }
    // node 8: Break Transform
    f.charge()?;
    let r5: Vec3 = r8.translation;
    if ALL {
        f.set(Reg(5), Value::Vec3(r5));
    }
    let r6: Quat = r8.rotation;
    if ALL {
        f.set(Reg(6), Value::Quat(r6));
    }
    let r7: Vec3 = r8.scale;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 7: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec3(r5)).map_err(|e| rt::at_node(7, e))?;
    // node 7: Copy
    f.charge()?;
    let r4: Vec3 = r5;
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 14.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 15.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: i64 = f.tick();
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 18: IntMax
    f.charge()?;
    let r15: i64 = i64::max(f.int(Reg(1)), r17);
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 17: IntMul
    f.charge()?;
    let r14: i64 = i64::wrapping_mul(5, r15);
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 16: IntMul
    f.charge()?;
    let r13: i64 = i64::wrapping_mul(r14, r14);
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(0, r13, Some(BlockId(5)))
}

/// Block 5, from node 20.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(if false { Some(BlockId(2)) } else { Some(BlockId(6)) })
}

/// Block 6, from node 21.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: i64 = f.tick();
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(22)).map_err(|e| rt::at_node(24, e))?;
    // node 23: BreakVec3
    f.charge()?;
    let r19: f64 = f64::from(f.vec3(Reg(22)).x);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    let r20: f64 = f64::from(f.vec3(Reg(22)).y);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(f.vec3(Reg(22)).z);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    // node 22: Make Vec2
    f.charge()?;
    let r18: Vec2 = Vec2::new(r16 as f32, r21 as f32);
    if ALL {
        f.set(Reg(18), Value::Vec2(r18));
    }
    // node 21: set "p.vec2"
    f.charge()?;
    f.host_set(2, Value::Vec2(r18)).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 25.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(23)).map_err(|e| rt::at_node(26, e))?;
    // node 30: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(27)).map_err(|e| rt::at_node(30, e))?;
    // node 29: Vec3Add
    f.charge()?;
    let r26: Vec3 = f.vec3(Reg(27)) + Vec3::new(2.0, -1.0, 0.5);
    if ALL {
        f.set(Reg(26), Value::Vec3(r26));
    }
    // node 11: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 10: TransformInverse
    f.charge()?;
    let r9: Transform = f.transform(Reg(10)).inverse();
    if ALL {
        f.set(Reg(9), Value::Transform(r9));
    }
    // node 13: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 12: TransformInverse
    f.charge()?;
    let r11: Transform = f.transform(Reg(12)).inverse();
    if ALL {
        f.set(Reg(11), Value::Transform(r11));
    }
    // node 9: TransformMul
    f.charge()?;
    let r8: Transform = r9.mul_transform(&r11);
    if ALL {
        f.set(Reg(8), Value::Transform(r8));
    }
    // node 8: Break Transform
    f.charge()?;
    let r5: Vec3 = r8.translation;
    if ALL {
        f.set(Reg(5), Value::Vec3(r5));
    }
    let r6: Quat = r8.rotation;
    if ALL {
        f.set(Reg(6), Value::Quat(r6));
    }
    let r7: Vec3 = r8.scale;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 32: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(31)).map_err(|e| rt::at_node(32, e))?;
    // node 31: Break Transform
    f.charge()?;
    let r28: Vec3 = f.transform(Reg(31)).translation;
    if ALL {
        f.set(Reg(28), Value::Vec3(r28));
    }
    let r29: Quat = f.transform(Reg(31)).rotation;
    if ALL {
        f.set(Reg(29), Value::Quat(r29));
    }
    let r30: Vec3 = f.transform(Reg(31)).scale;
    if ALL {
        f.set(Reg(30), Value::Vec3(r30));
    }
    // node 28: Make Transform
    f.charge()?;
    let r25: Transform = Transform { translation: r26, rotation: r6, scale: r30 };
    if ALL {
        f.set(Reg(25), Value::Transform(r25));
    }
    // node 33: TransformPoint
    f.charge()?;
    let r32: Vec3 = r9.transform_point(r30);
    if ALL {
        f.set(Reg(32), Value::Vec3(r32));
    }
    // node 27: TransformPoint
    f.charge()?;
    let r24: Vec3 = r25.transform_point(r32);
    if ALL {
        f.set(Reg(24), Value::Vec3(r24));
    }
    // node 25: call "fx.note"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(23)), Value::Vec3(r24)], None).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 34.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: i64 = f.tick();
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 18: IntMax
    f.charge()?;
    let r15: i64 = i64::max(f.int(Reg(1)), r17);
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 17: IntMul
    f.charge()?;
    let r14: i64 = i64::wrapping_mul(5, r15);
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 16: IntMul
    f.charge()?;
    let r13: i64 = i64::wrapping_mul(r14, r14);
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 36: Int to Float
    f.charge()?;
    let r46: f64 = rt::widen(r13);
    if ALL {
        f.set(Reg(46), Value::Float(r46));
    }
    // node 37: time
    f.charge()?;
    let r35: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(35), Value::Float(r35));
    }
    let r36: i64 = f.tick();
    if ALL {
        f.set(Reg(36), Value::Int(r36));
    }
    // node 38: time
    f.charge()?;
    let r37: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(37), Value::Float(r37));
    }
    let r38: i64 = f.tick();
    if ALL {
        f.set(Reg(38), Value::Int(r38));
    }
    // node 36: MakeVec3
    f.charge()?;
    let r34: Vec3 = Vec3::new(r46 as f32, r35 as f32, r37 as f32);
    if ALL {
        f.set(Reg(34), Value::Vec3(r34));
    }
    // node 39: get "p.quat"
    f.charge()?;
    f.host_get(6, Reg(39)).map_err(|e| rt::at_node(39, e))?;
    // node 40: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(40)).map_err(|e| rt::at_node(40, e))?;
    // node 35: Make Transform
    f.charge()?;
    let r33: Transform = Transform { translation: r34, rotation: f.quat(Reg(39)), scale: f.vec3(Reg(40)) };
    if ALL {
        f.set(Reg(33), Value::Transform(r33));
    }
    // node 34: set "p.transform"
    f.charge()?;
    f.host_set(1, Value::Transform(r33)).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
