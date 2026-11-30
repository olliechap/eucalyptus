//! Graph `fx_counted_loop` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x187b38cfe1cb9b35`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_counted_loop`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_counted_loop", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x187b38cfe1cb9b35;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(1),
            Value::Float(0.0),
            Value::Float(40.0),
            Value::Int(0),
        ])
        .variable("n", PinType::Int, Value::Int(0))
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(4)
        .block(6)
        .block(7)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                if !ALL { f.charge_n(3)?; }
                // node 2: variable "n"
                if ALL { f.charge()?; }
                let r2: i64 = rt::int_of(&f.var(0).map_err(|e| rt::at_node(2, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 3: IntAdd
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_add(r2, 1);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 4: set variable "n"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Int(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 4: Copy
                if ALL { f.charge()?; }
                let r4: i64 = r3;
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                if !ALL { f.charge_end(3, BlockId(1))?; }
                // node 5: Int to Float
                if ALL { f.charge()?; }
                let r8: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 5: Lt
                if ALL { f.charge()?; }
                let r5: bool = r8 < 40.0;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r5 { BlockId(0) } else { BlockId(2) }
            }
            2 => {
                // Block 2, from node 7.
                // node 7: set variable "n"
                f.charge()?;
                f.store_var(0, Value::Int(0)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 7: Copy
                if ALL { f.charge()?; }
                let r6: i64 = 0;
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
