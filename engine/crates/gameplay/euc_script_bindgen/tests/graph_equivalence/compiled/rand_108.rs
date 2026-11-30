//! Graph `rand_108` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x77bc98fd3ca8759d`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_108`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_108", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x77bc98fd3ca8759d;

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
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Vec3(Vec3::new(0.125, 0.5, 2.0)),
            Value::Vec2(Vec2::new(0.5, 0.125)),
            Value::Float(1234.5678),
            Value::Vec2(Vec2::new(0.5, 0.125)),
            Value::Vec2(Vec2::new(0.5, 0.125)),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }))
        .do_once(6, false)
        .gate(21, true)
        .do_once(25, false)
        .host_items(&["p.vec3", "p.transform", "p.float", "p.int", "probe::poke", "p.vec2", "fx.fail", "probe::tag"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(14)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(18)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(16)
        .block(19)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .block(22)
        .block(23)
        .block(24)
        .block(25)
        .block(25)
        .block(26)
        .block(32)
        .block(33)
        .block(35)
        .block(39)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
                // node 11: get "p.transform"
                f.charge()?;
                let r7: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(7), Value::Transform(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 10: TransformInverse
                if ALL { f.charge()?; }
                let r6: Transform = r7.inverse();
                if ALL {
                    f.set(Reg(6), Value::Transform(r6));
                }
                // node 9: TransformMul
                if ALL { f.charge()?; }
                let r5: Transform = r6.mul_transform(&r6);
                if ALL {
                    f.set(Reg(5), Value::Transform(r5));
                }
                // node 14: get "p.vec3"
                if ALL { f.charge()?; }
                let r10: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec3(r10));
                }
                // node 15: get "p.float"
                f.charge()?;
                let r11: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                if !ALL { f.charge_n(4)?; }
                // node 13: Vec3Scale
                if ALL { f.charge()?; }
                let r9: Vec3 = r10 * r11 as f32;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 12: Vec3Add
                if ALL { f.charge()?; }
                let r8: Vec3 = Vec3::new(0.125, 0.5, 2.0) + r9;
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 8: TransformPoint
                if ALL { f.charge()?; }
                let r4: Vec3 = r5.transform_point(r8);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 7: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec3(r4)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 16.
                // node 15: get "p.float"
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                if !ALL { f.charge_end(3, BlockId(3))?; }
                // node 18: Break Vec2
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(Vec2::new(0.5, 0.125).x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(Vec2::new(0.5, 0.125).y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 17: Lt
                if ALL { f.charge()?; }
                let r12: bool = r11 < r13;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                if r12 { return Ok(None) } else { return Ok(None) }
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 19.
                // node 20: IntDiv
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r15: i64 = rt::int_div(f1_i, f1_i);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 19: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Int(r15)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(8))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 8, from node 21.
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Toggle, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 21.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 21.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 21.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 22.
                // node 22: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 23.
                // node 23: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(23, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(10))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 24.
                // node 24: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Float(1234.5678)).map_err(|e| rt::at_node(24, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(11)), (1, BlockId(13))])?; }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                // Block 13, from node 25.
                f.end_block(BlockId(13));
                if ALL { f.charge()?; }
                match f.do_once(2, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 25.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(2, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 26.
                // node 29: get "p.transform"
                f.charge()?;
                let r22: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(22), Value::Transform(r22));
                }
                if !ALL { f.charge_n(2)?; }
                // node 28: Break Transform
                if ALL { f.charge()?; }
                let r19: Vec3 = r22.translation;
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                let r20: Quat = r22.rotation;
                if ALL {
                    f.set(Reg(20), Value::Quat(r20));
                }
                let r21: Vec3 = r22.scale;
                if ALL {
                    f.set(Reg(21), Value::Vec3(r21));
                }
                // node 31: get "p.vec2"
                if ALL { f.charge()?; }
                let r24: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(24), Value::Vec2(r24));
                }
                if !ALL { f.charge_n(3)?; }
                // node 30: Vec2Dot
                if ALL { f.charge()?; }
                let r23: f64 = f64::from(r24.dot(r24));
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 27: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r19, r23 as f32);
                let r16: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                let r17: f64 = wind.1;
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = wind.2;
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 26: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Float(r17)).map_err(|e| rt::at_node(26, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(14))])?; }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                // Block 15, from node 32.
                // node 18: Break Vec2
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(Vec2::new(0.5, 0.125).x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(Vec2::new(0.5, 0.125).y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 32: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Float(r14)).map_err(|e| rt::at_node(32, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(15))])?; }
                f.end_block(BlockId(15));
                if ALL { f.charge()?; }
                // Block 16, from node 33.
                // node 34: get "p.int"
                if ALL { f.charge()?; }
                let r26: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 33: call "fx.fail"
                f.charge()?;
                let r25: i64 = rt::int_of(&f.host_call_value(6, &[Value::Int(r26)], PinType::Int).map_err(|e| rt::at_node(33, e))?);
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(16))])?; }
                f.end_block(BlockId(16));
                if ALL { f.charge()?; }
                // Block 17, from node 35.
                // node 36: variable "v0"
                if ALL { f.charge()?; }
                let r28: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(36, e))?;
                if ALL {
                    f.set(Reg(28), Value::Entity(r28));
                }
                // node 15: get "p.float"
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                if !ALL { f.charge_n(5)?; }
                // node 18: Break Vec2
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(Vec2::new(0.5, 0.125).x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(Vec2::new(0.5, 0.125).y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 17: Lt
                if ALL { f.charge()?; }
                let r12: bool = r11 < r13;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 38: BoolNot
                if ALL { f.charge()?; }
                let r30: bool = !r12;
                if ALL {
                    f.set(Reg(30), Value::Bool(r30));
                }
                // node 37: BoolXor
                if ALL { f.charge()?; }
                let r29: bool = r12 ^ r30;
                if ALL {
                    f.set(Reg(29), Value::Bool(r29));
                }
                // node 35: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r28;
                let a1 = r29;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(35, rt::arg_failed("probe::tag", "e", e)))?;
                let r27: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(27), Value::Entity(r27));
                }
                f.end_block(BlockId(17));
                f.charge()?;
                return Ok(None)
            }
            18 => {
                // Block 18, from node 39.
                // node 39: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(18));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
