//! Graph `rand_176` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x02e62d398ab67647`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_176`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_176", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x02e62d398ab67647;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::new(0.5, 2.0, 1.0)),
            Value::Float(0.5),
            Value::Vec2(Vec2::ZERO),
            Value::Bool(true),
            Value::Vec2(Vec2::ZERO),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, 0.0)))
        .variable("v3", PinType::Float, Value::Float(7.0))
        .gate(11, true)
        .host_items(&["p.quat", "p.transform", "p.vec2", "p.int", "probe::id", "p.bool", "fx.fail"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(4)
        .block(11)
        .block(11)
        .block(11)
        .block(11)
        .block(12)
        .block(13)
        .block(14)
        .block(21)
        .block(23)
        .block(24)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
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
        5 => b5::<ALL>(f),
        6 => b6::<ALL>(f),
        7 => b7::<ALL>(f),
        8 => b8::<ALL>(f),
        9 => b9::<ALL>(f),
        10 => b10::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 6: TransformPoint
    f.charge()?;
    let r3: Vec3 = f.transform(Reg(4)).transform_point(Vec3::new(0.5, 2.0, 1.0));
    if ALL {
        f.set(Reg(3), Value::Vec3(r3));
    }
    // node 10: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec2Dot
    f.charge()?;
    let r6: f64 = f64::from(f.vec2(Reg(7)).dot(Vec2::ZERO));
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 8: FloatMax
    f.charge()?;
    let r5: f64 = rt::float_max(0.5, r6);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 5: QuatFromAxisAngle
    f.charge()?;
    let r2: Quat = rt::quat_from_axis_angle(r3, r5 as f32);
    if ALL {
        f.set(Reg(2), Value::Quat(r2));
    }
    // node 4: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(r2)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 1, from node 11.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 11.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 11.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 11.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 12.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 13.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(if true { Some(BlockId(7)) } else { Some(BlockId(10)) })
}

/// Block 7, from node 14.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(11)).map_err(|e| rt::at_node(18, e))?;
    // node 17: FloatRound
    f.charge()?;
    let r10: i64 = rt::round_to_int(f.float(Reg(11)));
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 20: get "p.bool"
    f.charge()?;
    f.host_get(5, Reg(13)).map_err(|e| rt::at_node(20, e))?;
    // node 19: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = f.boolean(Reg(13));
    f.direct_call();
    let r12: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 16: IntDiv
    f.charge()?;
    let r9: i64 = rt::int_div(r10, r12);
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    // node 15: IntSub
    f.charge()?;
    let r8: i64 = i64::wrapping_sub(r9, r10);
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 14: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(r8)).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 21.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: i64 = f.tick();
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 21: call "fx.fail"
    f.charge()?;
    f.host_call(6, &[Value::Int(r16)], Some(Reg(14))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 23.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec2Dot
    f.charge()?;
    let r6: f64 = f64::from(f.vec2(Reg(7)).dot(Vec2::ZERO));
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 23: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Float(r6)).map_err(|e| rt::at_node(23, e))?;
    // node 23: Copy
    f.charge()?;
    let r17: f64 = r6;
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 24.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(22)).map_err(|e| rt::at_node(27, e))?;
    // node 28: time
    f.charge()?;
    let r23: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: i64 = f.tick();
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    // node 26: Vec2Scale
    f.charge()?;
    let r21: Vec2 = f.vec2(Reg(22)) * r23 as f32;
    if ALL {
        f.set(Reg(21), Value::Vec2(r21));
    }
    // node 25: Break Vec2
    f.charge()?;
    let r19: f64 = f64::from(r21.x);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    let r20: f64 = f64::from(r21.y);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    // node 24: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Float(r19)).map_err(|e| rt::at_node(24, e))?;
    // node 24: Copy
    f.charge()?;
    let r18: f64 = r19;
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
