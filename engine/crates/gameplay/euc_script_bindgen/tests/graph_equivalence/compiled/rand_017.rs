//! Graph `rand_017` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x18df413faf19f507`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_017`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_017", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x18df413faf19f507;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(7.0),
            Value::Vec2(Vec2::new(10.0, 0.0)),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(5000000000))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .host_items(&["p.vec4", "p.float", "p.vec3", "p.quat", "p.vec2", "probe::poke"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(20)
        .block(21)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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
    // node 9: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: i64 = f.tick();
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 8: FloatClamp
    f.charge()?;
    let r4: f64 = rt::float_clamp(f.float(Reg(5)), f.float(Reg(6)), r7);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 13: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 12: BreakVec3
    f.charge()?;
    let r9: f64 = f64::from(f.vec3(Reg(12)).x);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: f64 = f64::from(f.vec3(Reg(12)).y);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: f64 = f64::from(f.vec3(Reg(12)).z);
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(17)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Break Quat
    f.charge()?;
    let r13: f64 = f64::from(f.quat(Reg(17)).x);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: f64 = f64::from(f.quat(Reg(17)).y);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(f.quat(Reg(17)).z);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(f.quat(Reg(17)).w);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 7: Make Vec4
    f.charge()?;
    let r3: Vec4 = Vec4::new(r4 as f32, r9 as f32, 7.0, r15 as f32);
    if ALL {
        f.set(Reg(3), Value::Vec4(r3));
    }
    // node 18: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(20)).map_err(|e| rt::at_node(18, e))?;
    // node 19: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(21)).map_err(|e| rt::at_node(19, e))?;
    // node 17: Int to Float
    f.charge()?;
    let r25: f64 = f.float(Reg(21));
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    // node 17: Vec2Scale
    f.charge()?;
    let r19: Vec2 = f.vec2(Reg(20)) * r25 as f32;
    if ALL {
        f.set(Reg(19), Value::Vec2(r19));
    }
    // node 16: Vec2Dot
    f.charge()?;
    let r18: f64 = f64::from(Vec2::new(10.0, 0.0).dot(r19));
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 6: Vec4Scale
    f.charge()?;
    let r2: Vec4 = r3 * r18 as f32;
    if ALL {
        f.set(Reg(2), Value::Vec4(r2));
    }
    // node 5: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(r2)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 20.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 21.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(22)).map_err(|e| rt::at_node(22, e))?;
    // node 21: set "p.vec3"
    f.charge()?;
    f.host_set(2, f.get(Reg(22))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
