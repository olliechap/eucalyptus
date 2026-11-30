//! Graph `rand_059` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8b6bc018ef3bbf7a`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_059`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_059", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8b6bc018ef3bbf7a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 2.0)))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(2.0, -3.25)))
        .variable("v2", PinType::Int, Value::Int(i64::MIN))
        .variable("v3", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .host_items(&["probe::bump", "p.vec2", "fx.note", "p.entity", "probe::turn", "p.quat", "p.vec3", "p.float", "fx.count"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(4)
        .block(12)
        .block(13)
        .block(28)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(4)).map_err(|e| rt::at_node(6, e))?;
    // node 5: IntMax
    f.charge()?;
    let r3: i64 = i64::max(f.int(Reg(4)), f.int(Reg(4)));
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    // node 10: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Break Vec2
    f.charge()?;
    let r7: f64 = f64::from(f.vec2(Reg(9)).x);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: f64 = f64::from(f.vec2(Reg(9)).y);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 8: FloatFloor
    f.charge()?;
    let r6: i64 = rt::floor_to_int(r7);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 11: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(r6, f.int(Reg(1)));
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 7: IntMin
    f.charge()?;
    let r5: i64 = i64::min(r6, r10);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 4: call "probe::bump", directly
    f.charge()?;
    let a0 = r3;
    let a1 = r5;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(4, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(4, rt::arg_failed("probe::bump", "tag", e)))?;
    let r2: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 12.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 18: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(15)).map_err(|e| rt::at_node(18, e))?;
    // node 19: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(19, e))?;
    // node 17: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(15));
    let a1 = f.vec3(Reg(16));
    f.direct_call();
    let r14: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    // node 21: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(18)).map_err(|e| rt::at_node(21, e))?;
    // node 20: Vec3Length
    f.charge()?;
    let r17: f64 = f64::from(f.vec3(Reg(18)).length());
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 16: QuatFromAxisAngle
    f.charge()?;
    let r13: Quat = rt::quat_from_axis_angle(r14, r17 as f32);
    if ALL {
        f.set(Reg(13), Value::Quat(r13));
    }
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(23)).map_err(|e| rt::at_node(24, e))?;
    // node 25: get "p.float"
    f.charge()?;
    f.host_get(7, Reg(24)).map_err(|e| rt::at_node(25, e))?;
    // node 23: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(23)), f.float(Reg(24)) as f32);
    let r20: Vec3 = wind.0;
    if ALL {
        f.set(Reg(20), Value::Vec3(r20));
    }
    let r21: f64 = wind.1;
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = wind.2;
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 27: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(26)).map_err(|e| rt::at_node(27, e))?;
    // node 26: call "probe::turn", directly
    f.charge()?;
    let a0 = Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 };
    let a1 = f.vec3(Reg(26));
    f.direct_call();
    let r25: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(25), Value::Vec3(r25));
    }
    // node 22: Vec3Sub
    f.charge()?;
    let r19: Vec3 = r20 - r25;
    if ALL {
        f.set(Reg(19), Value::Vec3(r19));
    }
    // node 15: call "probe::turn", directly
    f.charge()?;
    let a0 = r13;
    let a1 = r19;
    f.direct_call();
    let r12: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(12), Value::Vec3(r12));
    }
    // node 13: call "fx.note"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(11)), Value::Vec3(r12)], None).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 28.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 28: call "fx.count"
    f.charge()?;
    f.host_call(8, &[], Some(Reg(27))).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
