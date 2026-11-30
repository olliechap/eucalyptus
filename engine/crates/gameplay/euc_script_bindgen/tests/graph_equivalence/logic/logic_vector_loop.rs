//! Graph `logic_vector_loop` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6a1b2e6f199cef0a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `logic_vector_loop`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("logic_vector_loop", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6a1b2e6f199cef0a;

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
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(1),
            Value::Float(0.125),
            Value::Float(0.5),
            Value::Float(0.95),
            Value::Float(0.01),
            Value::Float(-0.02),
            Value::Float(0.0),
            Value::Float(64.0),
            Value::Int(0),
        ])
        .variable("v", PinType::Vec3, Value::Vec3(Vec3::new(1.0, 2.0, 3.0)))
        .variable("i", PinType::Int, Value::Int(0))
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(4)
        .block(15)
        .block(17)
        .block(18)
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
                // Block 1, from node 15.
                if !ALL { f.charge_n(11)?; }
                // node 5: variable "v"
                if ALL { f.charge()?; }
                let r5: Vec3 = rt::vec3_of(&f.var(0).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 6: BreakVec3
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r5.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r5.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r5.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 7: FloatAdd
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_add(r7, 0.125);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 8: FloatSub
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_sub(r8, r6);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 9: FloatMul
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_mul(r6, 0.5);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 10: MakeVec3
                if ALL { f.charge()?; }
                let r12: Vec3 = Vec3::new(r9 as f32, r10 as f32, r11 as f32);
                if ALL {
                    f.set(Reg(12), Value::Vec3(r12));
                }
                // node 11: Vec3Scale
                if ALL { f.charge()?; }
                let r13: Vec3 = r12 * 0.95;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 12: Vec3Length
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(r5.length());
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 13: MakeVec3
                if ALL { f.charge()?; }
                let r15: Vec3 = Vec3::new(r14 as f32, 0.01, -0.02);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 14: Vec3Add
                if ALL { f.charge()?; }
                let r16: Vec3 = r13 + r15;
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                // node 15: set variable "v"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec3(r16)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // node 15: Copy
                if ALL { f.charge()?; }
                let r17: Vec3 = r16;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 17.
                if !ALL { f.charge_end(3, BlockId(2))?; }
                // node 16: Int to Float
                if ALL { f.charge()?; }
                let r26: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 16: Lt
                if ALL { f.charge()?; }
                let r18: bool = r26 < 64.0;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r18 { BlockId(0) } else { BlockId(3) }
            }
            3 => {
                // Block 3, from node 18.
                // node 18: set variable "i"
                f.charge()?;
                f.store_var(1, Value::Int(0)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 18: Copy
                if ALL { f.charge()?; }
                let r19: i64 = 0;
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
