//! Graph `fx_long_block` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4c4aa80245318e72`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_long_block`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_long_block", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4c4aa80245318e72;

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
            Value::Float(-0.0),
            Value::Float(1.0),
            Value::Float(-1.0),
            Value::Float(0.5),
            Value::Float(2.25),
            Value::Float(-3.75),
            Value::Float(100.0),
            Value::Float(0.001),
            Value::Float(1234.5678),
            Value::Float(0.1),
            Value::Float(7.0),
            Value::Float(-42.125),
            Value::Float(1e-7),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Float(1.0),
            Value::Float(-1.0),
            Value::Float(0.5),
            Value::Float(2.25),
            Value::Float(-3.75),
            Value::Float(100.0),
            Value::Float(0.001),
            Value::Float(1234.5678),
            Value::Float(0.1),
            Value::Float(7.0),
            Value::Float(-42.125),
            Value::Float(1e-7),
            Value::Float(0.0),
            Value::Float(-0.0),
        ])
        .host_items(&["p.float", "probe::poke"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(33)
        .block(34)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 33.
            // node 2: get "p.float"
            f.charge()?;
            let r2: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(2, e))?);
            if ALL {
                f.set(Reg(2), Value::Float(r2));
            }
            if !ALL { f.charge_n(31)?; }
            // node 3: FloatAdd
            if ALL { f.charge()?; }
            let r3: f64 = rt::float_add(r2, 0.0);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            // node 4: FloatMul
            if ALL { f.charge()?; }
            let r4: f64 = rt::float_mul(r3, -0.0);
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 5: FloatSub
            if ALL { f.charge()?; }
            let r5: f64 = rt::float_sub(r4, 1.0);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 6: FloatDiv
            if ALL { f.charge()?; }
            let r6: f64 = rt::float_div(r5, -1.0);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            // node 7: FloatMax
            if ALL { f.charge()?; }
            let r7: f64 = rt::float_max(r6, 0.5);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            // node 8: FloatMin
            if ALL { f.charge()?; }
            let r8: f64 = rt::float_min(r7, 2.25);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 9: FloatAdd
            if ALL { f.charge()?; }
            let r9: f64 = rt::float_add(r8, -3.75);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 10: FloatMul
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_mul(r9, 100.0);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 11: FloatSub
            if ALL { f.charge()?; }
            let r11: f64 = rt::float_sub(r10, 0.001);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            // node 12: FloatDiv
            if ALL { f.charge()?; }
            let r12: f64 = rt::float_div(r11, 1234.5678);
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            // node 13: FloatMax
            if ALL { f.charge()?; }
            let r13: f64 = rt::float_max(r12, 0.1);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            // node 14: FloatMin
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_min(r13, 7.0);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 15: FloatAdd
            if ALL { f.charge()?; }
            let r15: f64 = rt::float_add(r14, -42.125);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            // node 16: FloatMul
            if ALL { f.charge()?; }
            let r16: f64 = rt::float_mul(r15, 1e-7);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 17: FloatSub
            if ALL { f.charge()?; }
            let r17: f64 = rt::float_sub(r16, 0.0);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 18: FloatDiv
            if ALL { f.charge()?; }
            let r18: f64 = rt::float_div(r17, -0.0);
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 19: FloatMax
            if ALL { f.charge()?; }
            let r19: f64 = rt::float_max(r18, 1.0);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            // node 20: FloatMin
            if ALL { f.charge()?; }
            let r20: f64 = rt::float_min(r19, -1.0);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            // node 21: FloatAdd
            if ALL { f.charge()?; }
            let r21: f64 = rt::float_add(r20, 0.5);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            // node 22: FloatMul
            if ALL { f.charge()?; }
            let r22: f64 = rt::float_mul(r21, 2.25);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            // node 23: FloatSub
            if ALL { f.charge()?; }
            let r23: f64 = rt::float_sub(r22, -3.75);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            // node 24: FloatDiv
            if ALL { f.charge()?; }
            let r24: f64 = rt::float_div(r23, 100.0);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            // node 25: FloatMax
            if ALL { f.charge()?; }
            let r25: f64 = rt::float_max(r24, 0.001);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 26: FloatMin
            if ALL { f.charge()?; }
            let r26: f64 = rt::float_min(r25, 1234.5678);
            if ALL {
                f.set(Reg(26), Value::Float(r26));
            }
            // node 27: FloatAdd
            if ALL { f.charge()?; }
            let r27: f64 = rt::float_add(r26, 0.1);
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            // node 28: FloatMul
            if ALL { f.charge()?; }
            let r28: f64 = rt::float_mul(r27, 7.0);
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            // node 29: FloatSub
            if ALL { f.charge()?; }
            let r29: f64 = rt::float_sub(r28, -42.125);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            // node 30: FloatDiv
            if ALL { f.charge()?; }
            let r30: f64 = rt::float_div(r29, 1e-7);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 31: FloatMax
            if ALL { f.charge()?; }
            let r31: f64 = rt::float_max(r30, 0.0);
            if ALL {
                f.set(Reg(31), Value::Float(r31));
            }
            // node 32: FloatMin
            if ALL { f.charge()?; }
            let r32: f64 = rt::float_min(r31, -0.0);
            if ALL {
                f.set(Reg(32), Value::Float(r32));
            }
            // node 33: set "p.float"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Float(r32)).map_err(|e| rt::at_node(33, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 34.
            // node 34: call "probe::poke", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            crate::probe::api::poke(rt::lend_mut(cx));
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
