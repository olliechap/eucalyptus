//! Graph `rand_004` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbe8b51d89ae5ad3b`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_004`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_004", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbe8b51d89ae5ad3b;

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
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform { translation: Vec3::new(0.0, -3.25, 0.125), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 2.0, 0.5) }),
            Value::Int(0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .delay(16)
        .gate(20, false)
        .do_once(21, false)
        .delay(22)
        .delay(23)
        .gate(27, false)
        .host_items(&["fx.note", "probe::pick", "p.vec3", "p.quat", "p.int", "fx.count"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(9)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .delay_block(16, 0, None)
        .block(19)
        .block(20)
        .block(20)
        .block(20)
        .block(20)
        .block(21)
        .block(21)
        .delay_block(22, 3, None)
        .delay_block(23, 4, Some(BlockId(11)))
        .block(25)
        .block(26)
        .block(27)
        .block(27)
        .block(27)
        .block(27)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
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
    if !ALL { f.charge_n(3)?; }
    // node 9: variable "v0"
    if ALL { f.charge()?; }
    let r5: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(9, e))?);
    if ALL {
        f.set(Reg(5), Value::Entity(r5));
    }
    // node 10: variable "v0"
    if ALL { f.charge()?; }
    let r6: Option<Entity> = rt::entity_of(&f.var(0).map_err(|e| rt::at_node(10, e))?);
    if ALL {
        f.set(Reg(6), Value::Entity(r6));
    }
    // node 8: call "probe::pick", directly
    if ALL { f.charge()?; }
    let a0 = r5;
    let a1 = r6;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(4), Value::Entity(r4));
    }
    // node 7: call "probe::pick", directly
    f.charge()?;
    let f2_e = f.entity(Reg(2));
    let a0 = f2_e;
    let a1 = r4;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(3), Value::Entity(r3));
    }
    // node 14: get "p.vec3"
    f.charge()?;
    let r12: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
    if ALL {
        f.set(Reg(12), Value::Vec3(r12));
    }
    // node 15: get "p.quat"
    f.charge()?;
    let r13: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
    if ALL {
        f.set(Reg(13), Value::Quat(r13));
    }
    if !ALL { f.charge_n(4)?; }
    // node 13: Make Transform
    if ALL { f.charge()?; }
    let r11: Transform = Transform { translation: r12, rotation: r13, scale: r12 };
    if ALL {
        f.set(Reg(11), Value::Transform(r11));
    }
    // node 12: TransformMul
    if ALL { f.charge()?; }
    let r10: Transform = Transform { translation: Vec3::new(0.0, -3.25, 0.125), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 2.0, 0.5) }.mul_transform(&r11);
    if ALL {
        f.set(Reg(10), Value::Transform(r10));
    }
    // node 11: Break Transform
    if ALL { f.charge()?; }
    let r7: Vec3 = r10.translation;
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    let r8: Quat = r10.rotation;
    if ALL {
        f.set(Reg(8), Value::Quat(r8));
    }
    let r9: Vec3 = r10.scale;
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 6: call "fx.note"
    if ALL { f.charge()?; }
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r7)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 16.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: get "p.int"
    f.charge()?;
    let r15: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(18, e))?);
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    if !ALL { f.charge_end(2, BlockId(1))?; }
    // node 17: IntDiv
    if ALL { f.charge()?; }
    let f1_i = f.int(Reg(1));
    let r14: i64 = rt::int_div(f1_i, r15);
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    f.end_block(BlockId(1));
    if ALL { f.charge()?; }
    f.delay(0, r14, None)
}

/// Block 2, from node 19.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: call "fx.count"
    f.charge()?;
    let r16: i64 = rt::int_of(&f.host_call_value(5, &[], PinType::Int).map_err(|e| rt::at_node(19, e))?);
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 20.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(8)))
}

/// Block 4, from node 20.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(8)))
}

/// Block 5, from node 20.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(8)))
}

/// Block 6, from node 20.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(8)))
}

/// Block 7, from node 21.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(9)))
}

/// Block 8, from node 21.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(9)))
}

/// Block 9, from node 22.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.delay(3, 0, None)
}

/// Block 10, from node 23.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: get "p.int"
    f.charge()?;
    let r17: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(24, e))?);
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    f.end_block(BlockId(10));
    f.charge()?;
    f.delay(4, r17, Some(BlockId(11)))
}

/// Block 11, from node 25.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(12)), Some(BlockId(13))]))
}

/// Block 12, from node 26.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 13, from node 27.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(5, GateAction::Enter, None)
}

/// Block 14, from node 27.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(5, GateAction::Open, None)
}

/// Block 15, from node 27.
fn b15<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.gate(5, GateAction::Close, None)
}

/// Block 16, from node 27.
fn b16<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    f.gate(5, GateAction::Toggle, None)
}
