//! Graph `rand_006` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x854884d1b1f4a803`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_006`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_006", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x854884d1b1f4a803;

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
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 0.0, 1.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(2.0, 0.5, -1.0) }))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v3", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 1.0, 0.5), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, 1.0, 2.0) }))
        .gate(28, true)
        .host_items(&["probe::bump", "p.int", "p.float", "probe::tag", "probe::pick", "p.entity", "probe::twice", "fx.mix"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(4)), &[Reg(3)])
        .block(5)
        .block(15)
        .block(22)
        .block(27)
        .block(28)
        .block(28)
        .block(28)
        .block(28)
        .block(29)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(5)?; }
                // Block 0, from node 5.
                // node 8: IntSub
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r7: i64 = i64::wrapping_sub(f1_i, f1_i);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 7: IntSub
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_sub(f1_i, r7);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 6: IntMax
                if ALL { f.charge()?; }
                let r5: i64 = i64::max(f1_i, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: FloatFloor
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r9: i64 = rt::floor_to_int(f0_f);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_n(5)?; }
                // node 14: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 12: IntMax
                if ALL { f.charge()?; }
                let r11: i64 = i64::max(r12, r14);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 11: IntMax
                if ALL { f.charge()?; }
                let r10: i64 = i64::max(r9, r11);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 9: IntAdd
                if ALL { f.charge()?; }
                let r8: i64 = i64::wrapping_add(r9, r10);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 5: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r8;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(5, rt::arg_failed("probe::bump", "tag", e)))?;
                let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 15.
                // node 16: get "p.int"
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_n(3)?; }
                // node 19: FloatNeg
                if ALL { f.charge()?; }
                let r19: f64 = -0.0;
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 18: FloatFloor
                if ALL { f.charge()?; }
                let r18: i64 = rt::floor_to_int(r19);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 21: get "p.float"
                if ALL { f.charge()?; }
                let r21: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                if !ALL { f.charge_n(3)?; }
                // node 20: FloatRound
                if ALL { f.charge()?; }
                let r20: i64 = rt::round_to_int(r21);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 17: IntSub
                if ALL { f.charge()?; }
                let r17: i64 = i64::wrapping_sub(r18, r20);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 15: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r16;
                let a1 = r17;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(15, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::bump", "tag", e)))?;
                let r15: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                f.set(Reg(15), Value::Int(r15));
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 22.
                // node 25: get "p.entity"
                if ALL { f.charge()?; }
                let r25: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(25), Value::Entity(r25));
                }
                // node 26: get "p.entity"
                f.charge()?;
                let r26: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(26), Value::Entity(r26));
                }
                // node 24: call "probe::pick", directly
                f.charge()?;
                let a0 = r25;
                let a1 = r26;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
                let r24: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(24), Value::Entity(r24));
                }
                if !ALL { f.charge_n(2)?; }
                // node 23: EntityValid
                if ALL { f.charge()?; }
                let r23: bool = matches!(Value::Entity(r24), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(23), Value::Bool(r23));
                }
                // node 22: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = None;
                let a1 = r23;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(22, rt::arg_failed("probe::tag", "e", e)))?;
                let r22: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(22), Value::Entity(r22));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 27.
                // node 27: call "probe::twice"
                f.charge()?;
                let r27: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 28.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 28.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 28.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 28.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 29.
                // node 29: call "fx.mix"
                f.charge()?;
                let f15_v = f.get(Reg(15));
                let r28: f64 = rt::float_of(&f.host_call_value(7, &[f15_v, Value::Float(0.0)], PinType::Float).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
