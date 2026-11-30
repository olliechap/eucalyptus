//! Graph `fx_latent_flow` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x58b2c2c5bdb7e962`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_latent_flow`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_latent_flow", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x58b2c2c5bdb7e962;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(4),
        ])
        .gate(2, false)
        .do_once(6, false)
        .delay(8)
        .host_items(&["p.int", "fx.count"])
        .events(&["e2"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(1)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(2)), &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(3)), &[])
        .entry(7, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(5)), &[Reg(2)])
        .block(2)
        .block(2)
        .block(2)
        .block(2)
        .block(6)
        .block(6)
        .delay_block(8, 2, Some(BlockId(7)))
        .block(11)
        .block(12)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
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

/// Block 0, from node 2.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 2.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 2.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 2.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 6.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(6)))
}

/// Block 5, from node 6.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(6)))
}

/// Block 6, from node 8.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    let r3: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(9, e))?);
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    if !ALL { f.charge_end(2, BlockId(6))?; }
    // node 10: IntRem
    if ALL { f.charge()?; }
    let r4: i64 = rt::int_rem(r3, 4);
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    f.end_block(BlockId(6));
    if ALL { f.charge()?; }
    f.delay(2, r4, Some(BlockId(7)))
}

/// Block 7, from node 11.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: call "fx.count"
    f.charge()?;
    let r5: i64 = rt::int_of(&f.host_call_value(1, &[], PinType::Int).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 12.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
