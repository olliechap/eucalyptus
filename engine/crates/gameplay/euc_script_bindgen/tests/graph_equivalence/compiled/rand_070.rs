//! Graph `rand_070` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0ac70569b969436c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_070`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_070", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0ac70569b969436c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.5, 1.0, 0.5, 0.125)))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(-1.0, -3.25)))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, -1.0)))
        .variable("v3", PinType::Vec4, Value::Vec4(Vec4::new(10.0, -1.0, 1.0, -3.25)))
        .host_items(&["fx.wrong", "p.float", "p.quat"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .block(2)
        .block(4)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 2.
            if !ALL { f.charge_n(2)?; }
            // node 3: variable "v0"
            if ALL { f.charge()?; }
            let r1: Vec4 = rt::vec4_of(&f.var(0).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(1), Value::Vec4(r1));
            }
            // node 2: set variable "v0"
            if ALL { f.charge()?; }
            f.store_var(0, Value::Vec4(r1)).map_err(|e| rt::at_node(2, e))?;
            if !ALL { f.charge_end(2, BlockId(0))?; }
            // node 2: Copy
            if ALL { f.charge()?; }
            let r0: Vec4 = r1;
            if ALL {
                f.set(Reg(0), Value::Vec4(r0));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 4.
            if !ALL { f.charge_n(4)?; }
            // node 8: variable "v0"
            if ALL { f.charge()?; }
            let r9: Vec4 = rt::vec4_of(&f.var(0).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec4(r9));
            }
            // node 7: Break Vec4
            if ALL { f.charge()?; }
            let r5: f64 = f64::from(r9.x);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            let r6: f64 = f64::from(r9.y);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            let r7: f64 = f64::from(r9.z);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: f64 = f64::from(r9.w);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 6: FloatSub
            if ALL { f.charge()?; }
            let r4: f64 = rt::float_sub(r6, r8);
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 11: get "p.float"
            if ALL { f.charge()?; }
            let r12: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            // node 12: get "p.float"
            f.charge()?;
            let r13: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            if !ALL { f.charge_n(2)?; }
            // node 10: FloatMin
            if ALL { f.charge()?; }
            let r11: f64 = rt::float_min(r12, r13);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            // node 14: get "p.quat"
            if ALL { f.charge()?; }
            let r18: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(18), Value::Quat(r18));
            }
            if !ALL { f.charge_n(4)?; }
            // node 13: Break Quat
            if ALL { f.charge()?; }
            let r14: f64 = f64::from(r18.x);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = f64::from(r18.y);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(r18.z);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = f64::from(r18.w);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 9: FloatDiv
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_div(r11, r17);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 5: FloatDiv
            if ALL { f.charge()?; }
            let r3: f64 = rt::float_div(r4, r10);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            // node 4: call "fx.wrong"
            if ALL { f.charge()?; }
            let r2: f64 = rt::float_of(&f.host_call_value(0, &[Value::Float(r3)], PinType::Float).map_err(|e| rt::at_node(4, e))?);
            if ALL {
                f.set(Reg(2), Value::Float(r2));
            }
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
