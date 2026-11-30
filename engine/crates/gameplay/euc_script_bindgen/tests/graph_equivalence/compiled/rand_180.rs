//! Graph `rand_180` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xe8011e837f2f6207`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_180`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_180", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xe8011e837f2f6207;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(-1.0),
            Value::Float(0.0),
            Value::Bool(true),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::new(-1.0, 0.0, 1.0, -3.25)),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, 0.5, 0.0), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(0.5, -1.0, 1.0) }))
        .gate(7, true)
        .host_items(&["probe::twice", "p.entity", "p.bool", "p.int", "probe::place", "p.transform", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(7)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .block(9)
        .block(11)
        .block(13)
        .block(16)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 7.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 7.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 8.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: set "p.entity"
    f.charge()?;
    f.host_set(1, Value::Entity(None)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 9.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: Le
    f.charge()?;
    let r4: bool = -1.0 <= 0.0;
    if ALL {
        f.set(Reg(4), Value::Bool(r4));
    }
    // node 9: set "p.bool"
    f.charge()?;
    f.host_set(2, Value::Bool(r4)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 7, from node 11.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: BoolNot
    f.charge()?;
    let r5: bool = !true;
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(if r5 { None } else { Some(BlockId(8)) })
}

/// Block 8, from node 13.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(15, e))?;
    // node 14: IntMax
    f.charge()?;
    let r6: i64 = i64::max(f.int(Reg(7)), f.int(Reg(3)));
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 13: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(r6)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 16.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: get "p.transform"
    f.charge()?;
    f.host_get(5, Reg(14)).map_err(|e| rt::at_node(20, e))?;
    // node 19: Break Transform
    f.charge()?;
    let r11: Vec3 = f.transform(Reg(14)).translation;
    if ALL {
        f.set(Reg(11), Value::Vec3(r11));
    }
    let r12: Quat = f.transform(Reg(14)).rotation;
    if ALL {
        f.set(Reg(12), Value::Quat(r12));
    }
    let r13: Vec3 = f.transform(Reg(14)).scale;
    if ALL {
        f.set(Reg(13), Value::Vec3(r13));
    }
    // node 22: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(17)).map_err(|e| rt::at_node(23, e))?;
    // node 21: Vec3Sub
    f.charge()?;
    let r15: Vec3 = f.vec3(Reg(16)) - f.vec3(Reg(17));
    if ALL {
        f.set(Reg(15), Value::Vec3(r15));
    }
    // node 18: Make Transform
    f.charge()?;
    let r10: Transform = Transform { translation: r11, rotation: r12, scale: r15 };
    if ALL {
        f.set(Reg(10), Value::Transform(r10));
    }
    // node 24: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    let r19: i64 = f.tick();
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    // node 17: call "probe::place", directly
    f.charge()?;
    let a0 = r10;
    let a1 = Vec2::ZERO;
    let a2 = Vec4::new(-1.0, 0.0, 1.0, -3.25);
    let a3 = r18;
    f.direct_call();
    let r9: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(9), Value::Transform(r9));
    }
    // node 16: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Transform(r9)).map_err(|e| rt::at_node(16, e))?;
    // node 16: Copy
    f.charge()?;
    let r8: Transform = r9;
    if ALL {
        f.set(Reg(8), Value::Transform(r8));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
