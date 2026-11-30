//! Graph `rand_148` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7ce043c2bce74b4b`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_148`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_148", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7ce043c2bce74b4b;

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
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::new(0.0, 0.5, 0.125, 2.0)),
            Value::Float(100.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::new(2.0, -3.25, 0.0, -1.0)),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .gate(22, false)
        .host_items(&["fx.note", "probe::pick", "p.entity", "p.vec4", "p.vec2", "p.float", "fx.mix", "probe::twice"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(10)
        .block(19)
        .block(20)
        .block(22)
        .block(22)
        .block(22)
        .block(22)
        .block(23)
        .block(24)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
    // node 8: get "p.entity"
    f.charge()?;
    let r4: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
    if ALL {
        f.set(Reg(4), Value::Entity(r4));
    }
    // node 9: get "p.entity"
    f.charge()?;
    let r5: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
    if ALL {
        f.set(Reg(5), Value::Entity(r5));
    }
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = r4;
    let a1 = r5;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(3), Value::Entity(r3));
    }
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 10.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.vec2"
    f.charge()?;
    let r10: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(14, e))?);
    if ALL {
        f.set(Reg(10), Value::Vec2(r10));
    }
    if !ALL { f.charge_n(3)?; }
    // node 13: Vec2Sub
    if ALL { f.charge()?; }
    let r9: Vec2 = r10 - r10;
    if ALL {
        f.set(Reg(9), Value::Vec2(r9));
    }
    // node 12: Break Vec2
    if ALL { f.charge()?; }
    let r7: f64 = f64::from(r9.x);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: f64 = f64::from(r9.y);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 17: get "p.vec4"
    if ALL { f.charge()?; }
    let r13: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(17, e))?);
    if ALL {
        f.set(Reg(13), Value::Vec4(r13));
    }
    if !ALL { f.charge_n(5)?; }
    // node 16: Vec4Scale
    if ALL { f.charge()?; }
    let r12: Vec4 = r13 * r8 as f32;
    if ALL {
        f.set(Reg(12), Value::Vec4(r12));
    }
    // node 15: Vec4Dot
    if ALL { f.charge()?; }
    let r11: f64 = f64::from(Vec4::new(0.0, 0.5, 0.125, 2.0).dot(r12));
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    // node 18: FloatMul
    if ALL { f.charge()?; }
    let f0_f = f.float(Reg(0));
    let r14: f64 = rt::float_mul(f0_f, 0.0);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 11: Make Vec4
    if ALL { f.charge()?; }
    let r6: Vec4 = Vec4::new(r8 as f32, r11 as f32, 100.0, r14 as f32);
    if ALL {
        f.set(Reg(6), Value::Vec4(r6));
    }
    // node 10: set "p.vec4"
    if ALL { f.charge()?; }
    f.host_set(3, Value::Vec4(r6)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 19.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 18: FloatMul
    if ALL { f.charge()?; }
    let f0_f = f.float(Reg(0));
    let r14: f64 = rt::float_mul(f0_f, 0.0);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 19: set "p.float"
    if ALL { f.charge()?; }
    f.host_set(5, Value::Float(r14)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 20.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 21: Vec4Length
    if ALL { f.charge()?; }
    let r16: f64 = f64::from(Vec4::new(2.0, -3.25, 0.0, -1.0).length());
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 20: call "fx.mix"
    if ALL { f.charge()?; }
    let r15: f64 = rt::float_of(&f.host_call_value(6, &[Value::Int(0), Value::Float(r16)], PinType::Float).map_err(|e| rt::at_node(20, e))?);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 4, from node 22.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(8)))
}

/// Block 5, from node 22.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(8)))
}

/// Block 6, from node 22.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(8)))
}

/// Block 7, from node 22.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(8)))
}

/// Block 8, from node 23.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 23: call "probe::twice"
    f.charge()?;
    let r17: i64 = rt::int_of(&f.host_call_value(7, &[], PinType::Int).map_err(|e| rt::at_node(23, e))?);
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 24.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: call "probe::twice"
    f.charge()?;
    let r18: i64 = rt::int_of(&f.host_call_value(7, &[], PinType::Int).map_err(|e| rt::at_node(24, e))?);
    if ALL {
        f.set(Reg(18), Value::Int(r18));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
