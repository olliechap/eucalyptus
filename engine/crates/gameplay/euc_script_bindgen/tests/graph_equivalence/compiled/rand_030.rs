//! Graph `rand_030` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdfe1d037bb3ded26`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_030`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_030", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdfe1d037bb3ded26;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Bool(true),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(7),
            Value::Int(5000000000),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .delay(43)
        .do_once(45, false)
        .host_items(&["fx.wrong", "fx.mix", "p.int", "fx.fail", "fx.count", "fx.note", "probe::turn", "p.vec3", "probe::ratio", "p.quat", "p.float", "probe::id", "p.bool"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(5)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(6)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(14)
        .block(19)
        .block(20)
        .block(21)
        .block(22)
        .block(37)
        .block(42)
        .delay_block(43, 0, Some(BlockId(12)))
        .block(44)
        .block(45)
        .block(45)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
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
        11 => b11::<ALL>(f),
        12 => b12::<ALL>(f),
        13 => b13::<ALL>(f),
        14 => b14::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 7.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[Value::Float(0.0)], Some(Reg(4))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if true { Some(BlockId(2)) } else { Some(BlockId(3)) })
}

/// Block 2, from node 9.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 10.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 11: IntMin
    f.charge()?;
    let r6: i64 = i64::min(f.int(Reg(7)), f.int(Reg(8)));
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 10: Int to Float
    f.charge()?;
    let r42: f64 = f.float(Reg(7));
    if ALL {
        f.set(Reg(42), Value::Float(r42));
    }
    // node 10: call "fx.mix"
    f.charge()?;
    f.host_call(1, &[Value::Int(r6), Value::Float(r42)], Some(Reg(5))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 14.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 18: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 17: FloatFloor
    f.charge()?;
    let r12: i64 = rt::floor_to_int(r13);
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 16: IntMax
    f.charge()?;
    let r11: i64 = i64::max(f.int(Reg(7)), r12);
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 11: IntMin
    f.charge()?;
    let r6: i64 = i64::min(f.int(Reg(7)), f.int(Reg(8)));
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 15: IntRem
    f.charge()?;
    let r10: i64 = rt::int_rem(r11, r6);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 14: call "fx.fail"
    f.charge()?;
    f.host_call(3, &[Value::Int(r10)], Some(Reg(9))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 19.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 20.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: call "fx.count"
    f.charge()?;
    f.host_call(4, &[], Some(Reg(15))).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 21.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[Value::Float(-0.0)], Some(Reg(16))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 22.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: Int to Float
    f.charge()?;
    let r45: f64 = f.float(Reg(15));
    if ALL {
        f.set(Reg(45), Value::Float(r45));
    }
    // node 26: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(20)).map_err(|e| rt::at_node(26, e))?;
    // node 27: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(21)).map_err(|e| rt::at_node(27, e))?;
    // node 25: Vec3Dot
    f.charge()?;
    let r19: f64 = f64::from(f.vec3(Reg(20)).dot(f.vec3(Reg(21))));
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 29: time
    f.charge()?;
    let r23: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: i64 = f.tick();
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    // node 30: time
    f.charge()?;
    let r25: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    let r26: i64 = f.tick();
    if ALL {
        f.set(Reg(26), Value::Int(r26));
    }
    // node 28: call "probe::ratio", directly
    f.charge()?;
    let a0 = r24;
    let a1 = r26;
    f.direct_call();
    let r22: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(28, rt::failed("probe::ratio", e)))?;
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 32: get "p.quat"
    f.charge()?;
    f.host_get(9, Reg(31)).map_err(|e| rt::at_node(32, e))?;
    // node 31: Break Quat
    f.charge()?;
    let r27: f64 = f64::from(f.quat(Reg(31)).x);
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    let r28: f64 = f64::from(f.quat(Reg(31)).y);
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    let r29: f64 = f64::from(f.quat(Reg(31)).z);
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    let r30: f64 = f64::from(f.quat(Reg(31)).w);
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    // node 24: Make Quat
    f.charge()?;
    let r18: Quat = rt::quat_make(r45 as f32, r19 as f32, r22 as f32, r29 as f32);
    if ALL {
        f.set(Reg(18), Value::Quat(r18));
    }
    // node 33: Int to Float
    f.charge()?;
    let r46: f64 = rt::widen(r24);
    if ALL {
        f.set(Reg(46), Value::Float(r46));
    }
    // node 35: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(34)).map_err(|e| rt::at_node(35, e))?;
    // node 34: Int to Float
    f.charge()?;
    let r47: f64 = f.float(Reg(34));
    if ALL {
        f.set(Reg(47), Value::Float(r47));
    }
    // node 36: get "p.float"
    f.charge()?;
    f.host_get(10, Reg(35)).map_err(|e| rt::at_node(36, e))?;
    // node 34: FloatDiv
    f.charge()?;
    let r33: f64 = rt::float_div(r47, f.float(Reg(35)));
    if ALL {
        f.set(Reg(33), Value::Float(r33));
    }
    // node 33: MakeVec3
    f.charge()?;
    let r32: Vec3 = Vec3::new(r46 as f32, f.float(Reg(0)) as f32, r33 as f32);
    if ALL {
        f.set(Reg(32), Value::Vec3(r32));
    }
    // node 23: call "probe::turn", directly
    f.charge()?;
    let a0 = r18;
    let a1 = r32;
    f.direct_call();
    let r17: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(17), Value::Vec3(r17));
    }
    // node 22: call "fx.note"
    f.charge()?;
    f.host_call(5, &[Value::Entity(None), Value::Vec3(r17)], None).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 37.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 41: get "p.bool"
    f.charge()?;
    f.host_get(12, Reg(39)).map_err(|e| rt::at_node(41, e))?;
    // node 40: BoolNot
    f.charge()?;
    let r38: bool = !f.boolean(Reg(39));
    if ALL {
        f.set(Reg(38), Value::Bool(r38));
    }
    // node 39: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(8));
    let a1 = r38;
    f.direct_call();
    let r37: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(37), Value::Int(r37));
    }
    // node 38: call "probe::ratio", directly
    f.charge()?;
    let a0 = r37;
    let a1 = 7;
    f.direct_call();
    let r36: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(38, rt::failed("probe::ratio", e)))?;
    if ALL {
        f.set(Reg(36), Value::Float(r36));
    }
    // node 37: set "p.float"
    f.charge()?;
    f.host_set(10, Value::Float(r36)).map_err(|e| rt::at_node(37, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 42.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(21)).map_err(|e| rt::at_node(27, e))?;
    // node 42: set "p.vec3"
    f.charge()?;
    f.host_set(7, f.get(Reg(21))).map_err(|e| rt::at_node(42, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 43.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.delay(0, 5000000000, Some(BlockId(12)))
}

/// Block 12, from node 44.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(if true { Some(BlockId(14)) } else { None })
}

/// Block 13, from node 45.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 14, from node 45.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.do_once(1, true, None)
}
