//! Graph `rand_024` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x73e60f826d4be144`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_024`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_024", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x73e60f826d4be144;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(-0.0),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 1.0, 1.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 0.5) }))
        .variable("v1", PinType::Bool, Value::Bool(true))
        .variable("v2", PinType::Float, Value::Float(1.0))
        .delay(4)
        .host_items(&["probe::id", "p.int", "p.float", "p.transform", "fx.wrong"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(13)
        .block(15)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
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

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: time
    f.charge()?;
    let r3: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(3), Value::Float(r3));
    }
    let r4: i64 = f.tick();
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    // node 8: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(8, e))?;
    // node 6: IntSub
    f.charge()?;
    let r2: i64 = i64::wrapping_sub(r4, f.int(Reg(5)));
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 12: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 11: FloatLerp
    f.charge()?;
    let r8: f64 = rt::float_lerp(f.float(Reg(9)), -0.0, f.float(Reg(9)));
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 9: Ne
    f.charge()?;
    let r6: bool = f.float(Reg(7)) != r8;
    if ALL {
        f.set(Reg(6), Value::Bool(r6));
    }
    // node 5: call "probe::id", directly
    f.charge()?;
    let a0 = r2;
    let a1 = r6;
    f.direct_call();
    let r1: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(1), Value::Int(r1));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r1, Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(11))).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    f.set(Reg(10), f.get(Reg(11)));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(13)).map_err(|e| rt::at_node(16, e))?;
    // node 15: call "fx.wrong"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(13))], Some(Reg(12))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
