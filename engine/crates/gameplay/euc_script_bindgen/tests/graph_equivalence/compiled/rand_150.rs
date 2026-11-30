//! Graph `rand_150` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5ce9412ee917d908`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_150`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_150", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5ce9412ee917d908;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(-3.75),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 1.0, 2.0, 0.5)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(0.5, -3.25, 0.125)))
        .do_once(6, true)
        .host_items(&["probe::tag", "probe::pick", "p.entity", "p.float"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(8)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                // node 7: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 8.
                // node 12: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 11: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let f2_e = f.entity(Reg(2));
                let a1 = f2_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 10: call "probe::pick", directly
                f.charge()?;
                let a0 = r7;
                let a1 = r8;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
                let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                // node 13: get "p.entity"
                f.charge()?;
                let r9: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 9: call "probe::pick", directly
                f.charge()?;
                let a0 = r6;
                let a1 = r9;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
                let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r15: f64 = f1_f;
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 15: Le
                if ALL { f.charge()?; }
                let r11: bool = r15 <= -3.75;
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                // node 14: BoolAnd
                if ALL { f.charge()?; }
                let r10: bool = r11 && r11;
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                // node 8: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r10;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
                let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                if !ALL { f.charge_over(4, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 16.
                // node 18: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 17: FloatMax
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_max(r13, 0.0);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 16: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Float(r12)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
