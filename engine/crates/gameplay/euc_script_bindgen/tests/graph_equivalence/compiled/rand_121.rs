//! Graph `rand_121` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0616acd366cc6cd5`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_121`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_121", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0616acd366cc6cd5;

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
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::new(0.125, 10.0, 0.5)),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::new(0.125, 10.0, 0.5)),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v3", PinType::Bool, Value::Bool(false))
        .gate(5, true)
        .delay(20)
        .do_once(31, false)
        .host_items(&["fx.note", "probe::pick", "p.entity", "p.vec3", "probe::turn", "p.int", "probe::bump", "fx.fail", "p.vec4"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(1)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(7)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(12)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(14)), &[])
        .block(5)
        .block(5)
        .block(5)
        .block(5)
        .block(6)
        .block(7)
        .block(17)
        .delay_block(20, 1, Some(BlockId(8)))
        .block(24)
        .block(25)
        .block(28)
        .block(30)
        .block(31)
        .block(31)
        .block(32)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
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
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 5.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 5.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 6.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), None, Some(BlockId(6))]))
}

/// Block 5, from node 7.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.entity"
    f.charge()?;
    let r4: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
    if ALL {
        f.set(Reg(4), Value::Entity(r4));
    }
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = r4;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(3), Value::Entity(r3));
    }
    // node 13: get "p.vec3"
    f.charge()?;
    let r8: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(13, e))?);
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    if !ALL { f.charge_n(5)?; }
    // node 12: Vec3Sub
    if ALL { f.charge()?; }
    let r7: Vec3 = Vec3::new(0.125, 10.0, 0.5) - r8;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 15: variable "v0"
    if ALL { f.charge()?; }
    let r13: Vec4 = rt::vec4_of(&f.var(0).map_err(|e| rt::at_node(15, e))?);
    if ALL {
        f.set(Reg(13), Value::Vec4(r13));
    }
    // node 14: Break Vec4
    if ALL { f.charge()?; }
    let r9: f64 = f64::from(r13.x);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: f64 = f64::from(r13.y);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: f64 = f64::from(r13.z);
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: f64 = f64::from(r13.w);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    // node 11: Vec3Scale
    if ALL { f.charge()?; }
    let r6: Vec3 = r7 * r10 as f32;
    if ALL {
        f.set(Reg(6), Value::Vec3(r6));
    }
    // node 16: call "probe::turn", directly
    if ALL { f.charge()?; }
    let a0 = Quat::IDENTITY;
    let a1 = r7;
    f.direct_call();
    let r14: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    if !ALL { f.charge_n(2)?; }
    // node 10: Vec3Sub
    if ALL { f.charge()?; }
    let r5: Vec3 = r6 - r14;
    if ALL {
        f.set(Reg(5), Value::Vec3(r5));
    }
    // node 7: call "fx.note"
    if ALL { f.charge()?; }
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r5)], None).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 17.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: get "p.entity"
    f.charge()?;
    let r15: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(18, e))?);
    if ALL {
        f.set(Reg(15), Value::Entity(r15));
    }
    // node 13: get "p.vec3"
    f.charge()?;
    let r8: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(13, e))?);
    if ALL {
        f.set(Reg(8), Value::Vec3(r8));
    }
    if !ALL { f.charge_n(5)?; }
    // node 12: Vec3Sub
    if ALL { f.charge()?; }
    let r7: Vec3 = Vec3::new(0.125, 10.0, 0.5) - r8;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    // node 15: variable "v0"
    if ALL { f.charge()?; }
    let r13: Vec4 = rt::vec4_of(&f.var(0).map_err(|e| rt::at_node(15, e))?);
    if ALL {
        f.set(Reg(13), Value::Vec4(r13));
    }
    // node 14: Break Vec4
    if ALL { f.charge()?; }
    let r9: f64 = f64::from(r13.x);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: f64 = f64::from(r13.y);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: f64 = f64::from(r13.z);
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: f64 = f64::from(r13.w);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    // node 11: Vec3Scale
    if ALL { f.charge()?; }
    let r6: Vec3 = r7 * r10 as f32;
    if ALL {
        f.set(Reg(6), Value::Vec3(r6));
    }
    // node 16: call "probe::turn", directly
    if ALL { f.charge()?; }
    let a0 = Quat::IDENTITY;
    let a1 = r7;
    f.direct_call();
    let r14: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    if !ALL { f.charge_n(3)?; }
    // node 10: Vec3Sub
    if ALL { f.charge()?; }
    let r5: Vec3 = r6 - r14;
    if ALL {
        f.set(Reg(5), Value::Vec3(r5));
    }
    // node 19: wind
    if ALL { f.charge()?; }
    let f0_f = f.float(Reg(0));
    let wind = f.wind(r5, f0_f as f32);
    let r16: Vec3 = wind.0;
    if ALL {
        f.set(Reg(16), Value::Vec3(r16));
    }
    let r17: f64 = wind.1;
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    let r18: f64 = wind.2;
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 17: call "fx.note"
    if ALL { f.charge()?; }
    f.host_call(0, &[Value::Entity(r15), Value::Vec3(r16)], None).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 20.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 22: time
    if ALL { f.charge()?; }
    let r20: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: i64 = f.tick();
    if ALL {
        f.set(Reg(21), Value::Int(r21));
    }
    // node 23: get "p.int"
    if ALL { f.charge()?; }
    let r22: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(23, e))?);
    if ALL {
        f.set(Reg(22), Value::Int(r22));
    }
    if !ALL { f.charge_end(2, BlockId(7))?; }
    // node 21: IntMul
    if ALL { f.charge()?; }
    let r19: i64 = i64::wrapping_mul(r21, r22);
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    f.end_block(BlockId(7));
    if ALL { f.charge()?; }
    f.delay(1, r19, Some(BlockId(8)))
}

