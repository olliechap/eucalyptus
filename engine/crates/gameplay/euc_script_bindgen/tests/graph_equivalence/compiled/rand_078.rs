//! Graph `rand_078` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5f37f9287fc27c18`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_078`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_078", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5f37f9287fc27c18;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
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
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::new(2.0, 0.0, -3.25, 2.0)),
            Value::Vec4(Vec4::new(2.0, 0.0, -3.25, 2.0)),
            Value::Vec3(Vec3::new(2.0, 0.125, 10.0)),
            Value::Int(0),
            Value::Vec3(Vec3::new(2.0, 0.125, 10.0)),
        ])
        .variable("v0", PinType::Float, Value::Float(7.0))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .gate(21, true)
        .host_items(&["p.bool", "p.float", "p.entity", "probe::pick", "fx.mix", "probe::id", "p.vec3", "p.vec2", "probe::ratio", "fx.pick"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(6)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(15)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .block(22)
        .block(25)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 10: get "p.float"
                f.charge()?;
                let r6: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                if !ALL { f.charge_n(8)?; }
                // node 11: variable "v0"
                if ALL { f.charge()?; }
                let r7: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 12: variable "v0"
                if ALL { f.charge()?; }
                let r8: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 13: variable "v0"
                if ALL { f.charge()?; }
                let r9: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(13, e))?;
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 9: Make Vec4
                if ALL { f.charge()?; }
                let r5: Vec4 = Vec4::new(r6 as f32, r7 as f32, r8 as f32, r9 as f32);
                if ALL {
                    f.set(Reg(5), Value::Vec4(r5));
                }
                // node 8: Vec4Dot
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(Vec4::ZERO.dot(r5));
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 14: Break Vec4
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).w);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 7: Ge
                if ALL { f.charge()?; }
                let r3: bool = r4 >= r13;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                // node 6: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Bool(r3)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 15.
                // node 19: get "p.entity"
                if ALL { f.charge()?; }
                let r17: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(17), Value::Entity(r17));
                }
                // node 18: call "probe::pick", directly
                f.charge()?;
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r17;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::pick", "b", e)))?;
                let r16: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                // node 17: call "probe::pick", directly
                f.charge()?;
                let a0 = r16;
                let a1 = r17;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(17, rt::arg_failed("probe::pick", "b", e)))?;
                let r15: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(15), Value::Entity(r15));
                }
                // node 20: get "p.entity"
                f.charge()?;
                let r18: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(18), Value::Entity(r18));
                }
                // node 16: call "probe::pick", directly
                f.charge()?;
                let a0 = r15;
                let a1 = r18;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
                let r14: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                // node 15: set "p.entity"
                f.charge()?;
                f.host_set(2, Value::Entity(r14)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 21.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 21.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 21.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 21.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_end(4, BlockId(6))?; }
                // Block 6, from node 22.
                // node 14: Break Vec4
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(Vec4::new(2.0, 0.0, -3.25, 2.0).w);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 24: BreakVec3
                if ALL { f.charge()?; }
                let r20: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).x);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).y);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).z);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 23: Ne
                if ALL { f.charge()?; }
                let r19: bool = r12 != r22;
                if ALL {
                    f.set(Reg(19), Value::Bool(r19));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                if r19 { return Ok(None) } else { BlockId(7) }
            }
            7 => {
                // Block 7, from node 25.
                // node 29: get "p.vec3"
                f.charge()?;
                let r29: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(29), Value::Vec3(r29));
                }
                if !ALL { f.charge_n(2)?; }
                // node 28: BreakVec3
                if ALL { f.charge()?; }
                let r26: f64 = f64::from(r29.x);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = f64::from(r29.y);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                let r28: f64 = f64::from(r29.z);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 31: get "p.vec2"
                if ALL { f.charge()?; }
                let r32: Vec2 = rt::vec2_of(&f.host_value(7, PinType::Vec2).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(32), Value::Vec2(r32));
                }
                if !ALL { f.charge_n(3)?; }
                // node 30: Break Vec2
                if ALL { f.charge()?; }
                let r30: f64 = f64::from(r32.x);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                let r31: f64 = f64::from(r32.y);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                // node 27: Ge
                if ALL { f.charge()?; }
                let r25: bool = r28 >= r30;
                if ALL {
                    f.set(Reg(25), Value::Bool(r25));
                }
                // node 26: call "probe::id", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r25;
                f.direct_call();
                let r24: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                if !ALL { f.charge_n(2)?; }
                // node 33: time
                if ALL { f.charge()?; }
                let r34: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                let r35: i64 = f.tick();
                if ALL {
                    f.set(Reg(35), Value::Int(r35));
                }
                // node 32: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = 0;
                let a1 = r35;
                f.direct_call();
                let r33: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(32, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 25: call "fx.mix"
                f.charge()?;
                let r23: f64 = rt::float_of(&f.host_call_value(4, &[Value::Int(r24), Value::Float(r33)], PinType::Float).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 34.
                // node 37: get "p.float"
                if ALL { f.charge()?; }
                let r38: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                if !ALL { f.charge_n(3)?; }
                // node 24: BreakVec3
                if ALL { f.charge()?; }
                let r20: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).x);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).y);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(Vec3::new(2.0, 0.125, 10.0).z);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 36: Gt
                if ALL { f.charge()?; }
                let r37: bool = r38 > r22;
                if ALL {
                    f.set(Reg(37), Value::Bool(r37));
                }
                // node 38: get "p.vec3"
                if ALL { f.charge()?; }
                let r39: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(39), Value::Vec3(r39));
                }
                // node 39: get "p.vec3"
                f.charge()?;
                let r40: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(39, e))?);
                if ALL {
                    f.set(Reg(40), Value::Vec3(r40));
                }
                // node 35: call "fx.pick"
                f.charge()?;
                let r36: Vec3 = rt::vec3_of(&f.host_call_value(9, &[Value::Bool(r37), Value::Vec3(r39), Value::Vec3(r40)], PinType::Vec3).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(36), Value::Vec3(r36));
                }
                // node 34: set "p.vec3"
                f.charge()?;
                f.host_set(6, Value::Vec3(r36)).map_err(|e| rt::at_node(34, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
