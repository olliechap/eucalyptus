//! Graph `rand_085` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd7512908fc6b9b27`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_085`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_085", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd7512908fc6b9b27;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::new(0.5, 0.5, 0.0, 0.125)),
            Value::Int(0),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-3.25, 0.5, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(1.0, 0.5, 2.0) }))
        .delay(6)
        .host_items(&["p.vec4", "probe::id", "p.int", "p.bool", "probe::tag", "p.entity", "fx.count", "p.vec2", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(1)), &[])
        .block(3)
        .delay_block(6, 0, Some(BlockId(2)))
        .block(12)
        .block(14)
        .block(15)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(1)).map_err(|e| rt::at_node(5, e))?;
    // node 4: Vec4Add
    f.charge()?;
    let r0: Vec4 = f.vec4(Reg(1)) + Vec4::new(0.5, 0.5, 0.0, 0.125);
    if ALL {
        f.set(Reg(0), Value::Vec4(r0));
    }
    // node 3: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(r0)).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(4)).map_err(|e| rt::at_node(9, e))?;
    // node 11: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(6)).map_err(|e| rt::at_node(11, e))?;
    // node 10: BoolNot
    f.charge()?;
    let r5: bool = !f.boolean(Reg(6));
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    // node 8: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(4));
    let a1 = r5;
    f.direct_call();
    let r3: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    // node 7: IntSub
    f.charge()?;
    let r2: i64 = i64::wrapping_sub(r3, 0);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(0, r2, Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = true;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(12, rt::arg_failed("probe::tag", "e", e)))?;
    let r7: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(7), Value::Entity(r7));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 14.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: call "fx.count"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(9))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 15.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: i64 = f.tick();
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 19: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: i64 = f.tick();
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 17: Make Vec2
    f.charge()?;
    let r11: Vec2 = Vec2::new(r12 as f32, r14 as f32);
    if ALL {
        f.set(Reg(11), Value::Vec2(r11));
    }
    // node 20: get "p.float"
    f.charge()?;
    f.host_get(8, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 16: Vec2Scale
    f.charge()?;
    let r10: Vec2 = r11 * f.float(Reg(16)) as f32;
    if ALL {
        f.set(Reg(10), Value::Vec2(r10));
    }
    // node 15: set "p.vec2"
    f.charge()?;
    f.host_set(7, Value::Vec2(r10)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