/// Block 8, from node 24.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(9)), Some(BlockId(10))]))
}

/// Block 9, from node 25.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 26: time
    if ALL { f.charge()?; }
    let r24: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    let r25: i64 = f.tick();
    if ALL {
        f.set(Reg(25), Value::Int(r25));
    }
    // node 23: get "p.int"
    if ALL { f.charge()?; }
    let r22: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(23, e))?);
    if ALL {
        f.set(Reg(22), Value::Int(r22));
    }
    if !ALL { f.charge_n(2)?; }
    // node 27: IntRem
    if ALL { f.charge()?; }
    let r26: i64 = rt::int_rem(r22, 0);
    if ALL {
        f.set(Reg(26), Value::Int(r26));
    }
    // node 25: call "probe::bump", directly
    if ALL { f.charge()?; }
    let a0 = r25;
    let a1 = r26;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(25, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(25, rt::arg_failed("probe::bump", "tag", e)))?;
    let r23: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(23), Value::Int(r23));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 28.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.int"
    f.charge()?;
    let r28: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(29, e))?);
    if ALL {
        f.set(Reg(28), Value::Int(r28));
    }
    // node 28: call "fx.fail"
    f.charge()?;
    let r27: i64 = rt::int_of(&f.host_call_value(7, &[Value::Int(r28)], PinType::Int).map_err(|e| rt::at_node(28, e))?);
    if ALL {
        f.set(Reg(27), Value::Int(r27));
    }
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 30.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 30: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(30, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}

/// Block 12, from node 31.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(2, false, None)
}

/// Block 13, from node 31.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(2, true, None)
}

/// Block 14, from node 32.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(4)?; }
    // node 34: variable "v0"
    if ALL { f.charge()?; }
    let r30: Vec4 = rt::vec4_of(&f.var(0).map_err(|e| rt::at_node(34, e))?);
    if ALL {
        f.set(Reg(30), Value::Vec4(r30));
    }
    // node 35: variable "v0"
    if ALL { f.charge()?; }
    let r31: Vec4 = rt::vec4_of(&f.var(0).map_err(|e| rt::at_node(35, e))?);
    if ALL {
        f.set(Reg(31), Value::Vec4(r31));
    }
    // node 33: Vec4Sub
    if ALL { f.charge()?; }
    let r29: Vec4 = r30 - r31;
    if ALL {
        f.set(Reg(29), Value::Vec4(r29));
    }
    // node 32: set "p.vec4"
    if ALL { f.charge()?; }
    f.host_set(8, Value::Vec4(r29)).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(None)
}
