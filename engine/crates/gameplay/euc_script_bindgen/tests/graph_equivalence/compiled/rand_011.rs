//! Graph `rand_011` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd3899d0f3427ee17`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_011`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_011", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd3899d0f3427ee17;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(1))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-3.25, 10.0, 0.125, -3.25)))
        .do_once(6, false)
        .host_items(&["p.bool", "p.entity", "fx.fail", "p.int", "fx.note", "probe::pick", "probe::place", "p.transform"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(0)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(7)), &[Reg(1)])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(8)), &[])
        .block(5)
        .block(6)
        .block(6)
        .block(7)
        .block(10)
        .block(11)
        .block(15)
        .block(25)
        .block(27)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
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
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 2, from node 6.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, None)
}

/// Block 3, from node 7.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.entity"
    f.charge()?;
    let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
    if ALL {
        f.set(Reg(3), Value::Entity(r3));
    }
    if !ALL { f.charge_n(2)?; }
    // node 8: EntityValid
    if ALL { f.charge()?; }
    let r2: bool = matches!(Value::Entity(r3), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(2), Value::Bool(r2));
    }
    // node 7: set "p.bool"
    if ALL { f.charge()?; }
    f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 10.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), Some(BlockId(6)), Some(BlockId(7))]))
}

/// Block 5, from node 11.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 13: variable "v0"
    if ALL { f.charge()?; }
    let r6: i64 = rt::int_of(&f.var(0).map_err(|e| rt::at_node(13, e))?);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 14: get "p.int"
    if ALL { f.charge()?; }
    let r7: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(14, e))?);
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    if !ALL { f.charge_n(2)?; }
    // node 12: IntSub
    if ALL { f.charge()?; }
    let r5: i64 = i64::wrapping_sub(r6, r7);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 11: call "fx.fail"
    if ALL { f.charge()?; }
    let r4: i64 = rt::int_of(&f.host_call_value(2, &[Value::Int(r5)], PinType::Int).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 15.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    let r9: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
    if ALL {
        f.set(Reg(9), Value::Entity(r9));
    }
    // node 18: get "p.entity"
    f.charge()?;
    let r10: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(18, e))?);
    if ALL {
        f.set(Reg(10), Value::Entity(r10));
    }
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = r9;
    let a1 = r10;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r8: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(8), Value::Entity(r8));
    }
    // node 21: get "p.transform"
    f.charge()?;
    let r15: Transform = rt::transform_of(&f.host_value(7, PinType::Transform).map_err(|e| rt::at_node(21, e))?);
    if ALL {
        f.set(Reg(15), Value::Transform(r15));
    }
    if !ALL { f.charge_n(6)?; }
    // node 23: variable "v0"
    if ALL { f.charge()?; }
    let r17: i64 = rt::int_of(&f.var(0).map_err(|e| rt::at_node(23, e))?);
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 22: Int to Float
    if ALL { f.charge()?; }
    let r21: f64 = rt::widen(r17);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    // node 22: Make Vec2
    if ALL { f.charge()?; }
    let r16: Vec2 = Vec2::new(r21 as f32, 0.0);
    if ALL {
        f.set(Reg(16), Value::Vec2(r16));
    }
    // node 24: variable "v1"
    if ALL { f.charge()?; }
    let r18: Vec4 = rt::vec4_of(&f.var(1).map_err(|e| rt::at_node(24, e))?);
    if ALL {
        f.set(Reg(18), Value::Vec4(r18));
    }
    // node 20: Int to Float
    if ALL { f.charge()?; }
    let r23: f64 = rt::widen(r17);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    // node 20: call "probe::place", directly
    if ALL { f.charge()?; }
    let a0 = r15;
    let a1 = r16;
    let a2 = r18;
    let a3 = r23;
    f.direct_call();
    let r14: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(14), Value::Transform(r14));
    }
    if !ALL { f.charge_n(2)?; }
    // node 19: Break Transform
    if ALL { f.charge()?; }
    let r11: Vec3 = r14.translation;
    if ALL {
        f.set(Reg(11), Value::Vec3(r11));
    }
    let r12: Quat = r14.rotation;
    if ALL {
        f.set(Reg(12), Value::Quat(r12));
    }
    let r13: Vec3 = r14.scale;
    if ALL {
        f.set(Reg(13), Value::Vec3(r13));
    }
    // node 15: call "fx.note"
    if ALL { f.charge()?; }
    f.host_call(4, &[Value::Entity(r8), Value::Vec3(r11)], None).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 25.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: get "p.transform"
    f.charge()?;
    let r19: Transform = rt::transform_of(&f.host_value(7, PinType::Transform).map_err(|e| rt::at_node(26, e))?);
    if ALL {
        f.set(Reg(19), Value::Transform(r19));
    }
    // node 25: set "p.transform"
    f.charge()?;
    f.host_set(7, Value::Transform(r19)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 27.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 28: get "p.transform"
    f.charge()?;
    let r20: Transform = rt::transform_of(&f.host_value(7, PinType::Transform).map_err(|e| rt::at_node(28, e))?);
    if ALL {
        f.set(Reg(20), Value::Transform(r20));
    }
    // node 27: set "p.transform"
    f.charge()?;
    f.host_set(7, Value::Transform(r20)).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
