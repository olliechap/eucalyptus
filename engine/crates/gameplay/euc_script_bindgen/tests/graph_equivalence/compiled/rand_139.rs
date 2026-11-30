//! Graph `rand_139` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x570fa48b4da413ee`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_139`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_139", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x570fa48b4da413ee;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-1.0, 0.125, -1.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(2.0, 2.0, -1.0) }))
        .variable("v3", PinType::Vec2, Value::Vec2(Vec2::new(0.0, 10.0)))
        .do_once(5, false)
        .host_items(&["p.quat", "probe::turn", "p.vec3", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(5)
        .block(6)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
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
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 6.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(5)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(6)).map_err(|e| rt::at_node(11, e))?;
    // node 9: QuatFromAxisAngle
    f.charge()?;
    let r4: Quat = rt::quat_from_axis_angle(f.vec3(Reg(5)), f.float(Reg(6)) as f32);
    if ALL {
        f.set(Reg(4), Value::Quat(r4));
    }
    // node 13: get "p.quat"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(14, e))?;
    // node 12: QuatRotate
    f.charge()?;
    let r7: Vec3 = f.quat(Reg(8)).rotate(f.vec3(Reg(9)));
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 8: call "probe::turn", directly
    f.charge()?;
    let a0 = r4;
    let a1 = r7;
    f.direct_call();
    let r3: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(3), Value::Vec3(r3));
    }
    // node 17: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: i64 = f.tick();
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 18: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 16: FloatLerp
    f.charge()?;
    let r11: f64 = rt::float_lerp(r12, r12, f.float(Reg(14)));
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    // node 19: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: i64 = f.tick();
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 15: FloatAdd
    f.charge()?;
    let r10: f64 = rt::float_add(r11, r15);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    // node 7: QuatFromAxisAngle
    f.charge()?;
    let r2: Quat = rt::quat_from_axis_angle(r3, r10 as f32);
    if ALL {
        f.set(Reg(2), Value::Quat(r2));
    }
    // node 6: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(r2)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
