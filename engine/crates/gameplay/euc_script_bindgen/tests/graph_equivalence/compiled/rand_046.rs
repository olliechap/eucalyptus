//! Graph `rand_046` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd38863bd5d046526`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_046`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_046", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd38863bd5d046526;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Vec3(Vec3::new(1.0, -1.0, 10.0)),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 0.5, 0.0, -1.0)))
        .variable("v1", PinType::Float, Value::Float(2.25))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .gate(22, false)
        .do_once(23, true)
        .host_items(&["p.entity", "fx.wrong", "fx.note", "probe::turn", "p.quat", "p.vec3", "probe::ratio", "p.int", "p.bool"])
        .events(&["e2", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(9)), &[])
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(19)
        .block(20)
        .block(22)
        .block(22)
        .block(22)
        .block(22)
        .block(23)
        .block(23)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                // node 7: emit "e1"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 8.
                // node 8: set "p.entity"
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                f.host_set(0, f2_v).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 9.
                // node 9: call "fx.wrong"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                let r3: f64 = rt::float_of(&f.host_call_value(1, &[f0_v], PinType::Float).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 10.
                // node 11: get "p.entity"
                if ALL { f.charge()?; }
                let r4: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 15: get "p.quat"
                f.charge()?;
                let r10: Quat = rt::quat_of(&f.host_value(4, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                // node 16: get "p.vec3"
                f.charge()?;
                let r11: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                // node 14: call "probe::turn", directly
                f.charge()?;
                let a0 = r10;
                let a1 = r11;
                f.direct_call();
                let r9: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 18: get "p.int"
                f.charge()?;
                let r13: i64 = rt::int_of(&f.host_value(7, PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 17: call "probe::ratio", directly
                f.charge()?;
                let a0 = r13;
                let a1 = r13;
                f.direct_call();
                let r12: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(17, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_n(3)?; }
                // node 13: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r9, r12 as f32);
                let r6: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                let r7: f64 = wind.1;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = wind.2;
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 12: Vec3Scale
                if ALL { f.charge()?; }
                let r5: Vec3 = Vec3::new(1.0, -1.0, 10.0) * r8 as f32;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 10: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(2, &[Value::Entity(r4), Value::Vec3(r5)], None).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 19.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 20.
                // node 21: variable "v2"
                if ALL { f.charge()?; }
                let r14: bool = f.var_as(2, rt::bool_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(14), Value::Bool(r14));
                }
                // node 20: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(8, Value::Bool(r14)).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 22.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 22.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 22.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 22.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 23.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.do_once(1, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 23.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(1, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
