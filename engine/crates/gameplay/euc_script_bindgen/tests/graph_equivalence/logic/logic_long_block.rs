//! Graph `logic_long_block` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xacbb11d12dd4feae`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `logic_long_block`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("logic_long_block", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xacbb11d12dd4feae;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
            Value::Float(0.999),
            Value::Float(-50.0),
            Value::Float(0.0625),
            Value::Float(50.0),
            Value::Float(1.0005),
        ])
        .variable("x", PinType::Float, Value::Float(1.0))
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(51)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(50)?; }
            // Block 0, from node 51.
            // node 2: variable "x"
            if ALL { f.charge()?; }
            let r2: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(2, e))?;
            if ALL {
                f.set(Reg(2), Value::Float(r2));
            }
            // node 3: FloatAdd
            if ALL { f.charge()?; }
            let f0_f = f.float(Reg(0));
            let r3: f64 = rt::float_add(r2, f0_f);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            // node 4: FloatMul
            if ALL { f.charge()?; }
            let r4: f64 = rt::float_mul(r3, 0.999);
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 5: FloatMax
            if ALL { f.charge()?; }
            let r5: f64 = rt::float_max(r4, -50.0);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 6: FloatSub
            if ALL { f.charge()?; }
            let r6: f64 = rt::float_sub(r5, 0.0625);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            // node 7: FloatMin
            if ALL { f.charge()?; }
            let r7: f64 = rt::float_min(r6, 50.0);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            // node 8: FloatDiv
            if ALL { f.charge()?; }
            let r8: f64 = rt::float_div(r7, 1.0005);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 9: FloatAdd
            if ALL { f.charge()?; }
            let r9: f64 = rt::float_add(r8, f0_f);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 10: FloatMul
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_mul(r9, 0.999);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 11: FloatMax
            if ALL { f.charge()?; }
            let r11: f64 = rt::float_max(r10, -50.0);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            // node 12: FloatSub
            if ALL { f.charge()?; }
            let r12: f64 = rt::float_sub(r11, 0.0625);
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            // node 13: FloatMin
            if ALL { f.charge()?; }
            let r13: f64 = rt::float_min(r12, 50.0);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            // node 14: FloatDiv
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_div(r13, 1.0005);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 15: FloatAdd
            if ALL { f.charge()?; }
            let r15: f64 = rt::float_add(r14, f0_f);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            // node 16: FloatMul
            if ALL { f.charge()?; }
            let r16: f64 = rt::float_mul(r15, 0.999);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 17: FloatMax
            if ALL { f.charge()?; }
            let r17: f64 = rt::float_max(r16, -50.0);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 18: FloatSub
            if ALL { f.charge()?; }
            let r18: f64 = rt::float_sub(r17, 0.0625);
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 19: FloatMin
            if ALL { f.charge()?; }
            let r19: f64 = rt::float_min(r18, 50.0);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            // node 20: FloatDiv
            if ALL { f.charge()?; }
            let r20: f64 = rt::float_div(r19, 1.0005);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            // node 21: FloatAdd
            if ALL { f.charge()?; }
            let r21: f64 = rt::float_add(r20, f0_f);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            // node 22: FloatMul
            if ALL { f.charge()?; }
            let r22: f64 = rt::float_mul(r21, 0.999);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            // node 23: FloatMax
            if ALL { f.charge()?; }
            let r23: f64 = rt::float_max(r22, -50.0);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            // node 24: FloatSub
            if ALL { f.charge()?; }
            let r24: f64 = rt::float_sub(r23, 0.0625);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            // node 25: FloatMin
            if ALL { f.charge()?; }
            let r25: f64 = rt::float_min(r24, 50.0);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 26: FloatDiv
            if ALL { f.charge()?; }
            let r26: f64 = rt::float_div(r25, 1.0005);
            if ALL {
                f.set(Reg(26), Value::Float(r26));
            }
            // node 27: FloatAdd
            if ALL { f.charge()?; }
            let r27: f64 = rt::float_add(r26, f0_f);
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            // node 28: FloatMul
            if ALL { f.charge()?; }
            let r28: f64 = rt::float_mul(r27, 0.999);
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            // node 29: FloatMax
            if ALL { f.charge()?; }
            let r29: f64 = rt::float_max(r28, -50.0);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            // node 30: FloatSub
            if ALL { f.charge()?; }
            let r30: f64 = rt::float_sub(r29, 0.0625);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 31: FloatMin
            if ALL { f.charge()?; }
            let r31: f64 = rt::float_min(r30, 50.0);
            if ALL {
                f.set(Reg(31), Value::Float(r31));
            }
            // node 32: FloatDiv
            if ALL { f.charge()?; }
            let r32: f64 = rt::float_div(r31, 1.0005);
            if ALL {
                f.set(Reg(32), Value::Float(r32));
            }
            // node 33: FloatAdd
            if ALL { f.charge()?; }
            let r33: f64 = rt::float_add(r32, f0_f);
            if ALL {
                f.set(Reg(33), Value::Float(r33));
            }
            // node 34: FloatMul
            if ALL { f.charge()?; }
            let r34: f64 = rt::float_mul(r33, 0.999);
            if ALL {
                f.set(Reg(34), Value::Float(r34));
            }
            // node 35: FloatMax
            if ALL { f.charge()?; }
            let r35: f64 = rt::float_max(r34, -50.0);
            if ALL {
                f.set(Reg(35), Value::Float(r35));
            }
            // node 36: FloatSub
            if ALL { f.charge()?; }
            let r36: f64 = rt::float_sub(r35, 0.0625);
            if ALL {
                f.set(Reg(36), Value::Float(r36));
            }
            // node 37: FloatMin
            if ALL { f.charge()?; }
            let r37: f64 = rt::float_min(r36, 50.0);
            if ALL {
                f.set(Reg(37), Value::Float(r37));
            }
            // node 38: FloatDiv
            if ALL { f.charge()?; }
            let r38: f64 = rt::float_div(r37, 1.0005);
            if ALL {
                f.set(Reg(38), Value::Float(r38));
            }
            // node 39: FloatAdd
            if ALL { f.charge()?; }
            let r39: f64 = rt::float_add(r38, f0_f);
            if ALL {
                f.set(Reg(39), Value::Float(r39));
            }
            // node 40: FloatMul
            if ALL { f.charge()?; }
            let r40: f64 = rt::float_mul(r39, 0.999);
            if ALL {
                f.set(Reg(40), Value::Float(r40));
            }
            // node 41: FloatMax
            if ALL { f.charge()?; }
            let r41: f64 = rt::float_max(r40, -50.0);
            if ALL {
                f.set(Reg(41), Value::Float(r41));
            }
            // node 42: FloatSub
            if ALL { f.charge()?; }
            let r42: f64 = rt::float_sub(r41, 0.0625);
            if ALL {
                f.set(Reg(42), Value::Float(r42));
            }
            // node 43: FloatMin
            if ALL { f.charge()?; }
            let r43: f64 = rt::float_min(r42, 50.0);
            if ALL {
                f.set(Reg(43), Value::Float(r43));
            }
            // node 44: FloatDiv
            if ALL { f.charge()?; }
            let r44: f64 = rt::float_div(r43, 1.0005);
            if ALL {
                f.set(Reg(44), Value::Float(r44));
            }
            // node 45: FloatAdd
            if ALL { f.charge()?; }
            let r45: f64 = rt::float_add(r44, f0_f);
            if ALL {
                f.set(Reg(45), Value::Float(r45));
            }
            // node 46: FloatMul
            if ALL { f.charge()?; }
            let r46: f64 = rt::float_mul(r45, 0.999);
            if ALL {
                f.set(Reg(46), Value::Float(r46));
            }
            // node 47: FloatMax
            if ALL { f.charge()?; }
            let r47: f64 = rt::float_max(r46, -50.0);
            if ALL {
                f.set(Reg(47), Value::Float(r47));
            }
            // node 48: FloatSub
            if ALL { f.charge()?; }
            let r48: f64 = rt::float_sub(r47, 0.0625);
            if ALL {
                f.set(Reg(48), Value::Float(r48));
            }
            // node 49: FloatMin
            if ALL { f.charge()?; }
            let r49: f64 = rt::float_min(r48, 50.0);
            if ALL {
                f.set(Reg(49), Value::Float(r49));
            }
            // node 50: FloatDiv
            if ALL { f.charge()?; }
            let r50: f64 = rt::float_div(r49, 1.0005);
            if ALL {
                f.set(Reg(50), Value::Float(r50));
            }
            // node 51: set variable "x"
            if ALL { f.charge()?; }
            f.store_var(0, Value::Float(r50)).map_err(|e| rt::at_node(51, e))?;
            if !ALL { f.charge_end(2, BlockId(0))?; }
            // node 51: Copy
            if ALL { f.charge()?; }
            let r51: f64 = r50;
            if ALL {
                f.set(Reg(51), Value::Float(r51));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
