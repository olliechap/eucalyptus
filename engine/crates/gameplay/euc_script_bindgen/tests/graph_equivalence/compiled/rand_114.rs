//! Graph `rand_114` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1f59745a7751a0a5`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_114`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_114", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1f59745a7751a0a5;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::new(10.0, 0.0)),
            Value::Int(7),
            Value::Transform(Transform { translation: Vec3::new(-3.25, 2.0, 0.125), rotation: Quat::IDENTITY, scale: Vec3::new(2.0, 1.0, 1.0) }),
            Value::Int(0),
            Value::Int(7),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 1.0, 0.0, 10.0)))
        .delay(12)
        .gate(16, true)
        .host_items(&["p.float", "p.vec4", "p.transform", "p.int", "probe::tag", "p.bool", "probe::bump"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(11)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(8)
        .block(11)
        .delay_block(12, 0, Some(BlockId(4)))
        .block(14)
        .block(15)
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .block(19)
        .block(21)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
        11 => b11::<ALL>(f),
        12 => b12::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(4))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(3), f.get(Reg(4)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec4"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Vec4Dot
    f.charge()?;
    let r5: f64 = f64::from(f.vec4(Reg(6)).dot(Vec4::ZERO));
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 8: set "p.float"
    f.charge()?;
    f.host_set(0, Value::Float(r5)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 11.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec2(Vec2::new(10.0, 0.0))).map_err(|e| rt::at_node(11, e))?;
    // node 11: Copy
    f.charge()?;
    let r7: Vec2 = Vec2::new(10.0, 0.0);
    if ALL {
        f.set(Reg(7), Value::Vec2(r7));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 12.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: IntMul
    f.charge()?;
    let r8: i64 = i64::wrapping_mul(f.int(Reg(1)), 7);
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, r8, Some(BlockId(4)))
}

/// Block 4, from node 14.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: set "p.transform"
    f.charge()?;
    f.host_set(2, Value::Transform(Transform { translation: Vec3::new(-3.25, 2.0, 0.125), rotation: Quat::IDENTITY, scale: Vec3::new(2.0, 1.0, 1.0) })).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 15.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(0)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 6, from node 16.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(10)))
}

/// Block 7, from node 16.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(10)))
}

/// Block 8, from node 16.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(10)))
}

/// Block 9, from node 16.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(10)))
}

/// Block 10, from node 17.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(10)).map_err(|e| rt::at_node(18, e))?;
    // node 17: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.boolean(Reg(10));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::tag", "e", e)))?;
    let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(9), Value::Entity(r9));
    }
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}

/// Block 11, from node 19.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: get "p.bool"
    f.charge()?;
    f.host_get(5, Reg(11)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(if f.boolean(Reg(11)) { None } else { Some(BlockId(12)) })
}

/// Block 12, from node 21.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: IntMul
    f.charge()?;
    let r8: i64 = i64::wrapping_mul(f.int(Reg(1)), 7);
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 25: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: i64 = f.tick();
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 26: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(18)).map_err(|e| rt::at_node(26, e))?;
    // node 24: IntAdd
    f.charge()?;
    let r15: i64 = i64::wrapping_add(r17, f.int(Reg(18)));
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 28: time
    f.charge()?;
    let r20: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: i64 = f.tick();
    if ALL {
        f.set(Reg(21), Value::Int(r21));
    }
    // node 29: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(22)).map_err(|e| rt::at_node(29, e))?;
    // node 27: IntMin
    f.charge()?;
    let r19: i64 = i64::min(r21, f.int(Reg(22)));
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    // node 23: IntMin
    f.charge()?;
    let r14: i64 = i64::min(r15, r19);
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 22: IntSub
    f.charge()?;
    let r13: i64 = i64::wrapping_sub(r8, r14);
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 21: call "probe::bump", directly
    f.charge()?;
    let a0 = r8;
    let a1 = r13;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "tag", e)))?;
    let r12: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(None)
}
