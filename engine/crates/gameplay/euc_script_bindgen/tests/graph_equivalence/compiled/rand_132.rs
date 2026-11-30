//! Graph `rand_132` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc1a5b691b5a86375`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_132`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_132", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc1a5b691b5a86375;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Float(1.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 1.0, 1.0, 0.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 1.0, -1.0)))
        .variable("v2", PinType::Int, Value::Int(2))
        .delay(9)
        .delay(15)
        .host_items(&["p.vec3", "p.entity", "probe::pick", "fx.wrong", "p.transform", "fx.fail", "probe::twice", "p.bool", "p.float", "p.quat"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(2)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(6)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .block(6)
        .block(8)
        .delay_block(9, 0, Some(BlockId(3)))
        .block(10)
        .block(11)
        .delay_block(15, 1, None)
        .block(16)
        .block(17)
        .block(19)
        .block(21)
        .block(22)
        .block(29)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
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
        10 => b10::<ALL>(f),
        11 => b11::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(5))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(4), f.get(Reg(5)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 2, from node 9.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.delay(0, f.int(Reg(1)), Some(BlockId(3)))
}

/// Block 3, from node 10.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec4(Vec4::ZERO)).map_err(|e| rt::at_node(10, e))?;
    // node 10: Copy
    f.charge()?;
    let r6: Vec4 = Vec4::ZERO;
    if ALL {
        f.set(Reg(6), Value::Vec4(r6));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 11.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 14: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = f.entity(Reg(3));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(9), Value::Entity(r9));
    }
    // node 12: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = r9;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(7), Value::Entity(r7));
    }
    // node 11: set "p.entity"
    f.charge()?;
    f.host_set(1, Value::Entity(r7)).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 15.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.delay(1, f.int(Reg(1)), None)
}

/// Block 6, from node 16.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: call "fx.wrong"
    f.charge()?;
    f.host_call(3, &[Value::Float(1.0)], Some(Reg(10))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 17.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(11)).map_err(|e| rt::at_node(18, e))?;
    // node 17: set "p.transform"
    f.charge()?;
    f.host_set(4, f.get(Reg(11))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 19.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 19: call "fx.fail"
    f.charge()?;
    f.host_call(5, &[Value::Int(r14)], Some(Reg(12))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 21.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: call "probe::twice"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(15))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 22.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    let r20: i64 = f.tick();
    if ALL {
        f.set(Reg(20), Value::Int(r20));
    }
    // node 25: Int to Float
    f.charge()?;
    let r28: f64 = f.float(Reg(15));
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    // node 25: Ne
    f.charge()?;
    let r18: bool = r19 != r28;
    if ALL {
        f.set(Reg(18), Value::Bool(r18));
    }
    // node 28: get "p.float"
    f.charge()?;
    f.host_get(8, Reg(22)).map_err(|e| rt::at_node(28, e))?;
    // node 27: Ne
    f.charge()?;
    let r21: bool = f.float(Reg(10)) != f.float(Reg(22));
    if ALL {
        f.set(Reg(21), Value::Bool(r21));
    }
    // node 24: BoolOr
    f.charge()?;
    let r17: bool = r18 || r21;
    if ALL {
        f.set(Reg(17), Value::Bool(r17));
    }
    // node 23: BoolNot
    f.charge()?;
    let r16: bool = !r17;
    if ALL {
        f.set(Reg(16), Value::Bool(r16));
    }
    // node 22: set "p.bool"
    f.charge()?;
    f.host_set(7, Value::Bool(r16)).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 29.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 32: get "p.quat"
    f.charge()?;
    f.host_get(9, Reg(25)).map_err(|e| rt::at_node(32, e))?;
    // node 31: Int to Float
    f.charge()?;
    let r29: f64 = f.float(Reg(15));
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    // node 31: QuatSlerp
    f.charge()?;
    let r24: Quat = f.quat(Reg(25)).slerp(f.quat(Reg(25)), r29 as f32);
    if ALL {
        f.set(Reg(24), Value::Quat(r24));
    }
    // node 30: QuatInverse
    f.charge()?;
    let r23: Quat = r24.inverse();
    if ALL {
        f.set(Reg(23), Value::Quat(r23));
    }
    // node 29: set "p.quat"
    f.charge()?;
    f.host_set(9, Value::Quat(r23)).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
