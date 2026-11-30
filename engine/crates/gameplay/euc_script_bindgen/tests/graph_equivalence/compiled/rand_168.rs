//! Graph `rand_168` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7dc0449e1bed5dbb`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_168`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_168", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7dc0449e1bed5dbb;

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
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }),
            Value::Float(0.0),
            Value::Float(2.25),
            Value::Int(-5),
            Value::Float(2.25),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Int, Value::Int(65536))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 2.0, -1.0, 10.0)))
        .variable("v3", PinType::Bool, Value::Bool(true))
        .gate(9, true)
        .do_once(37, false)
        .do_once(38, false)
        .host_items(&["p.float", "p.vec4", "probe::poke", "probe::tag", "probe::pick", "probe::bump", "probe::id", "p.int"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(9)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(12)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(9)
        .block(9)
        .block(9)
        .block(10)
        .block(16)
        .block(17)
        .block(19)
        .block(30)
        .block(37)
        .block(37)
        .block(38)
        .block(38)
        .block(39)
        .block(40)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
            15 => b15::<ALL>(f)?,
            16 => b16::<ALL>(f)?,
            17 => b17::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), None, Some(BlockId(2))]))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 7: Int to Float
    if ALL { f.charge()?; }
    let f1_f = f.float(Reg(1));
    let r40: f64 = f1_f;
    if ALL {
        f.set(Reg(40), Value::Float(r40));
    }
    // node 7: set "p.float"
    if ALL { f.charge()?; }
    f.host_set(0, Value::Float(r40)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 3, from node 9.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(7)))
}

/// Block 4, from node 9.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(7)))
}

/// Block 5, from node 9.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(7)))
}

/// Block 6, from node 9.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(7)))
}

/// Block 7, from node 10.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.vec4"
    f.charge()?;
    let r6: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(14, e))?);
    if ALL {
        f.set(Reg(6), Value::Vec4(r6));
    }
    if !ALL { f.charge_n(6)?; }
    // node 13: Int to Float
    if ALL { f.charge()?; }
    let f1_f = f.float(Reg(1));
    let r41: f64 = f1_f;
    if ALL {
        f.set(Reg(41), Value::Float(r41));
    }
    // node 13: Vec4Scale
    if ALL { f.charge()?; }
    let r5: Vec4 = r6 * r41 as f32;
    if ALL {
        f.set(Reg(5), Value::Vec4(r5));
    }
    // node 12: Vec4Dot
    if ALL { f.charge()?; }
    let r4: f64 = f64::from(r5.dot(r6));
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 15: Break Quat
    if ALL { f.charge()?; }
    let r7: f64 = f64::from(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }.x);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: f64 = f64::from(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }.y);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    let r9: f64 = f64::from(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }.z);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: f64 = f64::from(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }.w);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    // node 11: Make Vec4
    if ALL { f.charge()?; }
    let r3: Vec4 = Vec4::new(r4 as f32, r4 as f32, r8 as f32, 0.0);
    if ALL {
        f.set(Reg(3), Value::Vec4(r3));
    }
    // node 10: set "p.vec4"
    if ALL { f.charge()?; }
    f.host_set(1, Value::Vec4(r3)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 16.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}

