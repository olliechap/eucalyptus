//! Graph `rand_091` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2415578fc239b13d`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_091`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_091", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2415578fc239b13d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(1),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 1.0)))
        .variable("v2", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .delay(8)
        .host_items(&["p.entity", "probe::pick", "probe::id", "p.int", "p.bool"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .block(2)
        .block(7)
        .delay_block(8, 0, None)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 2.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(2)).map_err(|e| rt::at_node(5, e))?;
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(6, e))?;
    // node 4: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(3));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(4, rt::arg_failed("probe::pick", "b", e)))?;
    let r1: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(1), Value::Entity(r1));
    }
    // node 3: call "probe::pick", directly
    f.charge()?;
    let a0 = r1;
    let a1 = r1;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(3, rt::arg_failed("probe::pick", "b", e)))?;
    let r0: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(0), Value::Entity(r0));
    }
    // node 2: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r0)).map_err(|e| rt::at_node(2, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: i64 = f.tick();
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 11: IntMul
    f.charge()?;
    let r6: i64 = i64::wrapping_mul(r8, 1);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 10: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(r6, r6);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 16: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(16, e))?;
    // node 14: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(11));
    let a1 = f.boolean(Reg(12));
    f.direct_call();
    let r10: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 13: IntSub
    f.charge()?;
    let r9: i64 = i64::wrapping_sub(r10, 0);
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    // node 9: IntRem
    f.charge()?;
    let r4: i64 = rt::int_rem(r5, r9);
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    f.delay(0, r4, None)
}
