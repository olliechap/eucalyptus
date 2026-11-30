//! Graph `rand_064` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x85283e689451322c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_064`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_064", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x85283e689451322c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(65536),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Int, Value::Int(7))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .delay(5)
        .delay(14)
        .gate(16, false)
        .host_items(&["probe::id", "probe::pick", "p.entity", "probe::twice", "p.transform", "p.vec3", "p.int"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .delay_block(5, 0, Some(BlockId(1)))
        .block(12)
        .block(13)
        .delay_block(14, 1, Some(BlockId(6)))
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .block(18)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 5.
                // node 7: IntMax
                if ALL { f.charge()?; }
                let r5: i64 = i64::max(65536, 0);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: get "p.entity"
                if ALL { f.charge()?; }
                let r8: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 11: get "p.entity"
                f.charge()?;
                let r9: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 9: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r9;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: EntityValid
                if ALL { f.charge()?; }
                let r6: bool = matches!(Value::Entity(r7), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 6: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r6;
                f.direct_call();
                let r4: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(0));
                f.charge()?;
                match f.delay(0, r4, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 12.
                // node 12: call "probe::twice"
                f.charge()?;
                let r10: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 13.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(1)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // Block 3, from node 14.
                // node 15: FloatRound
                if ALL { f.charge()?; }
                let r11: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(1, r11, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 16.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(2, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 16.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(2, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 16.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(2, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 16.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(2, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 17.
                // node 17: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 18.
                // node 22: get "p.transform"
                if ALL { f.charge()?; }
                let r17: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(17), Value::Transform(r17));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: Break Transform
                if ALL { f.charge()?; }
                let r14: Vec3 = r17.translation;
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                let r15: Quat = r17.rotation;
                if ALL {
                    f.set(Reg(15), Value::Quat(r15));
                }
                let r16: Vec3 = r17.scale;
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                // node 23: get "p.vec3"
                if ALL { f.charge()?; }
                let r18: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                if !ALL { f.charge_n(2)?; }
                // node 20: Vec3Dot
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(r14.dot(r18));
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 24: get "p.int"
                if ALL { f.charge()?; }
                let r19: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                if !ALL { f.charge_end(3, BlockId(9))?; }
                // node 19: Int to Float
                if ALL { f.charge()?; }
                let r23: f64 = rt::widen(r19);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 19: Le
                if ALL { f.charge()?; }
                let r12: bool = r13 <= r23;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                if r12 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
