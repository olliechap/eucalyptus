//! Graph `rand_089` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa9bb57f1721b7ce1`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_089`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_089", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa9bb57f1721b7ce1;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 0.5)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .do_once(6, true)
        .host_items(&["p.vec3", "fx.pick", "p.bool", "fx.count", "fx.mix"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(15)
        .block(16)
        .block(17)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: Break Transform
    f.charge()?;
    let r7: Vec3 = Transform::IDENTITY.translation;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    let r8: Quat = Transform::IDENTITY.rotation;
    if ALL {
        f.set(Reg(8), Value::Quat(r8));
    }
    let r9: Vec3 = Transform::IDENTITY.scale;
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 9: Int to Float
    f.charge()?;
    let r19: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 9: Vec3Scale
    f.charge()?;
    let r6: Vec3 = r7 * r19 as f32;
    if ALL {
        f.set(Reg(6), Value::Vec3(r6));
    }
    // node 13: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 14: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(13)).map_err(|e| rt::at_node(14, e))?;
    // node 12: call "fx.pick"
    f.charge()?;
    f.host_call(1, &[f.get(Reg(12)), f.get(Reg(13)), Value::Vec3(r7)], Some(Reg(11))).map_err(|e| rt::at_node(12, e))?;
    // node 11: Vec3Dot
    f.charge()?;
    let r10: f64 = f64::from(f.vec3(Reg(11)).dot(Vec3::ZERO));
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    // node 8: wind
    f.charge()?;
    let wind = f.wind(r6, r10 as f32);
    let r3: Vec3 = wind.0;
    if ALL {
        f.set(Reg(3), Value::Vec3(r3));
    }
    let r4: f64 = wind.1;
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    let r5: f64 = wind.2;
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 7: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 15.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: call "fx.count"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(14))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 16.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 17.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: i64 = f.tick();
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 17: call "fx.mix"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(1)), Value::Float(r16)], Some(Reg(15))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
