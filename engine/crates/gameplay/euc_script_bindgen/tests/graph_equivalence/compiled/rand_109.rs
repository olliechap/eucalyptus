//! Graph `rand_109` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x56e875ba02d077d4`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_109`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_109", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x56e875ba02d077d4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.001),
            Value::Float(-42.125),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 10.0, 0.5, 0.5)))
        .do_once(12, true)
        .do_once(15, false)
        .host_items(&["probe::twice", "p.bool", "p.float", "p.int"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .block(3)
        .block(4)
        .block(11)
        .block(12)
        .block(12)
        .block(13)
        .block(15)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                // node 3: call "probe::twice"
                f.charge()?;
                let r0: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(3, e))?);
                if ALL {
                    f.set(Reg(0), Value::Int(r0));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 4.
                // node 7: Int to Float
                if ALL { f.charge()?; }
                let r14: f64 = rt::widen(r0);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 8: get "p.float"
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 9: get "p.float"
                f.charge()?;
                let r8: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 10: get "p.float"
                f.charge()?;
                let r9: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 7: Make Vec4
                if ALL { f.charge()?; }
                let r6: Vec4 = Vec4::new(r14 as f32, r7 as f32, r8 as f32, r9 as f32);
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                // node 6: Break Vec4
                if ALL { f.charge()?; }
                let r2: f64 = f64::from(r6.x);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                let r3: f64 = f64::from(r6.y);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: f64 = f64::from(r6.z);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r6.w);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 5: Lt
                if ALL { f.charge()?; }
                let r1: bool = r4 < 0.001;
                if ALL {
                    f.set(Reg(1), Value::Bool(r1));
                }
                // node 4: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Bool(r1)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 11.
                // node 11: call "probe::twice"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 12.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 12.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 13.
                // node 8: get "p.float"
                f.charge()?;
                let r7: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: FloatFloor
                if ALL { f.charge()?; }
                let r11: i64 = rt::floor_to_int(r7);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 13: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Int(r11)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 15.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.do_once(1, false, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 15.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                if !ALL { f.charge_n(2)?; }
                // Block 8, from node 16.
                // node 18: FloatFloor
                if ALL { f.charge()?; }
                let r13: i64 = rt::floor_to_int(-42.125);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 8: get "p.float"
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 14: FloatFloor
                if ALL { f.charge()?; }
                let r11: i64 = rt::floor_to_int(r7);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 17: IntMul
                if ALL { f.charge()?; }
                let r12: i64 = i64::wrapping_mul(r13, r11);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 16: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Int(r12)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
