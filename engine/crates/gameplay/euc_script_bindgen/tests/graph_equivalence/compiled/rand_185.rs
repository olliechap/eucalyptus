//! Graph `rand_185` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8804f46e0a9acaf4`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_185`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_185", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8804f46e0a9acaf4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-1.0, -1.0, 0.5, 2.0)))
        .variable("v2", PinType::Int, Value::Int(0))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::new(0.5, 0.125, 1.0)))
        .delay(7)
        .gate(30, true)
        .host_items(&["fx.note", "p.entity", "probe::place", "p.transform", "p.vec2", "p.vec4", "p.vec3", "fx.wrong", "p.quat", "p.int", "probe::weigh", "probe::tag", "p.float"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(2)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(6)), &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .delay_block(7, 0, Some(BlockId(1)))
        .block(8)
        .block(9)
        .block(22)
        .block(25)
        .block(28)
        .block(30)
        .block(30)
        .block(30)
        .block(30)
        .block(31)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(1)
            }
            1 => {
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                f.charge()?;
                let f1_i = f.int(Reg(1));
                match f.delay(0, f1_i, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(3)), Some(BlockId(5))]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                // node 10: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 14: get "p.transform"
                f.charge()?;
                let r7: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(7), Value::Transform(r7));
                }
                // node 15: get "p.vec2"
                f.charge()?;
                let r8: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec2(r8));
                }
                // node 16: get "p.vec4"
                f.charge()?;
                let r9: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 17: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 13: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r7;
                let a1 = r8;
                let a2 = r9;
                let a3 = r10;
                f.direct_call();
                let r6: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(6), Value::Transform(r6));
                }
                // node 18: get "p.vec2"
                f.charge()?;
                let r12: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(12), Value::Vec2(r12));
                }
                // node 20: get "p.vec3"
                f.charge()?;
                let r16: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: BreakVec3
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(r16.x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r16.y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r16.z);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 12: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r6;
                let a1 = r12;
                let a2 = Vec4::ZERO;
                let a3 = r14;
                f.direct_call();
                let r5: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(5), Value::Transform(r5));
                }
                if !ALL { f.charge_n(3)?; }
                // node 21: variable "v3"
                if ALL { f.charge()?; }
                let r17: Vec3 = f.var_as(3, rt::vec3_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 11: TransformPoint
                if ALL { f.charge()?; }
                let r4: Vec3 = r5.transform_point(r17);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 9: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(0, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 22.
                // node 24: get "p.quat"
                if ALL { f.charge()?; }
                let r23: Quat = rt::quat_of(&f.host_value(8, PinType::Quat).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                if !ALL { f.charge_n(2)?; }
                // node 23: Break Quat
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r23.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r23.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(r23.z);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r23.w);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 22: call "fx.wrong"
                if ALL { f.charge()?; }
                let r18: f64 = rt::float_of(&f.host_call_value(7, &[Value::Float(r22)], PinType::Float).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 25.
                // node 24: get "p.quat"
                f.charge()?;
                let r23: Quat = rt::quat_of(&f.host_value(8, PinType::Quat).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                if !ALL { f.charge_n(2)?; }
                // node 23: Break Quat
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r23.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r23.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(r23.z);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r23.w);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 27: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r22;
                let f1_i = f.int(Reg(1));
                let a1 = f1_i;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(27, rt::arg_failed("probe::weigh", "y", e)))?;
                let r25: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                if !ALL { f.charge_n(2)?; }
                // node 26: FloatRound
                if ALL { f.charge()?; }
                let r24: i64 = rt::round_to_int(r25);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 25: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(9, Value::Int(r24)).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                BlockId(0)
            }
            6 => {
                // Block 6, from node 28.
                // node 29: get "p.entity"
                f.charge()?;
                let r26: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(26), Value::Entity(r26));
                }
                // node 28: call "fx.note"
                f.charge()?;
                f.host_call(0, &[Value::Entity(r26), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(28, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6)), (1, BlockId(10))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 10, from node 30.
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Toggle, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 30.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 30.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 30.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                if !ALL { f.charge_n(2)?; }
                // Block 11, from node 31.
                // node 33: time
                if ALL { f.charge()?; }
                let r29: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                let r30: i64 = f.tick();
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 34: get "p.float"
                if ALL { f.charge()?; }
                let r31: f64 = rt::float_of(&f.host_value(12, PinType::Float).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                if !ALL { f.charge_n(2)?; }
                // node 32: Le
                if ALL { f.charge()?; }
                let r28: bool = r29 <= r31;
                if ALL {
                    f.set(Reg(28), Value::Bool(r28));
                }
                // node 31: call "probe::tag", directly
                if ALL { f.charge()?; }
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r28;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(31, rt::arg_failed("probe::tag", "e", e)))?;
                let r27: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(27), Value::Entity(r27));
                }
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
