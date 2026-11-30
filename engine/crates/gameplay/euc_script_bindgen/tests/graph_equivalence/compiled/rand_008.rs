//! Graph `rand_008` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x51cc33fbc72afb70`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_008`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_008", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x51cc33fbc72afb70;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(true),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(-0.0),
            Value::Float(-0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 2.0, 0.125)))
        .variable("v1", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v2", PinType::Int, Value::Int(i64::MIN))
        .variable("v3", PinType::Float, Value::Float(0.1))
        .delay(24)
        .host_items(&["p.bool", "probe::pick", "p.entity", "probe::tag", "probe::bump"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(13)
        .block(19)
        .delay_block(24, 0, None)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 10: call "probe::pick", directly
                f.charge()?;
                let f3_e = f.entity(Reg(3));
                let a0 = f3_e;
                let a1 = f3_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
                let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                // node 12: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 11: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: EntityEq
                if ALL { f.charge()?; }
                let r5: bool = Value::Entity(r6) == Value::Entity(r7);
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 8: BoolXor
                if ALL { f.charge()?; }
                let r4: bool = true ^ r5;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                // node 7: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Bool(r4)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 13.
                // node 15: get "p.entity"
                if ALL { f.charge()?; }
                let r11: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(11), Value::Entity(r11));
                }
                // node 12: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 11: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 14: call "probe::pick", directly
                f.charge()?;
                let a0 = r11;
                let a1 = r7;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
                let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 18: get "p.entity"
                f.charge()?;
                let r14: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                // node 17: call "probe::pick", directly
                f.charge()?;
                let a0 = r10;
                let a1 = r14;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(17, rt::arg_failed("probe::pick", "b", e)))?;
                let r13: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(13), Value::Entity(r13));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: EntityValid
                if ALL { f.charge()?; }
                let r12: bool = matches!(Value::Entity(r13), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 13: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r10;
                let a1 = r12;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::tag", "e", e)))?;
                let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                if !ALL { f.charge_over(7, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 19.
                // node 22: FloatMul
                if ALL { f.charge()?; }
                let r18: f64 = rt::float_mul(-0.0, -0.0);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 21: FloatFloor
                if ALL { f.charge()?; }
                let r17: i64 = rt::floor_to_int(r18);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 23: Int to Float
                if ALL { f.charge()?; }
                let r27: f64 = rt::widen(r17);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 23: FloatFloor
                if ALL { f.charge()?; }
                let r19: i64 = rt::floor_to_int(r27);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 20: IntDiv
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_div(r17, r19);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 19: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = 0;
                let a1 = r16;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::bump", "tag", e)))?;
                let r15: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // Block 3, from node 24.
                // node 25: variable "v2"
                if ALL { f.charge()?; }
                let r20: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(25, e))?;
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r20, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
