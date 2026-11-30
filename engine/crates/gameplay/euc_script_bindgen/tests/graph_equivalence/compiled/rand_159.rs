//! Graph `rand_159` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2a85a3ebe81c7bd1`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_159`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_159", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2a85a3ebe81c7bd1;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(1),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .do_once(12, true)
        .gate(13, false)
        .gate(14, true)
        .host_items(&["fx.count", "p.float", "probe::ratio"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .block(4)
        .block(5)
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(12)
        .block(12)
        .block(13)
        .block(13)
        .block(13)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .block(15)
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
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
            9 => b9::<ALL>(f)?,
            10 => b10::<ALL>(f)?,
            11 => b11::<ALL>(f)?,
            12 => b12::<ALL>(f)?,
            13 => b13::<ALL>(f)?,
            14 => b14::<ALL>(f)?,
            15 => b15::<ALL>(f)?,
            16 => b16::<ALL>(f)?,
            17 => b17::<ALL>(f)?,
            18 => b18::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), None]))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 6.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(3)), Some(BlockId(5))]))
}

/// Block 3, from node 7.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(4))]))
}

/// Block 4, from node 8.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 9.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 10.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 11.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: call "fx.count"
    f.charge()?;
    let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(11, e))?);
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 12.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(13)))
}

/// Block 9, from node 12.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(13)))
}

/// Block 10, from node 13.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(17)))
}

/// Block 11, from node 13.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(17)))
}

/// Block 12, from node 13.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(17)))
}

/// Block 13, from node 13.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(17)))
}

/// Block 14, from node 14.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(2, GateAction::Enter, Some(BlockId(18)))
}

/// Block 15, from node 14.
fn b15<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.gate(2, GateAction::Open, Some(BlockId(18)))
}

/// Block 16, from node 14.
fn b16<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    f.gate(2, GateAction::Close, Some(BlockId(18)))
}

/// Block 17, from node 14.
fn b17<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(17));
    f.charge()?;
    f.gate(2, GateAction::Toggle, Some(BlockId(18)))
}

/// Block 18, from node 15.
fn b18<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: call "probe::ratio", directly
    f.charge()?;
    let a0 = 1;
    let f3_i = f.int(Reg(3));
    let a1 = f3_i;
    f.direct_call();
    let r4: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(16, rt::failed("probe::ratio", e)))?;
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 15: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r4)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
