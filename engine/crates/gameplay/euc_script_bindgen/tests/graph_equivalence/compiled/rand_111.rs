//! Graph `rand_111` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa8575e2cb4600efe`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_111`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_111", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa8575e2cb4600efe;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Vec3(Vec3::new(0.125, 10.0, -3.25)),
            Value::Int(0),
            Value::Int(0),
            Value::Int(5),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(i64::MIN))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, -1.0, -3.25)))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 0.5)))
        .delay(12)
        .host_items(&["p.transform", "fx.fail", "p.bool", "p.int", "p.vec3", "p.float"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(9)), &[])
        .block(4)
        .block(10)
        .block(11)
        .delay_block(12, 0, Some(BlockId(4)))
        .block(18)
        .block(20)
        .block(22)
        .block(23)
        .block(24)
        .block(26)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(5)).map_err(|e| rt::at_node(8, e))?;
    // node 9: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(6)).map_err(|e| rt::at_node(9, e))?;
    // node 7: Vec3Add
    f.charge()?;
    let r4: Vec3 = f.vec3(Reg(5)) + f.vec3(Reg(6));
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    // node 6: QuatFromAxisAngle
    f.charge()?;
    let r3: Quat = rt::quat_from_axis_angle(r4, f.float(Reg(0)) as f32);
    if ALL {
        f.set(Reg(3), Value::Quat(r3));
    }
    // node 5: Make Transform
    f.charge()?;
    let r2: Transform = Transform { translation: Vec3::new(0.125, 10.0, -3.25), rotation: r3, scale: f.vec3(Reg(6)) };
    if ALL {
        f.set(Reg(2), Value::Transform(r2));
    }
    // node 4: set "p.transform"
    f.charge()?;
    f.host_set(0, Value::Transform(r2)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 10.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 11.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: call "fx.fail"
    f.charge()?;
    f.host_call(1, &[Value::Int(0)], Some(Reg(7))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 12.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: i64 = f.tick();
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 15: FloatRound
    f.charge()?;
    let r10: i64 = rt::round_to_int(r11);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 14: IntMul
    f.charge()?;
    let r9: i64 = i64::wrapping_mul(r10, 0);
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    // node 17: IntAdd
    f.charge()?;
    let r13: i64 = i64::wrapping_add(5, r9);
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 13: IntAdd
    f.charge()?;
    let r8: i64 = i64::wrapping_add(r9, r13);
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, r8, Some(BlockId(4)))
}

/// Block 4, from node 18.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(14)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(if f.boolean(Reg(14)) { Some(BlockId(5)) } else { Some(BlockId(7)) })
}

/// Block 5, from node 20.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: i64 = f.tick();
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 20: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(r16)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 22.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 23.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 23: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 24.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(17)).map_err(|e| rt::at_node(25, e))?;
    // node 24: set "p.vec3"
    f.charge()?;
    f.host_set(4, f.get(Reg(17))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}

/// Block 9, from node 26.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(29, e))?;
    // node 30: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(21)).map_err(|e| rt::at_node(30, e))?;
    // node 28: Int to Float
    f.charge()?;
    let r27: f64 = f.float(Reg(21));
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    // node 28: Eq
    f.charge()?;
    let r19: bool = f.float(Reg(20)) == r27;
    if ALL {
        f.set(Reg(19), Value::Bool(r19));
    }
    // node 31: get "p.bool"
    f.charge()?;
    f.host_get(2, Reg(22)).map_err(|e| rt::at_node(31, e))?;
    // node 27: BoolOr
    f.charge()?;
    let r18: bool = r19 || f.boolean(Reg(22));
    if ALL {
        f.set(Reg(18), Value::Bool(r18));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(if r18 { None } else { None })
}
