//! Graph `rand_065` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1a5dd9d93036a848`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_065`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_065", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1a5dd9d93036a848;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(1.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Bool, Value::Bool(true))
        .do_once(4, false)
        .gate(16, true)
        .host_items(&["p.float", "p.int", "probe::twice"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(7)), &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(4)
        .block(5)
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 4.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 5.
                // node 9: time
                if ALL { f.charge()?; }
                let r5: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: i64 = f.tick();
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 10: get "p.float"
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: FloatMin
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_min(r5, r7);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 7: FloatMax
                if ALL { f.charge()?; }
                let r3: f64 = rt::float_max(r4, 1.0);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 14: get "p.int"
                f.charge()?;
                let r11: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_end(6, BlockId(3))?; }
                // node 12: IntAdd
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_add(r10, r11);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 15: IntSub
                if ALL { f.charge()?; }
                let r12: i64 = i64::wrapping_sub(r6, r9);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 11: IntMax
                if ALL { f.charge()?; }
                let r8: i64 = i64::max(r9, r12);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r15: f64 = rt::widen(r8);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 6: Ne
                if ALL { f.charge()?; }
                let r2: bool = r3 != r15;
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                if r2 { return Ok(None) } else { return Ok(None) }
            }
            4 => {
                // Block 4, from node 16.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 16.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 16.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 16.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 17.
                // node 17: call "probe::twice"
                f.charge()?;
                let r13: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
