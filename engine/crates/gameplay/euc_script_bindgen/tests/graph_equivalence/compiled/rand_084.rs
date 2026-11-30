//! Graph `rand_084` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x9f8a60074ec47085`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_084`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_084", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x9f8a60074ec47085;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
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
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.5, 10.0, 10.0, 0.5)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, -3.25, 10.0)))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(2.0, 10.0)))
        .gate(15, true)
        .do_once(31, false)
        .host_items(&["p.vec3", "p.int", "p.vec2", "p.transform", "probe::pick", "p.entity", "fx.fail", "p.quat", "probe::tag", "p.bool", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(13)), &[Reg(2)])
        .block(4)
        .block(6)
        .block(15)
        .block(15)
        .block(15)
        .block(15)
        .block(16)
        .block(17)
        .block(19)
        .block(21)
        .block(26)
        .block(31)
        .block(31)
        .block(32)
        .block(39)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 5: get "p.vec3"
                f.charge()?;
                let r3: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                // node 4: set "p.vec3"
                f.charge()?;
                f.host_set(0, Value::Vec3(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 10: time
                if ALL { f.charge()?; }
                let r7: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: i64 = f.tick();
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 9: IntMin
                if ALL { f.charge()?; }
                let r6: i64 = i64::min(r8, r10);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 8: IntMul
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_mul(r6, r10);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 14: get "p.vec3"
                if ALL { f.charge()?; }
                let r13: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                if !ALL { f.charge_n(4)?; }
                // node 13: Vec3Dot
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(Vec3::ZERO.dot(r13));
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 12: FloatRound
                if ALL { f.charge()?; }
                let r11: i64 = rt::round_to_int(r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 7: IntDiv
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_div(r5, r11);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Int(r4)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 15.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 15.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 15.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 15.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 16.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(7)), None, Some(BlockId(9))]) { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 17.
                // node 18: get "p.vec2"
                f.charge()?;
                let r15: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                // node 17: set variable "v2"
                f.charge()?;
                f.store_var(2, Value::Vec2(r15)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(4, &[(1, BlockId(7))])?; }
                // node 17: Copy
                if ALL { f.charge()?; }
                let r14: Vec2 = r15;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 19.
                // node 20: TransformInverse
                if ALL { f.charge()?; }
                let r16: Transform = Transform::IDENTITY.inverse();
                if ALL {
                    f.set(Reg(16), Value::Transform(r16));
                }
                // node 19: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Transform(r16)).map_err(|e| rt::at_node(19, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            9 => {
                // Block 9, from node 21.
                // node 25: get "p.entity"
                f.charge()?;
                let r20: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(20), Value::Entity(r20));
                }
                // node 24: call "probe::pick", directly
                f.charge()?;
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r20;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
                let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                if !ALL { f.charge_end(3, BlockId(9))?; }
                // node 23: EntityValid
                if ALL { f.charge()?; }
                let r18: bool = matches!(Value::Entity(r19), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 22: BoolNot
                if ALL { f.charge()?; }
                let r17: bool = !r18;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                if r17 { BlockId(10) } else { BlockId(12) }
            }
            10 => {
                // Block 10, from node 26.
                // node 30: get "p.quat"
                f.charge()?;
                let r28: Quat = rt::quat_of(&f.host_value(7, PinType::Quat).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(28), Value::Quat(r28));
                }
                if !ALL { f.charge_n(4)?; }
                // node 29: Break Quat
                if ALL { f.charge()?; }
                let r24: f64 = f64::from(r28.x);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(r28.y);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: f64 = f64::from(r28.z);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = f64::from(r28.w);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 28: FloatFloor
                if ALL { f.charge()?; }
                let r23: i64 = rt::floor_to_int(r26);
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 27: IntMax
                if ALL { f.charge()?; }
                let r22: i64 = i64::max(r23, r23);
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 26: call "fx.fail"
                if ALL { f.charge()?; }
                let r21: i64 = rt::int_of(&f.host_call_value(6, &[Value::Int(r22)], PinType::Int).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            11 => {
                // Block 11, from node 31.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.do_once(1, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 31.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(1, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 32.
                // node 34: get "p.entity"
                f.charge()?;
                let r31: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(31), Value::Entity(r31));
                }
                // node 37: get "p.entity"
                f.charge()?;
                let r34: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(34), Value::Entity(r34));
                }
                // node 38: get "p.entity"
                f.charge()?;
                let r35: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(35), Value::Entity(r35));
                }
                // node 36: call "probe::pick", directly
                f.charge()?;
                let a0 = r34;
                let a1 = r35;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(36, rt::arg_failed("probe::pick", "b", e)))?;
                let r33: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(33), Value::Entity(r33));
                }
                // node 35: call "probe::pick", directly
                f.charge()?;
                let a0 = r33;
                let a1 = r35;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(35, rt::arg_failed("probe::pick", "b", e)))?;
                let r32: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(32), Value::Entity(r32));
                }
                // node 33: call "probe::pick", directly
                f.charge()?;
                let a0 = r31;
                let a1 = r32;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(33, rt::arg_failed("probe::pick", "b", e)))?;
                let r30: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(30), Value::Entity(r30));
                }
                // node 25: get "p.entity"
                f.charge()?;
                let r20: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(20), Value::Entity(r20));
                }
                // node 24: call "probe::pick", directly
                f.charge()?;
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r20;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
                let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                if !ALL { f.charge_n(3)?; }
                // node 23: EntityValid
                if ALL { f.charge()?; }
                let r18: bool = matches!(Value::Entity(r19), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 22: BoolNot
                if ALL { f.charge()?; }
                let r17: bool = !r18;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                // node 32: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r30;
                let a1 = r17;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(32, rt::arg_failed("probe::tag", "e", e)))?;
                let r29: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(29), Value::Entity(r29));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(13))])?; }
                f.end_block(BlockId(13));
                if ALL { f.charge()?; }
                // Block 14, from node 39.
                // node 42: get "p.float"
                if ALL { f.charge()?; }
                let r38: f64 = rt::float_of(&f.host_value(10, PinType::Float).map_err(|e| rt::at_node(42, e))?);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 43: get "p.float"
                f.charge()?;
                let r39: f64 = rt::float_of(&f.host_value(10, PinType::Float).map_err(|e| rt::at_node(43, e))?);
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                if !ALL { f.charge_n(2)?; }
                // node 41: Ne
                if ALL { f.charge()?; }
                let r37: bool = r38 != r39;
                if ALL {
                    f.set(Reg(37), Value::Bool(r37));
                }
                // node 44: get "p.bool"
                if ALL { f.charge()?; }
                let r40: bool = rt::bool_of(&f.host_value(9, PinType::Bool).map_err(|e| rt::at_node(44, e))?);
                if ALL {
                    f.set(Reg(40), Value::Bool(r40));
                }
                if !ALL { f.charge_n(2)?; }
                // node 40: BoolAnd
                if ALL { f.charge()?; }
                let r36: bool = r37 && r40;
                if ALL {
                    f.set(Reg(36), Value::Bool(r36));
                }
                // node 39: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(9, Value::Bool(r36)).map_err(|e| rt::at_node(39, e))?;
                f.end_block(BlockId(14));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
