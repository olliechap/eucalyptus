//! Graph `rand_185` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8804f46e0a9acaf4`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_185`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_185", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8804f46e0a9acaf4;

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
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-1.0, -1.0, 0.5, 2.0)))
        .variable("v2", PinType::Int, Value::Int(0))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::new(0.5, 0.125, 1.0)))
        .delay(7)
        .gate(30, true)
        .host_items(&["fx.note", "p.entity", "probe::place", "p.transform", "p.vec2", "p.vec4", "p.vec3", "fx.wrong", "p.quat", "p.int", "probe::weigh", "probe::tag", "p.float"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(2)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(6)), &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .delay_block(7, 0, Some(BlockId(1)))
        .block(8)
        .block(9)
        .block(22)
        .block(25)
        .block(28)
        .block(30)
        .block(30)
        .block(30)
        .block(30)
        .block(31)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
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
        9 => b9::<ALL>(f),
        10 => b10::<ALL>(f),
        11 => b11::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(0, f.int(Reg(1)), Some(BlockId(1)))
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(3)), Some(BlockId(5))]))
}

/// Block 3, from node 9.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(10, e))?;
    // node 14: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(15, e))?;
    // node 16: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(9)).map_err(|e| rt::at_node(16, e))?;
    // node 17: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 13: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(7));
    let a1 = f.vec2(Reg(8));
    let a2 = f.vec4(Reg(9));
    let a3 = r10;
    f.direct_call();
    let r6: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(6), Value::Transform(r6));
    }
    // node 18: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(18, e))?;
    // node 20: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 19: BreakVec3
    f.charge()?;
    let r13: f64 = f64::from(f.vec3(Reg(16)).x);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: f64 = f64::from(f.vec3(Reg(16)).y);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(f.vec3(Reg(16)).z);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    // node 12: call "probe::place", directly
    f.charge()?;
    let a0 = r6;
    let a1 = f.vec2(Reg(12));
    let a2 = Vec4::ZERO;
    let a3 = r14;
    f.direct_call();
    let r5: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(5), Value::Transform(r5));
    }
    // node 21: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(17)).map_err(|e| rt::at_node(21, e))?;
    // node 11: TransformPoint
    f.charge()?;
    let r4: Vec3 = r5.transform_point(f.vec3(Reg(17)));
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    // node 9: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(3)), Value::Vec3(r4)], None).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 22.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: get "p.quat"
    f.charge()?;
    f.host_get(8, Reg(23)).map_err(|e| rt::at_node(24, e))?;
    // node 23: Break Quat
    f.charge()?;
    let r19: f64 = f64::from(f.quat(Reg(23)).x);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    let r20: f64 = f64::from(f.quat(Reg(23)).y);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(f.quat(Reg(23)).z);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(f.quat(Reg(23)).w);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 22: call "fx.wrong"
    f.charge()?;
    f.host_call(7, &[Value::Float(r22)], Some(Reg(18))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 25.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: get "p.quat"
    f.charge()?;
    f.host_get(8, Reg(23)).map_err(|e| rt::at_node(24, e))?;
    // node 23: Break Quat
    f.charge()?;
    let r19: f64 = f64::from(f.quat(Reg(23)).x);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    let r20: f64 = f64::from(f.quat(Reg(23)).y);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(f.quat(Reg(23)).z);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(f.quat(Reg(23)).w);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 27: call "probe::weigh", directly
    f.charge()?;
    let a0 = r22;
    let a1 = f.int(Reg(1));
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(27, rt::arg_failed("probe::weigh", "y", e)))?;
    let r25: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    // node 26: FloatRound
    f.charge()?;
    let r24: i64 = rt::round_to_int(r25);
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    // node 25: set "p.int"
    f.charge()?;
    f.host_set(9, Value::Int(r24)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 6, from node 28.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(26)).map_err(|e| rt::at_node(29, e))?;
    // node 28: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(26)), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 7, from node 30.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(11)))
}

/// Block 8, from node 30.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(11)))
}

/// Block 9, from node 30.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(11)))
}

/// Block 10, from node 30.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(11)))
}

/// Block 11, from node 31.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 33: time
    f.charge()?;
    let r29: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    let r30: i64 = f.tick();
    if ALL {
        f.set(Reg(30), Value::Int(r30));
    }
    // node 34: get "p.float"
    f.charge()?;
    f.host_get(12, Reg(31)).map_err(|e| rt::at_node(34, e))?;
    // node 32: Le
    f.charge()?;
    let r28: bool = r29 <= f.float(Reg(31));
    if ALL {
        f.set(Reg(28), Value::Bool(r28));
    }
    // node 31: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = r28;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(31, rt::arg_failed("probe::tag", "e", e)))?;
    let r27: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(27), Value::Entity(r27));
    }
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
