//! Graph `rand_067` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc66f307f0f464e80`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_067`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_067", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc66f307f0f464e80;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::new(-1.0, -1.0, 2.0)),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .variable("v3", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .gate(14, false)
        .host_items(&["p.transform", "p.quat", "p.vec3", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .block(15)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 9: QuatRotate
    f.charge()?;
    let r5: Vec3 = f.quat(Reg(6)).rotate(f.vec3(Reg(7)));
    if ALL {
        f.set(Reg(5), Value::Vec3(r5));
    }
    // node 12: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 8: Make Transform
    f.charge()?;
    let r4: Transform = Transform { translation: r5, rotation: f.quat(Reg(8)), scale: Vec3::new(-1.0, -1.0, 2.0) };
    if ALL {
        f.set(Reg(4), Value::Transform(r4));
    }
    // node 7: TransformInverse
    f.charge()?;
    let r3: Transform = r4.inverse();
    if ALL {
        f.set(Reg(3), Value::Transform(r3));
    }
    // node 6: set "p.transform"
    f.charge()?;
    f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(0)), Some(BlockId(2)), Some(BlockId(6))]))
}

/// Block 2, from node 14.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 14.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 14.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 14.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 15.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(12)).map_err(|e| rt::at_node(19, e))?;
    // node 18: Int to Float
    f.charge()?;
    let r17: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 18: Vec2Scale
    f.charge()?;
    let r11: Vec2 = f.vec2(Reg(12)) * r17 as f32;
    if ALL {
        f.set(Reg(11), Value::Vec2(r11));
    }
    // node 20: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(13)).map_err(|e| rt::at_node(20, e))?;
    // node 17: Vec2Scale
    f.charge()?;
    let r10: Vec2 = r11 * f.float(Reg(13)) as f32;
    if ALL {
        f.set(Reg(10), Value::Vec2(r10));
    }
    // node 22: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(15)).map_err(|e| rt::at_node(22, e))?;
    // node 21: Vec2Add
    f.charge()?;
    let r14: Vec2 = r10 + f.vec2(Reg(15));
    if ALL {
        f.set(Reg(14), Value::Vec2(r14));
    }
    // node 16: Vec2Add
    f.charge()?;
    let r9: Vec2 = r10 + r14;
    if ALL {
        f.set(Reg(9), Value::Vec2(r9));
    }
    // node 15: set "p.vec2"
    f.charge()?;
    f.host_set(3, Value::Vec2(r9)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
