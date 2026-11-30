//! Graph `rand_047` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc0dda2ee281978f5`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_047`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_047", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc0dda2ee281978f5;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::new(0.5, 1.0, 0.5)),
            Value::Float(-42.125),
            Value::Vec4(Vec4::new(-1.0, 10.0, 0.0, -1.0)),
            Value::Vec4(Vec4::new(0.5, 2.0, 0.5, 2.0)),
            Value::Vec4(Vec4::new(-3.25, 0.5, 10.0, 1.0)),
            Value::Vec4(Vec4::new(-1.0, 10.0, 0.0, -1.0)),
            Value::Vec4(Vec4::new(0.5, 2.0, 0.5, 2.0)),
            Value::Int(65536),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(0.125, 2.0)))
        .variable("v2", PinType::Int, Value::Int(0))
        .gate(18, false)
        .delay(34)
        .host_items(&["fx.note", "probe::pick", "p.entity", "probe::turn", "p.quat", "p.float", "p.int", "p.bool", "fx.fail"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(13)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(17)
        .block(18)
        .block(18)
        .block(18)
        .block(18)
        .block(19)
        .block(23)
        .block(32)
        .block(33)
        .delay_block(34, 1, None)
        .block(35)
        .block(36)
        .block(38)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        let next = match block.0 {
            0 => b0::<ALL>(f)?,
            1 => b1::<ALL>(f)?,
            2 => b2::<ALL>(f)?,
            3 => b3::<ALL>(f)?,
            4 => b4::<ALL>(f)?,
            5 => b5::<ALL>(f)?,
            6 => b6::<ALL>(f)?,
            7 => b7::<ALL>(f)?,
            8 => b8::<ALL>(f)?,
            9 => b9::<ALL>(f)?,
            10 => b10::<ALL>(f)?,
            11 => b11::<ALL>(f)?,
            12 => b12::<ALL>(f)?,
            13 => b13::<ALL>(f)?,
            14 => b14::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.entity"
    f.charge()?;
    let r6: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(10, e))?);
    if ALL {
        f.set(Reg(6), Value::Entity(r6));
    }
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = r6;
    let a1 = r6;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(5), Value::Entity(r5));
    }
    // node 11: get "p.entity"
    f.charge()?;
    let r7: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(7), Value::Entity(r7));
    }
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r7;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(4), Value::Entity(r4));
    }
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = r4;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(3), Value::Entity(r3));
    }
    // node 15: get "p.quat"
    f.charge()?;
    let r11: Quat = rt::quat_of(&f.host_value(4, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
    if ALL {
        f.set(Reg(11), Value::Quat(r11));
    }
    // node 16: get "p.float"
    f.charge()?;
    let r12: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(16, e))?);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    if !ALL { f.charge_n(3)?; }
    // node 14: QuatSlerp
    if ALL { f.charge()?; }
    let r10: Quat = r11.slerp(Quat::IDENTITY, r12 as f32);
    if ALL {
        f.set(Reg(10), Value::Quat(r10));
    }
    // node 13: QuatMul
    if ALL { f.charge()?; }
    let r9: Quat = r10 * r10;
    if ALL {
        f.set(Reg(9), Value::Quat(r9));
    }
    // node 12: call "probe::turn", directly
    if ALL { f.charge()?; }
    let a0 = r9;
    let a1 = Vec3::new(0.5, 1.0, 0.5);
    f.direct_call();
    let r8: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r8)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 17.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: set "p.int"
    f.charge()?;
    let f1_v = f.get(Reg(1));
    f.host_set(6, f1_v).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 18.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(7)))
}

/// Block 4, from node 18.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(7)))
}

/// Block 5, from node 18.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(7)))
}

/// Block 6, from node 18.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(7)))
}

