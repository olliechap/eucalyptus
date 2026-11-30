//! Graph `door` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x639b2c1557eac080`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `door`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::Game> = CompiledGraph::new("door", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x639b2c1557eac080;

type F<'r> = Frame<'r, crate::Game>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Int(2),
            Value::Bool(true),
            Value::Int(1),
            Value::Float(2.0),
            Value::Float(1.0),
        ])
        .variable("count", PinType::Int, Value::Int(0))
        .delay(2)
        .host_items(&["door.open", "pawn.height", "log"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(4, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .delay_block(2, 0, Some(BlockId(1)))
        .block(3)
        .block(5)
        .block(8)
        .block(12)
        .block(13)
        .capability(HostCapability::ReadProperty("pawn.height".to_string()))
        .capability(HostCapability::WriteProperty("door.open".to_string()))
        .capability(HostCapability::CallFunction("log".to_string()))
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
                match f.delay(0, 2, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 3.
                // node 3: set "door.open"
                f.charge()?;
                f.host_set(0, Value::Bool(true)).map_err(|e| rt::at_node(3, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                // Block 2, from node 5.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(3)), Some(BlockId(4))]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_n(3)?; }
                // Block 3, from node 8.
                // node 6: variable "count"
                if ALL { f.charge()?; }
                let r2: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(6, e))?;
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 7: IntAdd
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_add(r2, 1);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 8: set variable "count"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Int(r3)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 8: Copy
                if ALL { f.charge()?; }
                let r4: i64 = r3;
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            4 => {
                // Block 4, from node 12.
                // node 9: get "pawn.height"
                f.charge()?;
                let r5: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                if !ALL { f.charge_end(3, BlockId(4))?; }
                // node 10: FloatMul
                if ALL { f.charge()?; }
                let r6: f64 = rt::float_mul(r5, 2.0);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 11: Gt
                if ALL { f.charge()?; }
                let r7: bool = r6 > 1.0;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                if r7 { BlockId(5) } else { return Ok(None) }
            }
            5 => {
                // Block 5, from node 13.
                // node 13: call "log"
                f.charge()?;
                let f1_v = f.get(Reg(1));
                f.host_call(2, &[f1_v], None).map_err(|e| rt::at_node(13, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
