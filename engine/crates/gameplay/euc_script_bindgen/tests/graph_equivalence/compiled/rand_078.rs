//! Graph `rand_078` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5f37f9287fc27c18`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_078`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_078", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5f37f9287fc27c18;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::new(2.0, 0.0, -3.25, 2.0)),
            Value::Vec4(Vec4::new(2.0, 0.0, -3.25, 2.0)),
            Value::Vec3(Vec3::new(2.0, 0.125, 10.0)),
            Value::Int(0),
            Value::Vec3(Vec3::new(2.0, 0.125, 10.0)),
        ])
        .variable("v0", PinType::Float, Value::Float(7.0))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .gate(21, true)
        .host_items(&["p.bool", "p.float", "p.entity", "probe::pick", "fx.mix", "probe::id", "p.vec3", "p.vec2", "probe::ratio", "fx.pick"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(6)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(15)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .block(22)
        .block(25)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 11: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 12: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 13: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(9)).map_err(|e| rt::at_node(13, e))?;
    // node 9: Make Vec4
    f.charge()?;
    let r5: Vec4 = Vec4::new(f.float(Reg(6)) as f32, f.float(Reg(7)) as f32, f.float(Reg(8)) as f32, f.float(Reg(9)) as f32);
    if ALL {
        f.set(Reg(5), Value::Vec4(r5));
    }
    // node 8: Vec4Dot
    f.charge()?;
    let r4: f64 = f64::from(Vec4::ZERO.dot(r5));
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 14: Break Vec4
    f.charge()?;
    let r10: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).x);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).y);
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).z);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).w);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 7: Ge
    f.charge()?;
    let r3: bool = r4 >= r13;
    if ALL {
        f.set(Reg(3), Value::Bool(r3));
    }
    // node 6: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r3)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 15.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(17)).map_err(|e| rt::at_node(19, e))?;
    // node 18: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(17));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::pick", "b", e)))?;
    let r16: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(16), Value::Entity(r16));
    }
    // node 17: call "probe::pick", directly
    f.charge()?;
    let a0 = r16;
    let a1 = f.entity(Reg(17));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(17, rt::arg_failed("probe::pick", "b", e)))?;
    let r15: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(15), Value::Entity(r15));
    }
    // node 20: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(18)).map_err(|e| rt::at_node(20, e))?;
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = r15;
    let a1 = f.entity(Reg(18));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r14: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(14), Value::Entity(r14));
    }
    // node 15: set "p.entity"
    f.charge()?;
    f.host_set(2, Value::Entity(r14)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 21.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 21.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 21.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 21.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 22.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: Break Vec4
    f.charge()?;
    let r10: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).x);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).y);
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).z);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).w);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 24: BreakVec3
    f.charge()?;
    let r20: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).x);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).y);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).z);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 23: Ne
    f.charge()?;
    let r19: bool = r12 != r22;
    if ALL {
        f.set(Reg(19), Value::Bool(r19));
    }
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(if r19 { None } else { Some(BlockId(7)) })
}

/// Block 7, from node 25.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(29)).map_err(|e| rt::at_node(29, e))?;
    // node 28: BreakVec3
    f.charge()?;
    let r26: f64 = f64::from(f.vec3(Reg(29)).x);
    if ALL {
        f.set(Reg(26), Value::Float(r26));
    }
    let r27: f64 = f64::from(f.vec3(Reg(29)).y);
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    let r28: f64 = f64::from(f.vec3(Reg(29)).z);
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    // node 31: get "p.vec2"
    f.charge()?;
    f.host_get(7, Reg(32)).map_err(|e| rt::at_node(31, e))?;
    // node 30: Break Vec2
    f.charge()?;
    let r30: f64 = f64::from(f.vec2(Reg(32)).x);
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    let r31: f64 = f64::from(f.vec2(Reg(32)).y);
    if ALL {
        f.set(Reg(31), Value::Float(r31));
    }
    // node 27: Ge
    f.charge()?;
    let r25: bool = r28 >= r30;
    if ALL {
        f.set(Reg(25), Value::Bool(r25));
    }
    // node 26: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r25;
    f.direct_call();
    let r24: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    // node 33: time
    f.charge()?;
    let r34: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(34), Value::Float(r34));
    }
    let r35: i64 = f.tick();
    if ALL {
        f.set(Reg(35), Value::Int(r35));
    }
    // node 32: call "probe::ratio", directly
    f.charge()?;
    let a0 = 0;
    let a1 = r35;
    f.direct_call();
    let r33: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(32, rt::failed("probe::ratio", e)))?;
    if ALL {
        f.set(Reg(33), Value::Float(r33));
    }
    // node 25: call "fx.mix"
    f.charge()?;
    f.host_call(4, &[Value::Int(r24), Value::Float(r33)], Some(Reg(23))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 34.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 37: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(38)).map_err(|e| rt::at_node(37, e))?;
    // node 24: BreakVec3
    f.charge()?;
    let r20: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).x);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).y);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).z);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 36: Gt
    f.charge()?;
    let r37: bool = f.float(Reg(38)) > r22;
    if ALL {
        f.set(Reg(37), Value::Bool(r37));
    }
    // node 38: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(39)).map_err(|e| rt::at_node(38, e))?;
    // node 39: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(40)).map_err(|e| rt::at_node(39, e))?;
    // node 35: call "fx.pick"
    f.charge()?;
    f.host_call(9, &[Value::Bool(r37), f.get(Reg(39)), f.get(Reg(40))], Some(Reg(36))).map_err(|e| rt::at_node(35, e))?;
    // node 34: set "p.vec3"
    f.charge()?;
    f.host_set(6, f.get(Reg(36))).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
