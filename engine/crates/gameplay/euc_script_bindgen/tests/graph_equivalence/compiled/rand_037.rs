//! Graph `rand_037` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5a6080e9ce40a29e`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_037`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_037", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5a6080e9ce40a29e;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v1", PinType::Float, Value::Float(7.0))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .gate(5, true)
        .host_items(&["probe::twice", "p.quat", "probe::bump", "p.entity", "p.vec2", "fx.note", "probe::pick", "probe::turn"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(10)), &[Reg(2)])
        .block(4)
        .block(5)
        .block(5)
        .block(5)
        .block(5)
        .block(6)
        .block(11)
        .block(16)
        .block(17)
        .block(18)
        .block(19)
        .block(20)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 4: call "probe::twice"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(4, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 5.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 5.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_n(7)?; }
                // Block 5, from node 6.
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r26: f64 = f1_f;
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let r27: f64 = f1_f;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 10: variable "v0"
                if ALL { f.charge()?; }
                let r9: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 9: BreakVec3
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 8: MakeVec3
                if ALL { f.charge()?; }
                let r5: Vec3 = Vec3::new(r26 as f32, r27 as f32, r6 as f32);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 7: QuatFromEuler
                if ALL { f.charge()?; }
                let r4: Quat = rt::quat_from_euler(r5);
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 6: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Quat(r4)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 11.
                // node 14: variable "v2"
                if ALL { f.charge()?; }
                let r14: Vec2 = f.var_as(2, rt::vec2_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 13: Break Vec2
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 12: FloatRound
                if ALL { f.charge()?; }
                let r11: i64 = rt::round_to_int(r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 15: IntRem
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r15: i64 = rt::int_rem(f1_i, 0);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 11: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r11;
                let a1 = r15;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "tag", e)))?;
                let r10: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_over(8, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 16.
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let r29: f64 = f1_f;
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let r30: f64 = f1_f;
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 10: variable "v0"
                if ALL { f.charge()?; }
                let r9: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 9: BreakVec3
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 8: MakeVec3
                if ALL { f.charge()?; }
                let r5: Vec3 = Vec3::new(r29 as f32, r30 as f32, r6 as f32);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 7: QuatFromEuler
                if ALL { f.charge()?; }
                let r4: Quat = rt::quat_from_euler(r5);
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 16: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Quat(r4)).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 17.
                // node 17: set "p.entity"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Entity(None)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 18.
                // node 14: variable "v2"
                if ALL { f.charge()?; }
                let r14: Vec2 = f.var_as(2, rt::vec2_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 18: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec2(r14)).map_err(|e| rt::at_node(18, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            10 => {
                // Block 10, from node 19.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(11)), None, None]) { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 20.
                // node 22: get "p.entity"
                f.charge()?;
                let r17: Option<Entity> = rt::entity_of(&f.host_value(3, PinType::Entity).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(17), Value::Entity(r17));
                }
                // node 23: get "p.entity"
                f.charge()?;
                let r18: Option<Entity> = rt::entity_of(&f.host_value(3, PinType::Entity).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(18), Value::Entity(r18));
                }
                // node 21: call "probe::pick", directly
                f.charge()?;
                let a0 = r17;
                let a1 = r18;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
                let r16: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                if !ALL { f.charge_n(13)?; }
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r32: f64 = f1_f;
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let r33: f64 = f1_f;
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 10: variable "v0"
                if ALL { f.charge()?; }
                let r9: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 9: BreakVec3
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 8: MakeVec3
                if ALL { f.charge()?; }
                let r5: Vec3 = Vec3::new(r32 as f32, r33 as f32, r6 as f32);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 7: QuatFromEuler
                if ALL { f.charge()?; }
                let r4: Quat = rt::quat_from_euler(r5);
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 26: Break Transform
                if ALL { f.charge()?; }
                let r23: Vec3 = Transform::IDENTITY.translation;
                if ALL {
                    f.set(Reg(23), Value::Vec3(r23));
                }
                let r24: Quat = Transform::IDENTITY.rotation;
                if ALL {
                    f.set(Reg(24), Value::Quat(r24));
                }
                let r25: Vec3 = Transform::IDENTITY.scale;
                if ALL {
                    f.set(Reg(25), Value::Vec3(r25));
                }
                // node 14: variable "v2"
                if ALL { f.charge()?; }
                let r14: Vec2 = f.var_as(2, rt::vec2_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 13: Break Vec2
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 12: FloatRound
                if ALL { f.charge()?; }
                let r11: i64 = rt::round_to_int(r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 25: Int to Float
                if ALL { f.charge()?; }
                let r35: f64 = rt::widen(r11);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                // node 25: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r23, r35 as f32);
                let r20: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                let r21: f64 = wind.1;
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = wind.2;
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 24: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r20;
                f.direct_call();
                let r19: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                // node 20: call "fx.note"
                f.charge()?;
                f.host_call(5, &[Value::Entity(r16), Value::Vec3(r19)], None).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