/// Block 9, from node 17.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 18: variable "v0"
    if ALL { f.charge()?; }
    let r12: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(18, e))?);
    if ALL {
        f.set(Reg(12), Value::Entity(r12));
    }
    // node 17: set variable "v0"
    if ALL { f.charge()?; }
    f.store_var(0, Value::Entity(r12)).map_err(|e| rt::at_node(17, e))?;
    if !ALL { f.charge_end(2, BlockId(9))?; }
    // node 17: Copy
    if ALL { f.charge()?; }
    let r11: Option<Entity> = r12;
    if ALL {
        f.set(Reg(11), Value::Entity(r11));
    }
    f.end_block(BlockId(9));
    if ALL { f.charge()?; }
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 19.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(3)?; }
    // node 21: variable "v0"
    if ALL { f.charge()?; }
    let r15: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(21, e))?);
    if ALL {
        f.set(Reg(15), Value::Entity(r15));
    }
    // node 22: variable "v0"
    if ALL { f.charge()?; }
    let r16: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(22, e))?);
    if ALL {
        f.set(Reg(16), Value::Entity(r16));
    }
    // node 20: call "probe::pick", directly
    if ALL { f.charge()?; }
    let a0 = r15;
    let a1 = r16;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(20, rt::arg_failed("probe::pick", "b", e)))?;
    let r14: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(14), Value::Entity(r14));
    }
    if !ALL { f.charge_n(4)?; }
    // node 25: variable "v0"
    if ALL { f.charge()?; }
    let r19: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(25, e))?);
    if ALL {
        f.set(Reg(19), Value::Entity(r19));
    }
    // node 24: EntityValid
    if ALL { f.charge()?; }
    let r18: bool = matches!(Value::Entity(r19), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(18), Value::Bool(r18));
    }
    // node 28: variable "v2"
    if ALL { f.charge()?; }
    let r22: Vec4 = rt::vec4_of(&f.var(2).map_err(|e| rt::at_node(28, e))?);
    if ALL {
        f.set(Reg(22), Value::Vec4(r22));
    }
    // node 29: get "p.vec4"
    if ALL { f.charge()?; }
    let r23: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(29, e))?);
    if ALL {
        f.set(Reg(23), Value::Vec4(r23));
    }
    if !ALL { f.charge_n(4)?; }
    // node 27: Vec4Dot
    if ALL { f.charge()?; }
    let r21: f64 = f64::from(r22.dot(r23));
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    // node 26: Lt
    if ALL { f.charge()?; }
    let r20: bool = r21 < 2.25;
    if ALL {
        f.set(Reg(20), Value::Bool(r20));
    }
    // node 23: BoolAnd
    if ALL { f.charge()?; }
    let r17: bool = r18 && r20;
    if ALL {
        f.set(Reg(17), Value::Bool(r17));
    }
    // node 19: call "probe::tag", directly
    if ALL { f.charge()?; }
    let a0 = r14;
    let a1 = r17;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::tag", "e", e)))?;
    let r13: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(13), Value::Entity(r13));
    }
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 30.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 34: get "p.float"
    f.charge()?;
    let r28: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(34, e))?);
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    if !ALL { f.charge_n(2)?; }
    // node 35: time
    if ALL { f.charge()?; }
    let r29: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    let r30: i64 = f.tick();
    if ALL {
        f.set(Reg(30), Value::Int(r30));
    }
    // node 36: get "p.float"
    if ALL { f.charge()?; }
    let r31: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(36, e))?);
    if ALL {
        f.set(Reg(31), Value::Float(r31));
    }
    if !ALL { f.charge_n(4)?; }
    // node 33: FloatClamp
    if ALL { f.charge()?; }
    let r27: f64 = rt::float_clamp(r28, r29, r31);
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    // node 32: FloatRound
    if ALL { f.charge()?; }
    let r26: i64 = rt::round_to_int(r27);
    if ALL {
        f.set(Reg(26), Value::Int(r26));
    }
    // node 31: IntMin
    if ALL { f.charge()?; }
    let r25: i64 = i64::min(-5, r26);
    if ALL {
        f.set(Reg(25), Value::Int(r25));
    }
    // node 30: set variable "v1"
    if ALL { f.charge()?; }
    f.store_var(1, Value::Int(r25)).map_err(|e| rt::at_node(30, e))?;
    if !ALL { f.charge_end(2, BlockId(11))?; }
    // node 30: Copy
    if ALL { f.charge()?; }
    let r24: i64 = r25;
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    f.end_block(BlockId(11));
    if ALL { f.charge()?; }
    Ok(None)
}

