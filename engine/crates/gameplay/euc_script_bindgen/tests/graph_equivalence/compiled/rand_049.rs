//! Graph `rand_049` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xeadceafa7d607e4e`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_049`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_049", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xeadceafa7d607e4e;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(5),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, -3.25, 0.5), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, -1.0, -1.0) }))
        .variable("v1", PinType::Int, Value::Int(0))
        .variable("v2", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }))
        .delay(17)
        .host_items(&["p.vec2", "probe::ratio", "p.int", "p.float", "p.transform", "probe::place", "p.vec4", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(2)), &[Reg(0)])
        .block(3)
        .block(4)
        .delay_block(17, 0, Some(BlockId(3)))
        .block(18)
        .block(30)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        4 => b4::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(0)), Some(BlockId(1))]))
}

/// Block 1, from node 4.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(8, e))?;
    // node 9: time
    f.charge()?;
    let r5: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: i64 = f.tick();
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 7: Vec2Scale
    f.charge()?;
    let r3: Vec2 = f.vec2(Reg(4)) * r5 as f32;
    if ALL {
        f.set(Reg(3), Value::Vec2(r3));
    }
    // node 6: Vec2Sub
    f.charge()?;
    let r2: Vec2 = r3 - r3;
    if ALL {
        f.set(Reg(2), Value::Vec2(r2));
    }
    // node 12: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: i64 = f.tick();
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 11: call "probe::ratio", directly
    f.charge()?;
    let a0 = r10;
    let a1 = f.int(Reg(11));
    f.direct_call();
    let r8: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(11, rt::failed("probe::ratio", e)))?;
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(13)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Int to Float
    f.charge()?;
    let r40: f64 = f.float(Reg(13));
    if ALL {
        f.set(Reg(40), Value::Float(r40));
    }
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(14)).map_err(|e| rt::at_node(16, e))?;
    // node 14: FloatDiv
    f.charge()?;
    let r12: f64 = rt::float_div(r40, f.float(Reg(14)));
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    // node 10: Make Vec2
    f.charge()?;
    let r7: Vec2 = Vec2::new(r8 as f32, r12 as f32);
    if ALL {
        f.set(Reg(7), Value::Vec2(r7));
    }
    // node 5: Vec2Sub
    f.charge()?;
    let r1: Vec2 = r2 - r7;
    if ALL {
        f.set(Reg(1), Value::Vec2(r1));
    }
    // node 4: set "p.vec2"
    f.charge()?;
    f.host_set(0, Value::Vec2(r1)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 17.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.delay(0, 5, Some(BlockId(3)))
}

/// Block 3, from node 18.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(18)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(19)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.vec4"
    f.charge()?;
    f.host_get(6, Reg(20)).map_err(|e| rt::at_node(24, e))?;
    // node 25: time
    f.charge()?;
    let r21: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: i64 = f.tick();
    if ALL {
        f.set(Reg(22), Value::Int(r22));
    }
    // node 21: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(18));
    let a1 = f.vec2(Reg(19));
    let a2 = f.vec4(Reg(20));
    let a3 = r21;
    f.direct_call();
    let r17: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(17), Value::Transform(r17));
    }
    // node 27: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(24)).map_err(|e| rt::at_node(27, e))?;
    // node 28: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(25)).map_err(|e| rt::at_node(28, e))?;
    // node 26: Vec2Add
    f.charge()?;
    let r23: Vec2 = f.vec2(Reg(24)) + f.vec2(Reg(25));
    if ALL {
        f.set(Reg(23), Value::Vec2(r23));
    }
    // node 29: time
    f.charge()?;
    let r26: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(26), Value::Float(r26));
    }
    let r27: i64 = f.tick();
    if ALL {
        f.set(Reg(27), Value::Int(r27));
    }
    // node 20: call "probe::place", directly
    f.charge()?;
    let a0 = r17;
    let a1 = r23;
    let a2 = f.vec4(Reg(20));
    let a3 = r26;
    f.direct_call();
    let r16: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(16), Value::Transform(r16));
    }
    // node 19: TransformInverse
    f.charge()?;
    let r15: Transform = r16.inverse();
    if ALL {
        f.set(Reg(15), Value::Transform(r15));
    }
    // node 18: set "p.transform"
    f.charge()?;
    f.host_set(4, Value::Transform(r15)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 30.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 34: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(34)).map_err(|e| rt::at_node(34, e))?;
    // node 33: QuatInverse
    f.charge()?;
    let r33: Quat = f.quat(Reg(34)).inverse();
    if ALL {
        f.set(Reg(33), Value::Quat(r33));
    }
    // node 32: Break Quat
    f.charge()?;
    let r29: f64 = f64::from(r33.x);
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    let r30: f64 = f64::from(r33.y);
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    let r31: f64 = f64::from(r33.z);
    if ALL {
        f.set(Reg(31), Value::Float(r31));
    }
    let r32: f64 = f64::from(r33.w);
    if ALL {
        f.set(Reg(32), Value::Float(r32));
    }
    // node 37: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(39)).map_err(|e| rt::at_node(37, e))?;
    // node 36: Vec3Add
    f.charge()?;
    let r38: Vec3 = f.vec3(Reg(39)) + f.vec3(Reg(39));
    if ALL {
        f.set(Reg(38), Value::Vec3(r38));
    }
    // node 35: BreakVec3
    f.charge()?;
    let r35: f64 = f64::from(r38.x);
    if ALL {
        f.set(Reg(35), Value::Float(r35));
    }
    let r36: f64 = f64::from(r38.y);
    if ALL {
        f.set(Reg(36), Value::Float(r36));
    }
    let r37: f64 = f64::from(r38.z);
    if ALL {
        f.set(Reg(37), Value::Float(r37));
    }
    // node 31: Lt
    f.charge()?;
    let r28: bool = r31 < r35;
    if ALL {
        f.set(Reg(28), Value::Bool(r28));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(if r28 { None } else { None })
}
