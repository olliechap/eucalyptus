//! Graph `rand_062` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0497b80ce127482b`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_062`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_062", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0497b80ce127482b;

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
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }),
            Value::Float(0.0),
            Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }),
            Value::Quat(Quat::IDENTITY),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 1.0, 0.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 0.5, 2.0) }))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .host_items(&["fx.note", "probe::pick", "probe::scaled", "p.vec3", "p.transform"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .block(4)
        .block(13)
        .block(14)
        .block(16)
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(2));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(5, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(3), Value::Entity(r3));
    }
    // node 8: QuatToEuler
    f.charge()?;
    let r6: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 });
    if ALL {
        f.set(Reg(6), Value::Vec3(r6));
    }
    // node 9: call "probe::scaled", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = 0.0;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r7: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 7: Vec3Scale
    f.charge()?;
    let r5: Vec3 = r6 * r7 as f32;
    if ALL {
        f.set(Reg(5), Value::Vec3(r5));
    }
    // node 12: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 11: QuatRotate
    f.charge()?;
    let r9: Vec3 = Quat::IDENTITY.rotate(f.vec3(Reg(10)));
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 10: QuatRotate
    f.charge()?;
    let r8: Vec3 = Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }.rotate(r9);
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    // node 6: Vec3Sub
    f.charge()?;
    let r4: Vec3 = r5 - r8;
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    // node 4: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 14.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(15, e))?;
    // node 14: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(12))).map_err(|e| rt::at_node(14, e))?;
    // node 14: Copy
    f.charge()?;
    f.set(Reg(11), f.get(Reg(12)));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 16.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}
