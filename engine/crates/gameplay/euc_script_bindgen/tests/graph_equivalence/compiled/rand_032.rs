//! Graph `rand_032` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x29e715d3ccb75eb6`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_032`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_032", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x29e715d3ccb75eb6;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(-42.125),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .gate(21, false)
        .host_items(&["fx.note", "p.entity", "probe::twice", "fx.mix", "probe::bump", "probe::weigh", "p.float", "p.vec3", "probe::poke"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(5)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(9)
        .block(10)
        .block(11)
        .block(12)
        .block(20)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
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
    // node 7: get "p.entity"
    f.charge()?;
    let r2: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
    if ALL {
        f.set(Reg(2), Value::Entity(r2));
    }
    if !ALL { f.charge_n(2)?; }
    // node 8: variable "v0"
    if ALL { f.charge()?; }
    let r3: Vec3 = rt::vec3_of(&f.var(0).map_err(|e| rt::at_node(8, e))?);
    if ALL {
        f.set(Reg(3), Value::Vec3(r3));
    }
    // node 6: call "fx.note"
    if ALL { f.charge()?; }
    f.host_call(0, &[Value::Entity(r2), Value::Vec3(r3)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 9.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: call "probe::twice"
    f.charge()?;
    let r4: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(9, e))?);
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 3, from node 11.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: call "fx.mix"
    f.charge()?;
    let f4_v = f.get(Reg(4));
    let r5: f64 = rt::float_of(&f.host_call_value(3, &[f4_v, Value::Float(-42.125)], PinType::Float).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 12.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 14: Int to Float
    if ALL { f.charge()?; }
    let f4_f = f.float(Reg(4));
    let r18: f64 = f4_f;
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 16: get "p.float"
    if ALL { f.charge()?; }
    let r10: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(16, e))?);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    // node 15: call "probe::weigh", directly
    f.charge()?;
    let a0 = r10;
    let a1 = 0;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::weigh", "y", e)))?;
    let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 18: get "p.vec3"
    f.charge()?;
    let r14: Vec3 = rt::vec3_of(&f.host_value(7, PinType::Vec3).map_err(|e| rt::at_node(18, e))?);
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    // node 19: get "p.float"
    f.charge()?;
    let r15: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(19, e))?);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    if !ALL { f.charge_n(4)?; }
    // node 17: wind
    if ALL { f.charge()?; }
    let wind = f.wind(r14, r15 as f32);
    let r11: Vec3 = wind.0;
    if ALL {
        f.set(Reg(11), Value::Vec3(r11));
    }
    let r12: f64 = wind.1;
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: f64 = wind.2;
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 14: FloatClamp
    if ALL { f.charge()?; }
    let r8: f64 = rt::float_clamp(r18, r9, r13);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 13: FloatRound
    if ALL { f.charge()?; }
    let r7: i64 = rt::round_to_int(r8);
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 12: call "probe::bump", directly
    if ALL { f.charge()?; }
    let a0 = 0;
    let a1 = r7;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "tag", e)))?;
    let r6: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 20.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 6, from node 21.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 7, from node 21.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 8, from node 21.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 9, from node 21.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}
