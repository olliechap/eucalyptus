//! Graph `rand_173` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x660f37df343967d4`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_173`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_173", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x660f37df343967d4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::new(0.0, 1.0, 2.0)),
            Value::Float(-42.125),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-1.0, 0.125, 10.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(0.5, 1.0, 0.5) }))
        .variable("v1", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v2", PinType::Bool, Value::Bool(true))
        .host_items(&["p.vec3", "p.transform", "p.bool", "p.vec4"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(8)
        .block(10)
        .block(15)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::EmitEvents)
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
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: Vec3Scale
    f.charge()?;
    let r2: Vec3 = Vec3::new(0.0, 1.0, 2.0) * -42.125;
    if ALL {
        f.set(Reg(2), Value::Vec3(r2));
    }
    // node 6: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(9, e))?;
    // node 8: set "p.transform"
    f.charge()?;
    f.host_set(1, f.get(Reg(3))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 10.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(5)).map_err(|e| rt::at_node(12, e))?;
    // node 14: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(7)).map_err(|e| rt::at_node(14, e))?;
    // node 13: BoolOr
    f.charge()?;
    let r6: bool = f.boolean(Reg(7)) || f.boolean(Reg(7));
    if ALL {
        f.set(Reg(6), Value::Bool(r6));
    }
    // node 11: BoolXor
    f.charge()?;
    let r4: bool = f.boolean(Reg(5)) ^ r6;
    if ALL {
        f.set(Reg(4), Value::Bool(r4));
    }
    // node 10: set "p.bool"
    f.charge()?;
    f.host_set(2, Value::Bool(r4)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 15.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(9)).map_err(|e| rt::at_node(17, e))?;
    // node 16: Vec4Scale
    f.charge()?;
    let r8: Vec4 = f.vec4(Reg(9)) * f.float(Reg(0)) as f32;
    if ALL {
        f.set(Reg(8), Value::Vec4(r8));
    }
    // node 15: set "p.vec4"
    f.charge()?;
    f.host_set(3, Value::Vec4(r8)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
