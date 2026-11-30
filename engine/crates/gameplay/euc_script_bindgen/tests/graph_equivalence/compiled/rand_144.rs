//! Graph `rand_144` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa4db05ec090da2a7`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_144`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_144", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa4db05ec090da2a7;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(300),
            Value::Int(65536),
        ])
        .variable("v0", PinType::Float, Value::Float(100.0))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(10.0, 1.0)))
        .host_items(&["p.int", "p.quat", "p.vec3", "probe::bump", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(16)
        .block(17)
        .block(18)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        4 => b4::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: set "p.int"
    f.charge()?;
    f.host_set(0, Value::Int(300)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(5)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: i64 = f.tick();
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 9: QuatFromAxisAngle
    f.charge()?;
    let r4: Quat = rt::quat_from_axis_angle(f.vec3(Reg(5)), r6 as f32);
    if ALL {
        f.set(Reg(4), Value::Quat(r4));
    }
    // node 8: QuatSlerp
    f.charge()?;
    let r3: Quat = r4.slerp(r4, f.float(Reg(0)) as f32);
    if ALL {
        f.set(Reg(3), Value::Quat(r3));
    }
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(13)).map_err(|e| rt::at_node(15, e))?;
    // node 13: Make Transform
    f.charge()?;
    let r11: Transform = Transform { translation: f.vec3(Reg(12)), rotation: f.quat(Reg(13)), scale: f.vec3(Reg(5)) };
    if ALL {
        f.set(Reg(11), Value::Transform(r11));
    }
    // node 12: Break Transform
    f.charge()?;
    let r8: Vec3 = r11.translation;
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    let r9: Quat = r11.rotation;
    if ALL {
        f.set(Reg(9), Value::Quat(r9));
    }
    let r10: Vec3 = r11.scale;
    if ALL {
        f.set(Reg(10), Value::Vec3(r10));
    }
    // node 7: QuatMul
    f.charge()?;
    let r2: Quat = r3 * r9;
    if ALL {
        f.set(Reg(2), Value::Quat(r2));
    }
    // node 6: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(r2)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 16.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: i64 = f.tick();
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 16: call "probe::bump", directly
    f.charge()?;
    let a0 = 65536;
    let a1 = r7;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "tag", e)))?;
    let r14: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 17.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), None, None]))
}

/// Block 4, from node 18.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 19: FloatFloor
    f.charge()?;
    let r15: i64 = rt::floor_to_int(f.float(Reg(16)));
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 18: set "p.int"
    f.charge()?;
    f.host_set(0, Value::Int(r15)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
