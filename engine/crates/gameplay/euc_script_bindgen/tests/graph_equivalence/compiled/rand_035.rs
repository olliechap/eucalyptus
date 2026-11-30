//! Graph `rand_035` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x68296de179b682f4`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_035`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_035", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x68296de179b682f4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.001),
            Value::Entity(None),
            Value::Float(7.0),
            Value::Entity(None),
            Value::Vec3(Vec3::new(1.0, 10.0, 0.0)),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .host_items(&["p.bool", "p.entity", "probe::pick", "p.float", "fx.note", "probe::turn"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .block(3)
        .block(6)
        .block(9)
        .block(12)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: Int to Float
    f.charge()?;
    let r18: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 5: Ge
    f.charge()?;
    let r3: bool = r18 >= 0.001;
    if ALL {
        f.set(Reg(3), Value::Bool(r3));
    }
    // node 4: BoolNot
    f.charge()?;
    let r2: bool = !r3;
    if ALL {
        f.set(Reg(2), Value::Bool(r2));
    }
    // node 3: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(8, e))?;
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(5));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(4), Value::Entity(r4));
    }
    // node 6: set "p.entity"
    f.charge()?;
    f.host_set(1, Value::Entity(r4)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 9.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Le
    f.charge()?;
    let r6: bool = f.float(Reg(7)) <= 7.0;
    if ALL {
        f.set(Reg(6), Value::Bool(r6));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r6 { None } else { None })
}

/// Block 3, from node 12.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(9));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r8: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(8), Value::Entity(r8));
    }
    // node 18: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 19: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(15)).map_err(|e| rt::at_node(19, e))?;
    // node 20: time
    f.charge()?;
    let r16: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: i64 = f.tick();
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 17: Make Quat
    f.charge()?;
    let r12: Quat = rt::quat_make(r13 as f32, r13 as f32, f.float(Reg(15)) as f32, r16 as f32);
    if ALL {
        f.set(Reg(12), Value::Quat(r12));
    }
    // node 16: QuatInverse
    f.charge()?;
    let r11: Quat = r12.inverse();
    if ALL {
        f.set(Reg(11), Value::Quat(r11));
    }
    // node 15: call "probe::turn", directly
    f.charge()?;
    let a0 = r11;
    let a1 = Vec3::new(1.0, 10.0, 0.0);
    f.direct_call();
    let r10: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(10), Value::Vec3(r10));
    }
    // node 12: call "fx.note"
    f.charge()?;
    f.host_call(4, &[Value::Entity(r8), Value::Vec3(r10)], None).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
