//! Graph `rand_003` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4ea3a8e39f6560d0`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_003`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_003", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4ea3a8e39f6560d0;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Transform(Transform { translation: Vec3::new(0.125, -3.25, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(2.0, 2.0, -1.0) }),
            Value::Float(0.0),
            Value::Vec4(Vec4::new(2.0, 1.0, 1.0, 0.0)),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
        ])
        .variable("v0", PinType::Float, Value::Float(-3.75))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .gate(21, false)
        .host_items(&["p.vec3", "p.quat", "probe::place", "p.vec2", "p.vec4", "fx.note", "p.entity"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(16)
        .block(17)
        .block(20)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .block(22)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(if false { None } else { Some(BlockId(1)) })
}

/// Block 1, from node 4.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(6)).map_err(|e| rt::at_node(8, e))?;
    // node 9: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 7: Make Transform
    f.charge()?;
    let r5: Transform = Transform { translation: f.vec3(Reg(6)), rotation: f.quat(Reg(7)), scale: f.vec3(Reg(8)) };
    if ALL {
        f.set(Reg(5), Value::Transform(r5));
    }
    // node 6: TransformInverse
    f.charge()?;
    let r4: Transform = r5.inverse();
    if ALL {
        f.set(Reg(4), Value::Transform(r4));
    }
    // node 13: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Int to Float
    f.charge()?;
    let r20: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    // node 12: Vec2Scale
    f.charge()?;
    let r10: Vec2 = f.vec2(Reg(11)) * r20 as f32;
    if ALL {
        f.set(Reg(10), Value::Vec2(r10));
    }
    // node 15: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(13)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Vec4Add
    f.charge()?;
    let r12: Vec4 = Vec4::new(2.0, 1.0, 1.0, 0.0) + f.vec4(Reg(13));
    if ALL {
        f.set(Reg(12), Value::Vec4(r12));
    }
    // node 11: call "probe::place", directly
    f.charge()?;
    let a0 = Transform { translation: Vec3::new(0.125, -3.25, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(2.0, 2.0, -1.0) };
    let a1 = r10;
    let a2 = r12;
    let a3 = f.float(Reg(0));
    f.direct_call();
    let r9: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(9), Value::Transform(r9));
    }
    // node 5: TransformMul
    f.charge()?;
    let r3: Transform = r4.mul_transform(&r9);
    if ALL {
        f.set(Reg(3), Value::Transform(r3));
    }
    // node 4: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Transform(r3)).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    let r2: Transform = r3;
    if ALL {
        f.set(Reg(2), Value::Transform(r2));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 16.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 17.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 19: QuatToEuler
    f.charge()?;
    let r15: Vec3 = rt::quat_to_euler(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 });
    if ALL {
        f.set(Reg(15), Value::Vec3(r15));
    }
    // node 17: call "fx.note"
    f.charge()?;
    f.host_call(5, &[f.get(Reg(14)), Value::Vec3(r15)], None).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 20.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 5, from node 21.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(9)))
}

/// Block 6, from node 21.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(9)))
}

/// Block 7, from node 21.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(9)))
}

/// Block 8, from node 21.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(9)))
}

/// Block 9, from node 22.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 23: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(17)).map_err(|e| rt::at_node(24, e))?;
    // node 22: call "fx.note"
    f.charge()?;
    f.host_call(5, &[f.get(Reg(16)), f.get(Reg(17))], None).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