/// Block 12, from node 37.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(14)))
}

/// Block 13, from node 37.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(14)))
}

/// Block 14, from node 38.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(16)))
}

/// Block 15, from node 38.
fn b15<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(16)))
}

/// Block 16, from node 39.
fn b16<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 39: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(39, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(Some(BlockId(17)))
}

/// Block 17, from node 40.
fn b17<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(4)?; }
    // node 44: variable "v1"
    if ALL { f.charge()?; }
    let r36: i64 = rt::int_of(&f.var(1).map_err(|e| rt::at_node(44, e))?);
    if ALL {
        f.set(Reg(36), Value::Int(r36));
    }
    // node 45: variable "v1"
    if ALL { f.charge()?; }
    let r37: i64 = rt::int_of(&f.var(1).map_err(|e| rt::at_node(45, e))?);
    if ALL {
        f.set(Reg(37), Value::Int(r37));
    }
    // node 43: IntSub
    if ALL { f.charge()?; }
    let r35: i64 = i64::wrapping_sub(r36, r37);
    if ALL {
        f.set(Reg(35), Value::Int(r35));
    }
    // node 46: get "p.int"
    if ALL { f.charge()?; }
    let r38: i64 = rt::int_of(&f.host_value(7, PinType::Int).map_err(|e| rt::at_node(46, e))?);
    if ALL {
        f.set(Reg(38), Value::Int(r38));
    }
    if !ALL { f.charge_n(5)?; }
    // node 42: IntMax
    if ALL { f.charge()?; }
    let r34: i64 = i64::max(r35, r38);
    if ALL {
        f.set(Reg(34), Value::Int(r34));
    }
    // node 25: variable "v0"
    if ALL { f.charge()?; }
    let r19: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(25, e))?);
    if ALL {
        f.set(Reg(19), Value::Entity(r19));
    }
    // node 24: EntityValid
    if ALL { f.charge()?; }
    let r18: bool = matches!(Value::Entity(r19), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(18), Value::Bool(r18));
    }
    // node 28: variable "v2"
    if ALL { f.charge()?; }
    let r22: Vec4 = rt::vec4_of(&f.var(2).map_err(|e| rt::at_node(28, e))?);
    if ALL {
        f.set(Reg(22), Value::Vec4(r22));
    }
    // node 29: get "p.vec4"
    if ALL { f.charge()?; }
    let r23: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(29, e))?);
    if ALL {
        f.set(Reg(23), Value::Vec4(r23));
    }
    if !ALL { f.charge_n(4)?; }
    // node 27: Vec4Dot
    if ALL { f.charge()?; }
    let r21: f64 = f64::from(r22.dot(r23));
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    // node 26: Lt
    if ALL { f.charge()?; }
    let r20: bool = r21 < 2.25;
    if ALL {
        f.set(Reg(20), Value::Bool(r20));
    }
    // node 23: BoolAnd
    if ALL { f.charge()?; }
    let r17: bool = r18 && r20;
    if ALL {
        f.set(Reg(17), Value::Bool(r17));
    }
    // node 41: call "probe::id", directly
    if ALL { f.charge()?; }
    let a0 = r34;
    let a1 = r17;
    f.direct_call();
    let r33: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(33), Value::Int(r33));
    }
    if !ALL { f.charge_n(2)?; }
    // node 47: variable "v1"
    if ALL { f.charge()?; }
    let r39: i64 = rt::int_of(&f.var(1).map_err(|e| rt::at_node(47, e))?);
    if ALL {
        f.set(Reg(39), Value::Int(r39));
    }
    // node 40: call "probe::bump", directly
    if ALL { f.charge()?; }
    let a0 = r33;
    let a1 = r39;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(40, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(40, rt::arg_failed("probe::bump", "tag", e)))?;
    let r32: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(32), Value::Int(r32));
    }
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(None)
}
