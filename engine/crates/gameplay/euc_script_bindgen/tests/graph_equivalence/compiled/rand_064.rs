//! Graph `rand_064` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x85283e689451322c`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_064`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_064", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x85283e689451322c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(65536),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Int, Value::Int(7))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .delay(5)
        .delay(14)
        .gate(16, false)
        .host_items(&["probe::id", "probe::pick", "p.entity", "probe::twice", "p.transform", "p.vec3", "p.int"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .delay_block(5, 0, Some(BlockId(1)))
        .block(12)
        .block(13)
        .delay_block(14, 1, Some(BlockId(6)))
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .block(18)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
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
        7 => b7::<ALL>(f),
        8 => b8::<ALL>(f),
        9 => b9::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: IntMax
    f.charge()?;
    let r5: i64 = i64::max(65536, 0);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 10: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = f.entity(Reg(9));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(7), Value::Entity(r7));
    }
    // node 8: EntityValid
    f.charge()?;
    let r6: bool = matches!(Value::Entity(r7), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(6), Value::Bool(r6));
    }
    // node 6: call "probe::id", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r6;
    f.direct_call();
    let r4: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r4, Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: call "probe::twice"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(10))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), Some(BlockId(3))]))
}

/// Block 3, from node 14.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: FloatRound
    f.charge()?;
    let r11: i64 = rt::round_to_int(0.0);
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(1, r11, Some(BlockId(6)))
}

/// Block 4, from node 16.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(2, GateAction::Enter, None)
}

/// Block 5, from node 16.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(2, GateAction::Open, None)
}

/// Block 6, from node 16.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(2, GateAction::Close, None)
}

/// Block 7, from node 16.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(2, GateAction::Toggle, None)
}

/// Block 8, from node 17.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 18.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(17)).map_err(|e| rt::at_node(22, e))?;
    // node 21: Break Transform
    f.charge()?;
    let r14: Vec3 = f.transform(Reg(17)).translation;
    if ALL {
        f.set(Reg(14), Value::Vec3(r14));
    }
    let r15: Quat = f.transform(Reg(17)).rotation;
    if ALL {
        f.set(Reg(15), Value::Quat(r15));
    }
    let r16: Vec3 = f.transform(Reg(17)).scale;
    if ALL {
        f.set(Reg(16), Value::Vec3(r16));
    }
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(18)).map_err(|e| rt::at_node(23, e))?;
    // node 20: Vec3Dot
    f.charge()?;
    let r13: f64 = f64::from(r14.dot(f.vec3(Reg(18))));
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 24: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(19)).map_err(|e| rt::at_node(24, e))?;
    // node 19: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(19));
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    // node 19: Le
    f.charge()?;
    let r12: bool = r13 <= r23;
    if ALL {
        f.set(Reg(12), Value::Bool(r12));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(if r12 { None } else { None })
}
