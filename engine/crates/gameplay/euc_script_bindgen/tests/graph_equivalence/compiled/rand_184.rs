//! Graph `rand_184` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5ce1d78861e28714`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_184`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_184", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5ce1d78861e28714;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(-42.125),
            Value::Vec4(Vec4::new(0.0, 0.0, 0.125, 0.5)),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Int, Value::Int(0))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .do_once(4, false)
        .do_once(5, false)
        .host_items(&["p.vec4", "p.int", "p.float"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(0)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(4)
        .block(5)
        .block(5)
        .block(6)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(1, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 5.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(1, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 6.
                // node 10: get "p.int"
                f.charge()?;
                let r4: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_n(2)?; }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let r11: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 11: get "p.float"
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                if !ALL { f.charge_n(3)?; }
                // node 12: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 9: Make Vec4
                if ALL { f.charge()?; }
                let r3: Vec4 = Vec4::new(r11 as f32, -42.125, r5 as f32, r6 as f32);
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                // node 14: get "p.vec4"
                if ALL { f.charge()?; }
                let r9: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                if !ALL { f.charge_n(3)?; }
                // node 13: Vec4Sub
                if ALL { f.charge()?; }
                let r8: Vec4 = r9 - Vec4::new(0.0, 0.0, 0.125, 0.5);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 8: Vec4Add
                if ALL { f.charge()?; }
                let r2: Vec4 = r3 + r8;
                if ALL {
                    f.set(Reg(2), Value::Vec4(r2));
                }
                // node 15: get "p.vec4"
                if ALL { f.charge()?; }
                let r10: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 7: Vec4Sub
                if ALL { f.charge()?; }
                let r1: Vec4 = r2 - r10;
                if ALL {
                    f.set(Reg(1), Value::Vec4(r1));
                }
                // node 6: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec4(r1)).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
