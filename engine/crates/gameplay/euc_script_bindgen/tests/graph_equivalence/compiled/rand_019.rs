//! Graph `rand_019` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0fc0c0e96044755a`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_019`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_019", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0fc0c0e96044755a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::new(-3.25, 0.125, 2.0)),
            Value::Vec3(Vec3::new(1.0, -3.25, 10.0)),
        ])
        .variable("v0", PinType::Int, Value::Int(2))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 0.0)))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 0.125, 1.0)))
        .host_items(&["p.vec3", "p.transform", "probe::turn", "p.quat", "p.int"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(4)
        .block(6)
        .block(7)
        .block(11)
        .block(17)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 4: set variable "v3"
    f.charge()?;
    f.store_var(3, f.get(Reg(3))).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    f.set(Reg(2), f.get(Reg(3)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: TransformMul
    f.charge()?;
    let r5: Transform = f.transform(Reg(6)).mul_transform(&f.transform(Reg(6)));
    if ALL {
        f.set(Reg(5), Value::Transform(r5));
    }
    // node 8: TransformInverse
    f.charge()?;
    let r4: Transform = r5.inverse();
    if ALL {
        f.set(Reg(4), Value::Transform(r4));
    }
    // node 7: set "p.transform"
    f.charge()?;
    f.host_set(1, Value::Transform(r4)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 11.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(12)).map_err(|e| rt::at_node(15, e))?;
    // node 14: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(12));
    let a1 = Vec3::new(-3.25, 0.125, 2.0);
    f.direct_call();
    let r11: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(11), Value::Vec3(r11));
    }
    // node 13: BreakVec3
    f.charge()?;
    let r8: f64 = f64::from(r11.x);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    let r9: f64 = f64::from(r11.y);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: f64 = f64::from(r11.z);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    // node 16: wind
    f.charge()?;
    let wind = f.wind(Vec3::new(1.0, -3.25, 10.0), r9 as f32);
    let r13: Vec3 = wind.0;
    if ALL {
        f.set(Reg(13), Value::Vec3(r13));
    }
    let r14: f64 = wind.1;
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = wind.2;
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    // node 12: MakeVec3
    f.charge()?;
    let r7: Vec3 = Vec3::new(r8 as f32, r15 as f32, r9 as f32);
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 11: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r7)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 17.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(17)).map_err(|e| rt::at_node(18, e))?;
    // node 17: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(17))).map_err(|e| rt::at_node(17, e))?;
    // node 17: Copy
    f.charge()?;
    f.set(Reg(16), f.get(Reg(17)));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
