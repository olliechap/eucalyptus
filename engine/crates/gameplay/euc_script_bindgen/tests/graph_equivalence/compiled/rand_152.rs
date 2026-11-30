//! Graph `rand_152` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2f819cc3e7d0680b`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_152`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_152", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2f819cc3e7d0680b;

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
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(1e-7),
        ])
        .variable("v0", PinType::Int, Value::Int(7))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .gate(13, false)
        .host_items(&["p.vec3", "fx.wrong", "fx.mix", "probe::id", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(3)])
        .block(5)
        .block(12)
        .block(13)
        .block(13)
        .block(13)
        .block(13)
        .block(14)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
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
        6 => b6::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: QuatToEuler
    f.charge()?;
    let r8: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    // node 10: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 9: FloatClamp
    f.charge()?;
    let r9: f64 = rt::float_clamp(f.float(Reg(0)), r10, 0.0);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 7: Vec3Scale
    f.charge()?;
    let r7: Vec3 = r8 * r9 as f32;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 11: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(12)).map_err(|e| rt::at_node(11, e))?;
    // node 6: Int to Float
    f.charge()?;
    let r20: f64 = f.float(Reg(12));
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    // node 6: wind
    f.charge()?;
    let wind = f.wind(r7, r20 as f32);
    let r4: Vec3 = wind.0;
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    let r5: f64 = wind.1;
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: f64 = wind.2;
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 5: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r4)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: QuatToEuler
    f.charge()?;
    let r8: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    // node 10: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 9: FloatClamp
    f.charge()?;
    let r9: f64 = rt::float_clamp(f.float(Reg(0)), r10, 0.0);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 7: Vec3Scale
    f.charge()?;
    let r7: Vec3 = r8 * r9 as f32;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 11: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(12)).map_err(|e| rt::at_node(11, e))?;
    // node 6: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(12));
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    // node 6: wind
    f.charge()?;
    let wind = f.wind(r7, r23 as f32);
    let r4: Vec3 = wind.0;
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    let r5: f64 = wind.1;
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: f64 = wind.2;
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 12: call "fx.wrong"
    f.charge()?;
    f.host_call(1, &[Value::Float(r6)], Some(Reg(13))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 13.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 13.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 13.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 14.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(17)).map_err(|e| rt::at_node(17, e))?;
    // node 16: BoolAnd
    f.charge()?;
    let r16: bool = false && f.boolean(Reg(17));
    if ALL {
        f.set(Reg(16), Value::Bool(r16));
    }
    // node 15: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r16;
    f.direct_call();
    let r15: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 14: call "fx.mix"
    f.charge()?;
    f.host_call(2, &[Value::Int(r15), Value::Float(1e-7)], Some(Reg(14))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
