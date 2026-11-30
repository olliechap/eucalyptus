//! Graph `rand_186` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2272fdb0deee740a`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_186`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_186", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2272fdb0deee740a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
        ])
        .variable("v0", PinType::Int, Value::Int(5000000000))
        .delay(7)
        .gate(16, false)
        .gate(17, true)
        .delay(23)
        .host_items(&["probe::twice", "p.int", "probe::tag", "fx.note", "probe::turn", "p.transform", "fx.count"])
        .events(&["e2", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(16)), &[])
        .block(4)
        .block(5)
        .block(6)
        .delay_block(7, 0, None)
        .block(12)
        .block(13)
        .block(14)
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .block(17)
        .block(17)
        .block(17)
        .block(18)
        .block(22)
        .delay_block(23, 3, Some(BlockId(18)))
        .block(25)
        .block(26)
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
            18 => b18::<ALL>(f)?,
            19 => b19::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 4: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3))]))
}

/// Block 2, from node 6.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: call "probe::twice"
    f.charge()?;
    let r2: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(6, e))?);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 7.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_end(5, BlockId(3))?; }
    // node 11: time
    if ALL { f.charge()?; }
    let r6: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: i64 = f.tick();
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 10: FloatSub
    if ALL { f.charge()?; }
    let r5: f64 = rt::float_sub(0.0, r6);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 9: FloatAbs
    if ALL { f.charge()?; }
    let r4: f64 = f64::abs(r5);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 8: FloatRound
    if ALL { f.charge()?; }
    let r3: i64 = rt::round_to_int(r4);
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    f.end_block(BlockId(3));
    if ALL { f.charge()?; }
    f.delay(0, r3, None)
}

/// Block 4, from node 12.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: set "p.int"
    f.charge()?;
    let f1_v = f.get(Reg(1));
    f.host_set(1, f1_v).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 13.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: call "probe::twice"
    f.charge()?;
    let r8: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(13, e))?);
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 14.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 15: EntityValid
    if ALL { f.charge()?; }
    let r10: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(10), Value::Bool(r10));
    }
    // node 14: call "probe::tag", directly
    if ALL { f.charge()?; }
    let a0 = None;
    let a1 = r10;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::tag", "e", e)))?;
    let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(9), Value::Entity(r9));
    }
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 16.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(13)))
}

/// Block 8, from node 16.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(13)))
}

/// Block 9, from node 16.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(13)))
}

/// Block 10, from node 16.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(13)))
}

/// Block 11, from node 17.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(2, GateAction::Enter, Some(BlockId(15)))
}

/// Block 12, from node 17.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(2, GateAction::Open, Some(BlockId(15)))
}

/// Block 13, from node 17.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(2, GateAction::Close, Some(BlockId(15)))
}

/// Block 14, from node 17.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(2, GateAction::Toggle, Some(BlockId(15)))
}

/// Block 15, from node 18.
fn b15<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: get "p.transform"
    f.charge()?;
    let r15: Transform = rt::transform_of(&f.host_value(5, PinType::Transform).map_err(|e| rt::at_node(21, e))?);
    if ALL {
        f.set(Reg(15), Value::Transform(r15));
    }
    if !ALL { f.charge_n(2)?; }
    // node 20: Break Transform
    if ALL { f.charge()?; }
    let r12: Vec3 = r15.translation;
    if ALL {
        f.set(Reg(12), Value::Vec3(r12));
    }
    let r13: Quat = r15.rotation;
    if ALL {
        f.set(Reg(13), Value::Quat(r13));
    }
    let r14: Vec3 = r15.scale;
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    // node 19: call "probe::turn", directly
    if ALL { f.charge()?; }
    let a0 = Quat::IDENTITY;
    let a1 = r14;
    f.direct_call();
    let r11: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(11), Value::Vec3(r11));
    }
    // node 18: call "fx.note"
    f.charge()?;
    f.host_call(3, &[Value::Entity(None), Value::Vec3(r11)], None).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(None)
}

/// Block 16, from node 22.
fn b16<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: call "fx.count"
    f.charge()?;
    let r16: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(22, e))?);
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(Some(BlockId(17)))
}

/// Block 17, from node 23.
fn b17<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_end(2, BlockId(17))?; }
    // node 24: FloatRound
    if ALL { f.charge()?; }
    let f0_f = f.float(Reg(0));
    let r17: i64 = rt::round_to_int(f0_f);
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    f.end_block(BlockId(17));
    if ALL { f.charge()?; }
    f.delay(3, r17, Some(BlockId(18)))
}

/// Block 18, from node 25.
fn b18<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: call "probe::twice"
    f.charge()?;
    let r18: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(25, e))?);
    if ALL {
        f.set(Reg(18), Value::Int(r18));
    }
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(Some(BlockId(19)))
}

/// Block 19, from node 26.
fn b19<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(19));
    f.charge()?;
    Ok(None)
}
