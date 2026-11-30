//! Graph `rand_147` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8568610b4cbf1ce2`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_147`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_147", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8568610b4cbf1ce2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::new(10.0, 2.0, 10.0, 10.0)),
            Value::Vec4(Vec4::new(0.5, -3.25, 1.0, 10.0)),
            Value::Float(1.0),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Float, Value::Float(0.1))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .host_items(&["p.vec4", "probe::poke", "p.bool", "probe::place", "p.transform", "p.vec2", "p.quat", "fx.pick", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(12)
        .block(13)
        .block(15)
        .block(22)
        .block(23)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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
    // node 10: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec4Sub
    f.charge()?;
    let r5: Vec4 = Vec4::new(0.5, -3.25, 1.0, 10.0) - f.vec4(Reg(6));
    if ALL {
        f.set(Reg(5), Value::Vec4(r5));
    }
    // node 11: Vec4Scale
    f.charge()?;
    let r7: Vec4 = r5 * 1.0;
    if ALL {
        f.set(Reg(7), Value::Vec4(r7));
    }
    // node 8: Vec4Sub
    f.charge()?;
    let r4: Vec4 = r5 - r7;
    if ALL {
        f.set(Reg(4), Value::Vec4(r4));
    }
    // node 7: Vec4Add
    f.charge()?;
    let r3: Vec4 = Vec4::new(10.0, 2.0, 10.0, 10.0) + r4;
    if ALL {
        f.set(Reg(3), Value::Vec4(r3));
    }
    // node 6: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if f.boolean(Reg(8)) { None } else { None })
}

/// Block 3, from node 15.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 19: get "p.vec2"
    f.charge()?;
    f.host_get(5, Reg(15)).map_err(|e| rt::at_node(19, e))?;
    // node 10: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 21: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(20)).map_err(|e| rt::at_node(21, e))?;
    // node 20: Break Vec4
    f.charge()?;
    let r16: f64 = f64::from(f.vec4(Reg(20)).x);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: f64 = f64::from(f.vec4(Reg(20)).y);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    let r18: f64 = f64::from(f.vec4(Reg(20)).z);
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    let r19: f64 = f64::from(f.vec4(Reg(20)).w);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 17: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(14));
    let a1 = f.vec2(Reg(15));
    let a2 = f.vec4(Reg(6));
    let a3 = r17;
    f.direct_call();
    let r13: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(13), Value::Transform(r13));
    }
    // node 16: Break Transform
    f.charge()?;
    let r10: Vec3 = r13.translation;
    if ALL {
        f.set(Reg(10), Value::Vec3(r10));
    }
    let r11: Quat = r13.rotation;
    if ALL {
        f.set(Reg(11), Value::Quat(r11));
    }
    let r12: Vec3 = r13.scale;
    if ALL {
        f.set(Reg(12), Value::Vec3(r12));
    }
    // node 15: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec3(r12)).map_err(|e| rt::at_node(15, e))?;
    // node 15: Copy
    f.charge()?;
    let r9: Vec3 = r12;
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 22.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.vec2"
    f.charge()?;
    f.host_get(5, Reg(15)).map_err(|e| rt::at_node(19, e))?;
    // node 22: set "p.vec2"
    f.charge()?;
    f.host_set(5, f.get(Reg(15))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 23.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: get "p.quat"
    f.charge()?;
    f.host_get(6, Reg(23)).map_err(|e| rt::at_node(25, e))?;
    // node 28: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(26)).map_err(|e| rt::at_node(28, e))?;
    // node 29: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(27)).map_err(|e| rt::at_node(29, e))?;
    // node 27: call "fx.pick"
    f.charge()?;
    f.host_call(7, &[Value::Bool(true), f.get(Reg(26)), f.get(Reg(27))], Some(Reg(25))).map_err(|e| rt::at_node(27, e))?;
    // node 30: get "p.vec3"
    f.charge()?;
    f.host_get(8, Reg(28)).map_err(|e| rt::at_node(30, e))?;
    // node 26: Vec3Sub
    f.charge()?;
    let r24: Vec3 = f.vec3(Reg(25)) - f.vec3(Reg(28));
    if ALL {
        f.set(Reg(24), Value::Vec3(r24));
    }
    // node 24: QuatRotate
    f.charge()?;
    let r22: Vec3 = f.quat(Reg(23)).rotate(r24);
    if ALL {
        f.set(Reg(22), Value::Vec3(r22));
    }
    // node 23: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec3(r22)).map_err(|e| rt::at_node(23, e))?;
    // node 23: Copy
    f.charge()?;
    let r21: Vec3 = r22;
    if ALL {
        f.set(Reg(21), Value::Vec3(r21));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
