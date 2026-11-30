//! Graph `rand_040` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x067852f9d3502ce2`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_040`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_040", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x067852f9d3502ce2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.5),
            Value::Int(1),
        ])
        .variable("v0", PinType::Int, Value::Int(1))
        .variable("v1", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .delay(3)
        .host_items(&["fx.note", "p.entity", "fx.pick", "p.vec3", "fx.count", "probe::bump", "probe::twice"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .delay_block(3, 0, Some(BlockId(1)))
        .block(5)
        .block(12)
        .block(13)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 4: Int to Float
    f.charge()?;
    let r16: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 4: FloatRound
    f.charge()?;
    let r2: i64 = rt::round_to_int(r16);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r2, Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(6, e))?;
    // node 10: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(10)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Break Quat
    f.charge()?;
    let r6: f64 = f64::from(f.quat(Reg(10)).x);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: f64 = f64::from(f.quat(Reg(10)).y);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: f64 = f64::from(f.quat(Reg(10)).z);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    let r9: f64 = f64::from(f.quat(Reg(10)).w);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 8: Lt
    f.charge()?;
    let r5: bool = r8 < 0.5;
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(11, e))?;
    // node 7: call "fx.pick"
    f.charge()?;
    f.host_call(2, &[Value::Bool(r5), f.get(Reg(11)), f.get(Reg(11))], Some(Reg(4))).map_err(|e| rt::at_node(7, e))?;
    // node 5: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(3)), f.get(Reg(4))], None).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: call "fx.count"
    f.charge()?;
    f.host_call(4, &[], Some(Reg(12))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 13.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(10)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Break Quat
    f.charge()?;
    let r6: f64 = f64::from(f.quat(Reg(10)).x);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: f64 = f64::from(f.quat(Reg(10)).y);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: f64 = f64::from(f.quat(Reg(10)).z);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    let r9: f64 = f64::from(f.quat(Reg(10)).w);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 14: FloatFloor
    f.charge()?;
    let r14: i64 = rt::floor_to_int(r6);
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 13: call "probe::bump", directly
    f.charge()?;
    let a0 = 1;
    let a1 = r14;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "tag", e)))?;
    let r13: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 15.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), None]))
}

/// Block 5, from node 16.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: call "probe::twice"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(15))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