/// Block 7, from node 19.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(4)?; }
    // node 22: Vec4Add
    if ALL { f.charge()?; }
    let r18: Vec4 = Vec4::new(-1.0, 10.0, 0.0, -1.0) + Vec4::new(0.5, 2.0, 0.5, 2.0);
    if ALL {
        f.set(Reg(18), Value::Vec4(r18));
    }
    // node 21: Break Vec4
    if ALL { f.charge()?; }
    let r14: f64 = f64::from(r18.x);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(r18.y);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(r18.z);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: f64 = f64::from(r18.w);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 20: Ge
    if ALL { f.charge()?; }
    let r13: bool = -42.125 >= r16;
    if ALL {
        f.set(Reg(13), Value::Bool(r13));
    }
    // node 19: set "p.bool"
    if ALL { f.charge()?; }
    f.host_set(7, Value::Bool(r13)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 23.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: get "p.quat"
    f.charge()?;
    let r22: Quat = rt::quat_of(&f.host_value(4, PinType::Quat).map_err(|e| rt::at_node(27, e))?);
    if ALL {
        f.set(Reg(22), Value::Quat(r22));
    }
    // node 28: get "p.quat"
    f.charge()?;
    let r23: Quat = rt::quat_of(&f.host_value(4, PinType::Quat).map_err(|e| rt::at_node(28, e))?);
    if ALL {
        f.set(Reg(23), Value::Quat(r23));
    }
    if !ALL { f.charge_n(6)?; }
    // node 26: QuatMul
    if ALL { f.charge()?; }
    let r21: Quat = r22 * r23;
    if ALL {
        f.set(Reg(21), Value::Quat(r21));
    }
    // node 25: QuatInverse
    if ALL { f.charge()?; }
    let r20: Quat = r21.inverse();
    if ALL {
        f.set(Reg(20), Value::Quat(r20));
    }
    // node 30: Vec4Length
    if ALL { f.charge()?; }
    let r25: f64 = f64::from(Vec4::new(-3.25, 0.5, 10.0, 1.0).length());
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    // node 22: Vec4Add
    if ALL { f.charge()?; }
    let r18: Vec4 = Vec4::new(-1.0, 10.0, 0.0, -1.0) + Vec4::new(0.5, 2.0, 0.5, 2.0);
    if ALL {
        f.set(Reg(18), Value::Vec4(r18));
    }
    // node 21: Break Vec4
    if ALL { f.charge()?; }
    let r14: f64 = f64::from(r18.x);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(r18.y);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(r18.z);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: f64 = f64::from(r18.w);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 31: get "p.float"
    if ALL { f.charge()?; }
    let r26: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(31, e))?);
    if ALL {
        f.set(Reg(26), Value::Float(r26));
    }
    // node 16: get "p.float"
    f.charge()?;
    let r12: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(16, e))?);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    if !ALL { f.charge_n(3)?; }
    // node 29: Make Quat
    if ALL { f.charge()?; }
    let r24: Quat = rt::quat_make(r25 as f32, r17 as f32, r26 as f32, r12 as f32);
    if ALL {
        f.set(Reg(24), Value::Quat(r24));
    }
    // node 24: QuatMul
    if ALL { f.charge()?; }
    let r19: Quat = r20 * r24;
    if ALL {
        f.set(Reg(19), Value::Quat(r19));
    }
    // node 23: set "p.quat"
    if ALL { f.charge()?; }
    f.host_set(4, Value::Quat(r19)).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 32.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 32: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 33.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(11)), Some(BlockId(12))]))
}

/// Block 11, from node 34.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    let f1_i = f.int(Reg(1));
    f.delay(1, f1_i, None)
}

/// Block 12, from node 35.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 35: set "p.int"
    f.charge()?;
    let f1_v = f.get(Reg(1));
    f.host_set(6, f1_v).map_err(|e| rt::at_node(35, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(None)
}

/// Block 13, from node 36.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 37: get "p.int"
    f.charge()?;
    let r28: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(37, e))?);
    if ALL {
        f.set(Reg(28), Value::Int(r28));
    }
    // node 36: call "fx.fail"
    f.charge()?;
    let r27: i64 = rt::int_of(&f.host_call_value(8, &[Value::Int(r28)], PinType::Int).map_err(|e| rt::at_node(36, e))?);
    if ALL {
        f.set(Reg(27), Value::Int(r27));
    }
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 38.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(4)?; }
    // node 41: time
    if ALL { f.charge()?; }
    let r32: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(32), Value::Float(r32));
    }
    let r33: i64 = f.tick();
    if ALL {
        f.set(Reg(33), Value::Int(r33));
    }
    // node 40: IntMax
    if ALL { f.charge()?; }
    let r31: i64 = i64::max(r33, r33);
    if ALL {
        f.set(Reg(31), Value::Int(r31));
    }
    // node 39: IntDiv
    if ALL { f.charge()?; }
    let r30: i64 = rt::int_div(r31, 65536);
    if ALL {
        f.set(Reg(30), Value::Int(r30));
    }
    // node 38: call "fx.fail"
    if ALL { f.charge()?; }
    let r29: i64 = rt::int_of(&f.host_call_value(8, &[Value::Int(r30)], PinType::Int).map_err(|e| rt::at_node(38, e))?);
    if ALL {
        f.set(Reg(29), Value::Int(r29));
    }
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(None)
}
