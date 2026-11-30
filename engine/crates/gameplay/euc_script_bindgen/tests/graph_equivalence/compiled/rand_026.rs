//! Graph `rand_026` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xac9a45e94d8239ab`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_026`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_026", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xac9a45e94d8239ab;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(1e-7),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(0.125, 10.0, -3.25)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.5, 0.5)))
        .host_items(&["p.quat", "p.float", "p.transform", "fx.mix", "p.vec3"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(22)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: i64 = f.tick();
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 9: QuatFromAxisAngle
    f.charge()?;
    let r5: Quat = rt::quat_from_axis_angle(f.vec3(Reg(6)), r7 as f32);
    if ALL {
        f.set(Reg(5), Value::Quat(r5));
    }
    // node 13: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 12: FloatMul
    f.charge()?;
    let r9: f64 = rt::float_mul(f.float(Reg(10)), 1e-7);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 8: QuatSlerp
    f.charge()?;
    let r4: Quat = r5.slerp(r5, r9 as f32);
    if ALL {
        f.set(Reg(4), Value::Quat(r4));
    }
    // node 16: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(15)).map_err(|e| rt::at_node(16, e))?;
    // node 15: Break Transform
    f.charge()?;
    let r12: Vec3 = f.transform(Reg(15)).translation;
    if ALL {
        f.set(Reg(12), Value::Vec3(r12));
    }
    let r13: Quat = f.transform(Reg(15)).rotation;
    if ALL {
        f.set(Reg(13), Value::Quat(r13));
    }
    let r14: Vec3 = f.transform(Reg(15)).scale;
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    // node 14: QuatFromEuler
    f.charge()?;
    let r11: Quat = rt::quat_from_euler(r12);
    if ALL {
        f.set(Reg(11), Value::Quat(r11));
    }
    // node 19: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    let r19: i64 = f.tick();
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    // node 18: FloatAbs
    f.charge()?;
    let r17: f64 = f64::abs(r18);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 21: get "p.quat"
    f.charge()?;
    f.host_get(0, Reg(24)).map_err(|e| rt::at_node(21, e))?;
    // node 20: Break Quat
    f.charge()?;
    let r20: f64 = f64::from(f.quat(Reg(24)).x);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(f.quat(Reg(24)).y);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(f.quat(Reg(24)).z);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    let r23: f64 = f64::from(f.quat(Reg(24)).w);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    // node 17: FloatClamp
    f.charge()?;
    let r16: f64 = rt::float_clamp(0.0, r17, r23);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 7: QuatSlerp
    f.charge()?;
    let r3: Quat = r4.slerp(r11, r16 as f32);
    if ALL {
        f.set(Reg(3), Value::Quat(r3));
    }
    // node 6: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 22.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    let r19: i64 = f.tick();
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    // node 23: Int to Float
    f.charge()?;
    let r38: f64 = rt::widen(r19);
    if ALL {
        f.set(Reg(38), Value::Float(r38));
    }
    // node 23: FloatRound
    f.charge()?;
    let r26: i64 = rt::round_to_int(r38);
    if ALL {
        f.set(Reg(26), Value::Int(r26));
    }
    // node 27: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(32)).map_err(|e| rt::at_node(27, e))?;
    // node 28: get "p.quat"
    f.charge()?;
    f.host_get(0, Reg(33)).map_err(|e| rt::at_node(28, e))?;
    // node 29: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(34)).map_err(|e| rt::at_node(29, e))?;
    // node 26: Make Transform
    f.charge()?;
    let r31: Transform = Transform { translation: f.vec3(Reg(32)), rotation: f.quat(Reg(33)), scale: f.vec3(Reg(34)) };
    if ALL {
        f.set(Reg(31), Value::Transform(r31));
    }
    // node 30: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(35)).map_err(|e| rt::at_node(30, e))?;
    // node 25: TransformPoint
    f.charge()?;
    let r30: Vec3 = r31.transform_point(f.vec3(Reg(35)));
    if ALL {
        f.set(Reg(30), Value::Vec3(r30));
    }
    // node 24: BreakVec3
    f.charge()?;
    let r27: f64 = f64::from(r30.x);
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    let r28: f64 = f64::from(r30.y);
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    let r29: f64 = f64::from(r30.z);
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    // node 22: call "fx.mix"
    f.charge()?;
    f.host_call(3, &[Value::Int(r26), Value::Float(r28)], Some(Reg(25))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
