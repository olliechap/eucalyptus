//! Graph `logic_float_loop` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0d3ac9cffeda2bbb`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `logic_float_loop`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("logic_float_loop", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0d3ac9cffeda2bbb;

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
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(1),
            Value::Float(0.0),
            Value::Float(0.5),
            Value::Float(0.25),
            Value::Float(1.01),
            Value::Float(0.3),
            Value::Float(-100.0),
            Value::Float(100.0),
            Value::Float(0.0),
            Value::Float(64.0),
            Value::Int(0),
        ])
        .variable("acc", PinType::Float, Value::Float(0.0))
        .variable("i", PinType::Int, Value::Int(0))
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(4)
        .block(11)
        .block(13)
        .block(14)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                if !ALL { f.charge_n(3)?; }
                // node 2: variable "i"
                if ALL { f.charge()?; }
                let r2: i64 = rt::int_of(&f.var(1).map_err(|e| rt::at_node(2, e))?);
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
                f.store_var(1, Value::Int(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 4: Copy
                if ALL { f.charge()?; }
                let r4: i64 = r3;
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 11.
                if !ALL { f.charge_n(8)?; }
                // node 5: variable "acc"
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_of(&f.var(0).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r15: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 6: FloatMul
                if ALL { f.charge()?; }
                let r6: f64 = rt::float_mul(r15, 0.5);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 7: FloatLerp
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_lerp(r5, r6, 0.25);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 8: FloatMul
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_mul(r7, 1.01);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 9: FloatSub
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_sub(r8, 0.3);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 10: FloatClamp
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_clamp(r9, -100.0, 100.0);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 11: set variable "acc"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Float(r10)).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // node 11: Copy
                if ALL { f.charge()?; }
                let r11: f64 = r10;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 13.
                if !ALL { f.charge_end(3, BlockId(2))?; }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let r22: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 12: Lt
                if ALL { f.charge()?; }
                let r12: bool = r22 < 64.0;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r12 { BlockId(0) } else { BlockId(3) }
            }
            3 => {
                // Block 3, from node 14.
                // node 14: set variable "i"
                f.charge()?;
                f.store_var(1, Value::Int(0)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 14: Copy
                if ALL { f.charge()?; }
                let r13: i64 = 0;
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
