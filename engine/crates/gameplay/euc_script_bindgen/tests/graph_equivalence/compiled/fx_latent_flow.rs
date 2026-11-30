//! Graph `fx_latent_flow` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x58b2c2c5bdb7e962`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_latent_flow`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_latent_flow", FINGERPRINT, 4, layout, run::<false>, run::<true>);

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
        block = match block.0 {
            0 => {
                // Block 0, from node 2.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 2.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 2.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 2.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 6.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 6.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 8.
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
                match f.delay(2, r4, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 11.
                // node 11: call "fx.count"
                f.charge()?;
                let r5: i64 = rt::int_of(&f.host_call_value(1, &[], PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 12.
                // node 12: emit "e2"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(12, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
