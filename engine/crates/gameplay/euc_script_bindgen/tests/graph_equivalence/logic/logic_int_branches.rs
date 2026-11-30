//! Graph `logic_int_branches` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x42a1cd7f78fffc84`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `logic_int_branches`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("logic_int_branches", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x42a1cd7f78fffc84;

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
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(1),
            Value::Int(1103515245),
            Value::Int(12345),
            Value::Int(2147483648),
            Value::Int(3),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(1),
            Value::Float(0.0),
            Value::Float(64.0),
            Value::Int(0),
        ])
        .variable("n", PinType::Int, Value::Int(1))
        .variable("hits", PinType::Int, Value::Int(0))
        .variable("i", PinType::Int, Value::Int(0))
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(4)
        .block(9)
        .block(12)
        .block(15)
        .block(16)
        .block(18)
        .block(19)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut r4: i64 = 0;
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(3)?; }
                // Block 0, from node 4.
                // node 2: variable "i"
                if ALL { f.charge()?; }
                let r2: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(2, e))?;
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 3: IntAdd
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_add(r2, 1);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 4: set variable "i"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Int(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(7, &[(1, BlockId(0))])?; }
                // node 4: Copy
                if ALL { f.charge()?; }
                r4 = r3;
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 9.
                // node 5: variable "n"
                if ALL { f.charge()?; }
                let r5: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(5, e))?;
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 6: IntMul
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_mul(r5, 1103515245);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 7: IntAdd
                if ALL { f.charge()?; }
                let r7: i64 = i64::wrapping_add(r6, 12345);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 8: IntRem
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_rem(r7, 2147483648);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 9: set variable "n"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Int(r8)).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(6, &[(1, BlockId(1)), (5, BlockId(2))])?; }
                // node 9: Copy
                if ALL { f.charge()?; }
                let r9: i64 = r8;
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 12.
                // node 10: IntRem
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_rem(r9, 3);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 11: Int to Float
                if ALL { f.charge()?; }
                let r22: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 11: Eq
                if ALL { f.charge()?; }
                let r11: bool = r22 == 0.0;
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r11 { BlockId(3) } else { BlockId(4) }
            }
            3 => {
                if !ALL { f.charge_n(3)?; }
                // Block 3, from node 15.
                // node 13: variable "hits"
                if ALL { f.charge()?; }
                let r12: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(13, e))?;
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 14: IntAdd
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_add(r12, 1);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 15: set variable "hits"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Int(r13)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 15: Copy
                if ALL { f.charge()?; }
                let r14: i64 = r13;
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                BlockId(4)
            }
            4 => {
                // Block 4, from node 16.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(5)), None]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_end(3, BlockId(5))?; }
                // Block 5, from node 18.
                // node 17: Int to Float
                if ALL { f.charge()?; }
                let r25: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 17: Lt
                if ALL { f.charge()?; }
                let r15: bool = r25 < 64.0;
                if ALL {
                    f.set(Reg(15), Value::Bool(r15));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                if r15 { BlockId(0) } else { BlockId(6) }
            }
            6 => {
                // Block 6, from node 19.
                // node 19: set variable "i"
                f.charge()?;
                f.store_var(2, Value::Int(0)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_end(2, BlockId(6))?; }
                // node 19: Copy
                if ALL { f.charge()?; }
                let r16: i64 = 0;
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
