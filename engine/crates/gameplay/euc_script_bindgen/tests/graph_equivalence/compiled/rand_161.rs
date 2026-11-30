//! Graph `rand_161` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x715718ad8871d60a`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_161`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_161", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x715718ad8871d60a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(1.0, 2.0, -3.25, 0.125)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .delay(10)
        .host_items(&["probe::poke", "p.entity", "probe::id", "p.bool"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(1)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(6)), &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(7)), &[])
        .block(5)
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .delay_block(10, 0, None)
        .block(16)
        .block(17)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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
    // node 5: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: set "p.entity"
    f.charge()?;
    f.host_set(1, Value::Entity(None)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), Some(BlockId(5))]))
}

/// Block 4, from node 9.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 10.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 12: time
    if ALL { f.charge()?; }
    let r2: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(2), Value::Float(r2));
    }
    let r3: i64 = f.tick();
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    // node 15: get "p.bool"
    if ALL { f.charge()?; }
    let r6: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(15, e))?);
    if ALL {
        f.set(Reg(6), Value::Bool(r6));
    }
    if !ALL { f.charge_n(3)?; }
    // node 14: BoolAnd
    if ALL { f.charge()?; }
    let r5: bool = r6 && false;
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    // node 13: BoolNot
    if ALL { f.charge()?; }
    let r4: bool = !r5;
    if ALL {
        f.set(Reg(4), Value::Bool(r4));
    }
    // node 11: call "probe::id", directly
    if ALL { f.charge()?; }
    let a0 = r3;
    let a1 = r4;
    f.direct_call();
    let r1: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(1), Value::Int(r1));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    f.delay(0, r1, None)
}

/// Block 6, from node 16.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 17.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
