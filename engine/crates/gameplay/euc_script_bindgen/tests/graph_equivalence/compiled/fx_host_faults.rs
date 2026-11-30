//! Graph `fx_host_faults` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x23db9107dc84e6ae`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_host_faults`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_host_faults", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x23db9107dc84e6ae;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(9),
            Value::Bool(true),
            Value::Float(1.5),
        ])
        .host_items(&["p.float", "probe::ratio", "p.int", "probe::tag", "p.entity", "probe::scaled", "probe::bump", "fx.fail", "fx.wrong", "probe::twice", "probe::pick"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(2)
        .block(7)
        .block(8)
        .block(10)
        .block(11)
        .block(12)
        .block(13)
        .block(14)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
                match f.sequence_first(&[Some(BlockId(1)), Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(4)), Some(BlockId(5)), Some(BlockId(6)), Some(BlockId(7)), Some(BlockId(8))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 7.
                // node 3: get "p.int"
                f.charge()?;
                let r2: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(3, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 6: call "probe::ratio", directly
                f.charge()?;
                let a0 = 9;
                let a1 = r2;
                f.direct_call();
                let r5: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(6, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 7: set "p.float"
                f.charge()?;
                f.host_set(0, Value::Float(r5)).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                // Block 2, from node 8.
                // node 4: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(4, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 8: call "probe::tag", directly
                f.charge()?;
                let a0 = r3;
                let a1 = true;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
                let r6: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 10.
                // node 3: get "p.int"
                f.charge()?;
                let r2: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(3, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 9: call "probe::scaled", directly
                f.charge()?;
                let a0 = r2;
                let a1 = 1.5;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r7: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 10: set "p.float"
                f.charge()?;
                f.host_set(0, Value::Float(r7)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 11.
                // node 3: get "p.int"
                f.charge()?;
                let r2: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(3, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 11: call "probe::bump", directly
                f.charge()?;
                let a0 = r2;
                let a1 = r2;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "tag", e)))?;
                let r8: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 12.
                // node 3: get "p.int"
                f.charge()?;
                let r2: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(3, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 12: call "fx.fail"
                f.charge()?;
                let r9: i64 = rt::int_of(&f.host_call_value(7, &[Value::Int(r2)], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 13.
                // node 5: get "p.float"
                f.charge()?;
                let r4: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 13: call "fx.wrong"
                f.charge()?;
                let r10: f64 = rt::float_of(&f.host_call_value(8, &[Value::Float(r4)], PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 14.
                // node 14: call "probe::twice"
                f.charge()?;
                let r11: i64 = rt::int_of(&f.host_call_value(9, &[], PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 16.
                // node 4: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(4, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 15: call "probe::pick", directly
                f.charge()?;
                let a0 = r3;
                let a1 = r3;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::pick", "b", e)))?;
                let r12: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                // node 16: set "p.entity"
                f.charge()?;
                f.host_set(4, Value::Entity(r12)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
