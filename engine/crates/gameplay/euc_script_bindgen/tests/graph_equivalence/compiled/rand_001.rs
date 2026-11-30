//! Graph `rand_001` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x35e30f1d47903da2`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_001`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_001", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x35e30f1d47903da2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::new(-1.0, 0.125)),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(-42.125),
            Value::Transform(Transform { translation: Vec3::new(2.0, -1.0, 2.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, -1.0, 1.0) }),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Int, Value::Int(0))
        .variable("v3", PinType::Entity, Value::Entity(None))
        .gate(7, true)
        .delay(24)
        .host_items(&["p.int", "fx.fail", "p.transform", "probe::place", "fx.note", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(2)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .block(10)
        .block(11)
        .delay_block(24, 1, Some(BlockId(7)))
        .block(25)
        .block(27)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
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

/// Block 0, from node 7.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 7.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 8.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(9, e))?;
    // node 8: set "p.int"
    f.charge()?;
    f.host_set(0, f.get(Reg(4))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 10.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: call "fx.fail"
    f.charge()?;
    f.host_call(1, &[f.get(Reg(1))], Some(Reg(5))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 11.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(15, e))?;
    // node 16: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(16, e))?;
    // node 14: TransformMul
    f.charge()?;
    let r8: Transform = f.transform(Reg(9)).mul_transform(&f.transform(Reg(10)));
    if ALL {
        f.set(Reg(8), Value::Transform(r8));
    }
    // node 17: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(5));
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    // node 18: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(12)).map_err(|e| rt::at_node(18, e))?;
    // node 17: Int to Float
    f.charge()?;
    let r24: f64 = f.float(Reg(12));
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    // node 19: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 20: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: i64 = f.tick();
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 17: Make Vec4
    f.charge()?;
    let r11: Vec4 = Vec4::new(r23 as f32, r24 as f32, r13 as f32, r15 as f32);
    if ALL {
        f.set(Reg(11), Value::Vec4(r11));
    }
    // node 13: call "probe::place", directly
    f.charge()?;
    let a0 = r8;
    let a1 = Vec2::new(-1.0, 0.125);
    let a2 = r11;
    let a3 = -42.125;
    f.direct_call();
    let r7: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(7), Value::Transform(r7));
    }
    // node 23: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(19)).map_err(|e| rt::at_node(23, e))?;
    // node 22: TransformMul
    f.charge()?;
    let r18: Transform = f.transform(Reg(19)).mul_transform(&Transform { translation: Vec3::new(2.0, -1.0, 2.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, -1.0, 1.0) });
    if ALL {
        f.set(Reg(18), Value::Transform(r18));
    }
    // node 21: TransformMul
    f.charge()?;
    let r17: Transform = r18.mul_transform(&r18);
    if ALL {
        f.set(Reg(17), Value::Transform(r17));
    }
    // node 12: TransformMul
    f.charge()?;
    let r6: Transform = r7.mul_transform(&r17);
    if ALL {
        f.set(Reg(6), Value::Transform(r6));
    }
    // node 11: set "p.transform"
    f.charge()?;
    f.host_set(2, Value::Transform(r6)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 24.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.delay(1, f.int(Reg(5)), Some(BlockId(7)))
}

/// Block 8, from node 25.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(20)).map_err(|e| rt::at_node(26, e))?;
    // node 25: set "p.transform"
    f.charge()?;
    f.host_set(2, f.get(Reg(20))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 27.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 28: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(21)).map_err(|e| rt::at_node(28, e))?;
    // node 27: call "fx.note"
    f.charge()?;
    f.host_call(4, &[Value::Entity(None), f.get(Reg(21))], None).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
