//! Graph `rand_170` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1fb158a583dd7a7e`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_170`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_170", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1fb158a583dd7a7e;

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
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 0.5, 10.0)))
        .variable("v2", PinType::Int, Value::Int(i64::MIN))
        .do_once(6, true)
        .gate(40, true)
        .do_once(41, true)
        .host_items(&["p.bool", "p.int", "p.vec2", "fx.fail", "probe::poke", "fx.count", "p.vec3", "probe::tag", "p.entity", "probe::twice", "fx.mix", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(16)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(19)
        .block(20)
        .block(21)
        .block(22)
        .block(23)
        .block(27)
        .block(29)
        .block(30)
        .block(40)
        .block(40)
        .block(40)
        .block(40)
        .block(41)
        .block(41)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
                if !ALL { f.charge_n(5)?; }
                // Block 2, from node 7.
                // node 11: variable "v1"
                if ALL { f.charge()?; }
                let r9: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 10: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r41: f64 = f1_f;
                if ALL {
                    f.set(Reg(41), Value::Float(r41));
                }
                // node 10: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r8: Quat = rt::quat_from_axis_angle(r9, r41 as f32);
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                // node 9: Break Quat
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r8.x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r8.y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r8.z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r8.w);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 14: get "p.int"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_n(4)?; }
                // node 13: Int to Float
                if ALL { f.charge()?; }
                let r42: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(42), Value::Float(r42));
                }
                // node 15: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 13: FloatLerp
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_lerp(r5, r42, r13);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 17: get "p.vec2"
                if ALL { f.charge()?; }
                let r16: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(16), Value::Vec2(r16));
                }
                // node 18: get "p.vec2"
                f.charge()?;
                let r17: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 16: Vec2Dot
                if ALL { f.charge()?; }
                let r15: f64 = f64::from(r16.dot(r17));
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 12: FloatAdd
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_add(r11, r15);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 8: Le
                if ALL { f.charge()?; }
                let r3: bool = r7 <= r10;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                // node 7: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Bool(r3)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 19.
                // node 15: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 19: call "fx.fail"
                if ALL { f.charge()?; }
                let r18: i64 = rt::int_of(&f.host_call_value(3, &[Value::Int(r14)], PinType::Int).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 20.
                // node 20: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 21.
                // node 21: call "fx.count"
                if ALL { f.charge()?; }
                let r19: i64 = rt::int_of(&f.host_call_value(5, &[], PinType::Int).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 22.
                // node 11: variable "v1"
                if ALL { f.charge()?; }
                let r9: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 22: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Vec3(r9)).map_err(|e| rt::at_node(22, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 23.
                // node 24: get "p.entity"
                if ALL { f.charge()?; }
                let r21: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(21), Value::Entity(r21));
                }
                // node 26: get "p.entity"
                f.charge()?;
                let r23: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(23), Value::Entity(r23));
                }
                if !ALL { f.charge_n(2)?; }
                // node 25: EntityValid
                if ALL { f.charge()?; }
                let r22: bool = matches!(Value::Entity(r23), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(22), Value::Bool(r22));
                }
                // node 23: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r21;
                let a1 = r22;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(23, rt::arg_failed("probe::tag", "e", e)))?;
                let r20: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(20), Value::Entity(r20));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                if !ALL { f.charge_n(2)?; }
                // Block 8, from node 27.
                // node 28: variable "v2"
                if ALL { f.charge()?; }
                let r25: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(28, e))?;
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                // node 27: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Int(r25)).map_err(|e| rt::at_node(27, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(8))])?; }
                // node 27: Copy
                if ALL { f.charge()?; }
                let r24: i64 = r25;
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 29.
                // node 29: call "probe::twice"
                if ALL { f.charge()?; }
                let r26: i64 = rt::int_of(&f.host_call_value(9, &[], PinType::Int).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 30.
                // node 31: variable "v2"
                if ALL { f.charge()?; }
                let r28: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(31, e))?;
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                // node 35: get "p.vec2"
                if ALL { f.charge()?; }
                let r33: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(33), Value::Vec2(r33));
                }
                if !ALL { f.charge_n(3)?; }
                // node 36: time
                if ALL { f.charge()?; }
                let r34: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                let r35: i64 = f.tick();
                if ALL {
                    f.set(Reg(35), Value::Int(r35));
                }
                // node 34: Vec2Scale
                if ALL { f.charge()?; }
                let r32: Vec2 = r33 * r34 as f32;
                if ALL {
                    f.set(Reg(32), Value::Vec2(r32));
                }
                // node 38: get "p.vec3"
                if ALL { f.charge()?; }
                let r39: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(39), Value::Vec3(r39));
                }
                // node 39: get "p.float"
                f.charge()?;
                let r40: f64 = rt::float_of(&f.host_value(11, PinType::Float).map_err(|e| rt::at_node(39, e))?);
                if ALL {
                    f.set(Reg(40), Value::Float(r40));
                }
                if !ALL { f.charge_n(4)?; }
                // node 37: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r39, r40 as f32);
                let r36: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(36), Value::Vec3(r36));
                }
                let r37: f64 = wind.1;
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                let r38: f64 = wind.2;
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 33: Vec2Scale
                if ALL { f.charge()?; }
                let r31: Vec2 = r32 * r38 as f32;
                if ALL {
                    f.set(Reg(31), Value::Vec2(r31));
                }
                // node 32: Break Vec2
                if ALL { f.charge()?; }
                let r29: f64 = f64::from(r31.x);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                let r30: f64 = f64::from(r31.y);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 30: call "fx.mix"
                if ALL { f.charge()?; }
                let r27: f64 = rt::float_of(&f.host_call_value(10, &[Value::Int(r28), Value::Float(r30)], PinType::Float).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(10)), (1, BlockId(11))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 40.
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 40.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 40.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 40.
                f.end_block(BlockId(14));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            15 => {
                // Block 15, from node 41.
                f.end_block(BlockId(15));
                f.charge()?;
                match f.do_once(2, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            16 => {
                // Block 16, from node 41.
                f.end_block(BlockId(16));
                f.charge()?;
                match f.do_once(2, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
