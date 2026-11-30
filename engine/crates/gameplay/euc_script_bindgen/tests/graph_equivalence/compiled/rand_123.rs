//! Graph `rand_123` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xea1debd0f7c59462`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_123`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_123", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xea1debd0f7c59462;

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
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Vec4(Vec4::new(0.0, -1.0, 0.125, 2.0)),
            Value::Vec4(Vec4::new(-1.0, 0.0, 0.125, 10.0)),
            Value::Int(0),
            Value::Float(-1.0),
            Value::Float(7.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(1.0, 0.0, -1.0, 0.125)))
        .host_items(&["p.vec4", "probe::bump", "p.entity", "p.transform", "p.vec3", "probe::poke", "p.float", "probe::scaled", "probe::id", "p.int", "fx.fail"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(8)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(12)
        .block(15)
        .block(18)
        .block(19)
        .block(25)
        .block(28)
        .block(29)
        .block(35)
        .block(36)
        .block(38)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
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
        5 => b5::<ALL>(f),
        6 => b6::<ALL>(f),
        7 => b7::<ALL>(f),
        8 => b8::<ALL>(f),
        9 => b9::<ALL>(f),
        10 => b10::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec4Add
    f.charge()?;
    let r6: Vec4 = f.vec4(Reg(7)) + Vec4::new(0.0, -1.0, 0.125, 2.0);
    if ALL {
        f.set(Reg(6), Value::Vec4(r6));
    }
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 8: Vec4Sub
    f.charge()?;
    let r5: Vec4 = r6 - f.vec4(Reg(8));
    if ALL {
        f.set(Reg(5), Value::Vec4(r5));
    }
    // node 7: Vec4Add
    f.charge()?;
    let r4: Vec4 = r5 + Vec4::new(-1.0, 0.0, 0.125, 10.0);
    if ALL {
        f.set(Reg(4), Value::Vec4(r4));
    }
    // node 6: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Vec4(r4)).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    let r3: Vec4 = r4;
    if ALL {
        f.set(Reg(3), Value::Vec4(r3));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: i64 = f.tick();
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 13: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(0, r12);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 12: call "probe::bump", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r10;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "tag", e)))?;
    let r9: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(9), Value::Int(r9));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(14)).map_err(|e| rt::at_node(17, e))?;
    // node 16: EntityValid
    f.charge()?;
    let r13: bool = matches!(f.get(Reg(14)), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(13), Value::Bool(r13));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r13 { None } else { None })
}

/// Block 3, from node 18.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), Some(BlockId(6))]))
}

/// Block 4, from node 19.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: i64 = f.tick();
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 23: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(21)).map_err(|e| rt::at_node(23, e))?;
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(22)).map_err(|e| rt::at_node(24, e))?;
    // node 22: TransformPoint
    f.charge()?;
    let r20: Vec3 = f.transform(Reg(21)).transform_point(f.vec3(Reg(22)));
    if ALL {
        f.set(Reg(20), Value::Vec3(r20));
    }
    // node 21: wind
    f.charge()?;
    let wind = f.wind(r20, 7.0);
    let r17: Vec3 = wind.0;
    if ALL {
        f.set(Reg(17), Value::Vec3(r17));
    }
    let r18: f64 = wind.1;
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    let r19: f64 = wind.2;
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 20: MakeVec3
    f.charge()?;
    let r16: Vec3 = Vec3::new(r11 as f32, -1.0, r18 as f32);
    if ALL {
        f.set(Reg(16), Value::Vec3(r16));
    }
    // node 19: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec3(r16)).map_err(|e| rt::at_node(19, e))?;
    // node 19: Copy
    f.charge()?;
    let r15: Vec3 = r16;
    if ALL {
        f.set(Reg(15), Value::Vec3(r15));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 25.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: Int to Float
    f.charge()?;
    let r40: f64 = f.float(Reg(9));
    if ALL {
        f.set(Reg(40), Value::Float(r40));
    }
    // node 27: Gt
    f.charge()?;
    let r24: bool = r40 > 0.0;
    if ALL {
        f.set(Reg(24), Value::Bool(r24));
    }
    // node 26: BoolNot
    f.charge()?;
    let r23: bool = !r24;
    if ALL {
        f.set(Reg(23), Value::Bool(r23));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(if r23 { None } else { None })
}

/// Block 6, from node 28.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 28: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 29.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: i64 = f.tick();
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 13: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(0, r12);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 33: get "p.int"
    f.charge()?;
    f.host_get(9, Reg(28)).map_err(|e| rt::at_node(33, e))?;
    // node 27: Int to Float
    f.charge()?;
    let r43: f64 = f.float(Reg(9));
    if ALL {
        f.set(Reg(43), Value::Float(r43));
    }
    // node 27: Gt
    f.charge()?;
    let r24: bool = r43 > 0.0;
    if ALL {
        f.set(Reg(24), Value::Bool(r24));
    }
    // node 32: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(28));
    let a1 = r24;
    f.direct_call();
    let r27: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(27), Value::Int(r27));
    }
    // node 31: Int to Float
    f.charge()?;
    let r45: f64 = rt::widen(r27);
    if ALL {
        f.set(Reg(45), Value::Float(r45));
    }
    // node 34: get "p.float"
    f.charge()?;
    f.host_get(6, Reg(29)).map_err(|e| rt::at_node(34, e))?;
    // node 31: FloatSub
    f.charge()?;
    let r26: f64 = rt::float_sub(r45, f.float(Reg(29)));
    if ALL {
        f.set(Reg(26), Value::Float(r26));
    }
    // node 30: call "probe::scaled", directly
    f.charge()?;
    let a0 = r10;
    let a1 = r26;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(30, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r25: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    // node 29: set "p.float"
    f.charge()?;
    f.host_set(6, Value::Float(r25)).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 35.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 35: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(35, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 36.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 37: get "p.int"
    f.charge()?;
    f.host_get(9, Reg(31)).map_err(|e| rt::at_node(37, e))?;
    // node 36: call "fx.fail"
    f.charge()?;
    f.host_call(10, &[f.get(Reg(31))], Some(Reg(30))).map_err(|e| rt::at_node(36, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 38.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 40: get "p.int"
    f.charge()?;
    f.host_get(9, Reg(33)).map_err(|e| rt::at_node(40, e))?;
    // node 39: Int to Float
    f.charge()?;
    let r46: f64 = f.float(Reg(33));
    if ALL {
        f.set(Reg(46), Value::Float(r46));
    }
    // node 41: get "p.int"
    f.charge()?;
    f.host_get(9, Reg(34)).map_err(|e| rt::at_node(41, e))?;
    // node 39: Int to Float
    f.charge()?;
    let r47: f64 = f.float(Reg(34));
    if ALL {
        f.set(Reg(47), Value::Float(r47));
    }
    // node 39: Ge
    f.charge()?;
    let r32: bool = r46 >= r47;
    if ALL {
        f.set(Reg(32), Value::Bool(r32));
    }
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(if r32 { None } else { None })
}
