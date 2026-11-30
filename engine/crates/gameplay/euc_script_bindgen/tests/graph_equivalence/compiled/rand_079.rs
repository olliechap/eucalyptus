//! Graph `rand_079` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x562e413b0b0c07f8`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_079`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_079", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x562e413b0b0c07f8;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(0.5, 0.125, -3.25, 2.0)))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 0.125, -3.25)))
        .variable("v3", PinType::Int, Value::Int(0))
        .host_items(&["p.float", "p.quat"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(13)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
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
    // node 5: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(0, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 9: Int to Float
    f.charge()?;
    let r19: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(0, Reg(12)).map_err(|e| rt::at_node(12, e))?;
    // node 9: Make Vec4
    f.charge()?;
    let r8: Vec4 = Vec4::new(f.float(Reg(9)) as f32, r10 as f32, r19 as f32, f.float(Reg(12)) as f32);
    if ALL {
        f.set(Reg(8), Value::Vec4(r8));
    }
    // node 8: Break Vec4
    f.charge()?;
    let r4: f64 = f64::from(r8.x);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    let r5: f64 = f64::from(r8.y);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: f64 = f64::from(r8.z);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: f64 = f64::from(r8.w);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 7: Eq
    f.charge()?;
    let r3: bool = f.float(Reg(0)) == r5;
    if ALL {
        f.set(Reg(3), Value::Bool(r3));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r3 { Some(BlockId(2)) } else { None })
}

/// Block 2, from node 13.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 17: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(18)).map_err(|e| rt::at_node(17, e))?;
    // node 16: QuatToEuler
    f.charge()?;
    let r17: Vec3 = rt::quat_to_euler(f.quat(Reg(18)));
    if ALL {
        f.set(Reg(17), Value::Vec3(r17));
    }
    // node 15: BreakVec3
    f.charge()?;
    let r14: f64 = f64::from(r17.x);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(r17.y);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(r17.z);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 14: Le
    f.charge()?;
    let r13: bool = r10 <= r16;
    if ALL {
        f.set(Reg(13), Value::Bool(r13));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r13 { None } else { None })
}
