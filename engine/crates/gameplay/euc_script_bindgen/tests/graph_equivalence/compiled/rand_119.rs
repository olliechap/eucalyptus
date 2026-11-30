//! Graph `rand_119` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcec713a47e0e3d9d`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_119`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_119", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcec713a47e0e3d9d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(-42.125),
            Value::Float(-1.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(1e-7),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(300),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(0.5, 0.5, 0.0)))
        .delay(19)
        .host_items(&["p.vec4", "p.float", "p.vec2", "probe::poke", "p.int", "fx.mix", "probe::turn", "p.vec3", "probe::twice", "probe::bump"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(17)
        .block(18)
        .delay_block(19, 0, Some(BlockId(4)))
        .block(27)
        .block(34)
        .block(35)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 9: Make Vec4
    f.charge()?;
    let r8: Vec4 = Vec4::new(f.float(Reg(9)) as f32, f.float(Reg(0)) as f32, r10 as f32, -1.0);
    if ALL {
        f.set(Reg(8), Value::Vec4(r8));
    }
    // node 8: Break Vec4
    f.charge()?;
    let r4: f64 = f64::from(r8.x);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    let r5: f64 = f64::from(r8.y);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: f64 = f64::from(r8.z);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: f64 = f64::from(r8.w);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 14: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(15)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Vec2
    f.charge()?;
    let r13: f64 = f64::from(f.vec2(Reg(15)).x);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: f64 = f64::from(f.vec2(Reg(15)).y);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 16: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(17)).map_err(|e| rt::at_node(16, e))?;
    // node 15: Vec2Dot
    f.charge()?;
    let r16: f64 = f64::from(f.vec2(Reg(17)).dot(Vec2::ZERO));
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 12: FloatMul
    f.charge()?;
    let r12: f64 = rt::float_mul(r14, r16);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    // node 7: Make Vec4
    f.charge()?;
    let r3: Vec4 = Vec4::new(-42.125, r5 as f32, r12 as f32, 1e-7);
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

/// Block 1, from node 17.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 18.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 19.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(19)).map_err(|e| rt::at_node(21, e))?;
    // node 24: time
    f.charge()?;
    let r22: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    let r23: i64 = f.tick();
    if ALL {
        f.set(Reg(23), Value::Int(r23));
    }
    // node 23: IntRem
    f.charge()?;
    let r21: i64 = rt::int_rem(f.int(Reg(1)), r23);
    if ALL {
        f.set(Reg(21), Value::Int(r21));
    }
    // node 26: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(25)).map_err(|e| rt::at_node(26, e))?;
    // node 25: FloatFloor
    f.charge()?;
    let r24: i64 = rt::floor_to_int(f.float(Reg(25)));
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    // node 22: IntMax
    f.charge()?;
    let r20: i64 = i64::max(r21, r24);
    if ALL {
        f.set(Reg(20), Value::Int(r20));
    }
    // node 20: IntSub
    f.charge()?;
    let r18: i64 = i64::wrapping_sub(f.int(Reg(19)), r20);
    if ALL {
        f.set(Reg(18), Value::Int(r18));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, r18, Some(BlockId(4)))
}

/// Block 4, from node 27.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 30: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(29)).map_err(|e| rt::at_node(30, e))?;
    // node 29: call "probe::turn", directly
    f.charge()?;
    let a0 = Quat::IDENTITY;
    let a1 = f.vec3(Reg(29));
    f.direct_call();
    let r28: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(28), Value::Vec3(r28));
    }
    // node 33: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(32)).map_err(|e| rt::at_node(33, e))?;
    // node 32: Vec3Scale
    f.charge()?;
    let r31: Vec3 = r28 * f.float(Reg(32)) as f32;
    if ALL {
        f.set(Reg(31), Value::Vec3(r31));
    }
    // node 14: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(15)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Vec2
    f.charge()?;
    let r13: f64 = f64::from(f.vec2(Reg(15)).x);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: f64 = f64::from(f.vec2(Reg(15)).y);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 31: Vec3Scale
    f.charge()?;
    let r30: Vec3 = r31 * r13 as f32;
    if ALL {
        f.set(Reg(30), Value::Vec3(r30));
    }
    // node 28: Vec3Dot
    f.charge()?;
    let r27: f64 = f64::from(r28.dot(r30));
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    // node 27: call "fx.mix"
    f.charge()?;
    f.host_call(5, &[Value::Int(0), Value::Float(r27)], Some(Reg(26))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 34.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 34: call "probe::twice"
    f.charge()?;
    f.host_call(8, &[], Some(Reg(33))).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 35.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(19)).map_err(|e| rt::at_node(21, e))?;
    // node 38: IntMul
    f.charge()?;
    let r37: i64 = i64::wrapping_mul(f.int(Reg(19)), 300);
    if ALL {
        f.set(Reg(37), Value::Int(r37));
    }
    // node 37: IntMin
    f.charge()?;
    let r36: i64 = i64::min(f.int(Reg(1)), r37);
    if ALL {
        f.set(Reg(36), Value::Int(r36));
    }
    // node 11: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 36: IntAdd
    f.charge()?;
    let r35: i64 = i64::wrapping_add(r36, r11);
    if ALL {
        f.set(Reg(35), Value::Int(r35));
    }
    // node 40: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(39)).map_err(|e| rt::at_node(40, e))?;
    // node 39: IntSub
    f.charge()?;
    let r38: i64 = i64::wrapping_sub(0, f.int(Reg(39)));
    if ALL {
        f.set(Reg(38), Value::Int(r38));
    }
    // node 35: call "probe::bump", directly
    f.charge()?;
    let a0 = r35;
    let a1 = r38;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(35, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(35, rt::arg_failed("probe::bump", "tag", e)))?;
    let r34: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(34), Value::Int(r34));
    }
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
