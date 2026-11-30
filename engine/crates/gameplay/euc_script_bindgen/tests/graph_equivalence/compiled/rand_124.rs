//! Graph `rand_124` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x06a7fde861693847`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_124`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_124", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x06a7fde861693847;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(i64::MIN),
            Value::Float(0.0),
            Value::Int(i64::MIN),
            Value::Entity(None),
            Value::Vec2(Vec2::new(2.0, 0.125)),
            Value::Vec2(Vec2::new(10.0, 2.0)),
            Value::Float(2.25),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .variable("v1", PinType::Int, Value::Int(65536))
        .gate(19, true)
        .gate(33, false)
        .host_items(&["probe::bump", "p.int", "fx.mix", "probe::weigh", "p.float", "probe::tag", "p.transform", "p.vec2", "fx.count"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .block(3)
        .block(7)
        .block(10)
        .block(19)
        .block(19)
        .block(19)
        .block(19)
        .block(20)
        .block(25)
        .block(29)
        .block(32)
        .block(33)
        .block(33)
        .block(33)
        .block(33)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(4)?; }
                // Block 0, from node 3.
                // node 6: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r5: i64 = i64::wrapping_mul(f1_i, f1_i);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 5: IntMax
                if ALL { f.charge()?; }
                let r4: i64 = i64::max(f1_i, r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 4: IntDiv
                if ALL { f.charge()?; }
                let r3: i64 = rt::int_div(r4, i64::MIN);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 3: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = 0;
                let a1 = r3;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(3, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(3, rt::arg_failed("probe::bump", "tag", e)))?;
                let r2: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                if !ALL { f.charge_over(5, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r41: f64 = f1_f;
                if ALL {
                    f.set(Reg(41), Value::Float(r41));
                }
                // node 9: FloatRound
                if ALL { f.charge()?; }
                let r7: i64 = rt::round_to_int(r41);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 8: IntMin
                if ALL { f.charge()?; }
                let r6: i64 = i64::min(r7, r2);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 7: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Int(r6)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 6: IntMul
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_mul(f1_i, f1_i);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 5: IntMax
                if ALL { f.charge()?; }
                let r4: i64 = i64::max(f1_i, r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 4: IntDiv
                if ALL { f.charge()?; }
                let r3: i64 = rt::int_div(r4, i64::MIN);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 14: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 15: get "p.float"
                if ALL { f.charge()?; }
                let r17: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                if !ALL { f.charge_n(6)?; }
                // node 16: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 17: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 13: Make Quat
                if ALL { f.charge()?; }
                let r14: Quat = rt::quat_make(r15 as f32, r17 as f32, r18 as f32, r20 as f32);
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r14.z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.w);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 18: variable "v1"
                if ALL { f.charge()?; }
                let r22: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(18, e))?;
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 11: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r22;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
                let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 10: call "fx.mix"
                f.charge()?;
                let r8: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r3), Value::Float(r9)], PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 19.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 19.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 19.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 19.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 20.
                // node 15: get "p.float"
                f.charge()?;
                let r17: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 24: get "p.transform"
                f.charge()?;
                let r31: Transform = rt::transform_of(&f.host_value(6, PinType::Transform).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(31), Value::Transform(r31));
                }
                if !ALL { f.charge_n(8)?; }
                // node 23: Break Transform
                if ALL { f.charge()?; }
                let r28: Vec3 = r31.translation;
                if ALL {
                    f.set(Reg(28), Value::Vec3(r28));
                }
                let r29: Quat = r31.rotation;
                if ALL {
                    f.set(Reg(29), Value::Quat(r29));
                }
                let r30: Vec3 = r31.scale;
                if ALL {
                    f.set(Reg(30), Value::Vec3(r30));
                }
                // node 14: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 16: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 17: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 13: Make Quat
                if ALL { f.charge()?; }
                let r14: Quat = rt::quat_make(r15 as f32, r17 as f32, r18 as f32, r20 as f32);
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r14.z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.w);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 18: variable "v1"
                if ALL { f.charge()?; }
                let r22: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(18, e))?;
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 11: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r22;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
                let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r28, r9 as f32);
                let r25: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(25), Value::Vec3(r25));
                }
                let r26: f64 = wind.1;
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = wind.2;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 21: Gt
                if ALL { f.charge()?; }
                let r24: bool = r17 > r26;
                if ALL {
                    f.set(Reg(24), Value::Bool(r24));
                }
                // node 20: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = None;
                let a1 = r24;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(20, rt::arg_failed("probe::tag", "e", e)))?;
                let r23: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(23), Value::Entity(r23));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 25.
                // node 28: get "p.vec2"
                if ALL { f.charge()?; }
                let r34: Vec2 = rt::vec2_of(&f.host_value(7, PinType::Vec2).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(34), Value::Vec2(r34));
                }
                if !ALL { f.charge_n(3)?; }
                // node 27: Vec2Sub
                if ALL { f.charge()?; }
                let r33: Vec2 = r34 - Vec2::new(2.0, 0.125);
                if ALL {
                    f.set(Reg(33), Value::Vec2(r33));
                }
                // node 26: Vec2Sub
                if ALL { f.charge()?; }
                let r32: Vec2 = r33 - Vec2::new(10.0, 2.0);
                if ALL {
                    f.set(Reg(32), Value::Vec2(r32));
                }
                // node 25: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(7, Value::Vec2(r32)).map_err(|e| rt::at_node(25, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 29.
                // node 30: get "p.int"
                if ALL { f.charge()?; }
                let r36: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                if !ALL { f.charge_n(2)?; }
                // node 31: FloatFloor
                if ALL { f.charge()?; }
                let r37: i64 = rt::floor_to_int(2.25);
                if ALL {
                    f.set(Reg(37), Value::Int(r37));
                }
                // node 29: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r36;
                let a1 = r37;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(29, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(29, rt::arg_failed("probe::bump", "tag", e)))?;
                let r35: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(35), Value::Int(r35));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 32.
                // node 32: call "fx.count"
                if ALL { f.charge()?; }
                let r38: i64 = rt::int_of(&f.host_call_value(8, &[], PinType::Int).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(38), Value::Int(r38));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(10)), (1, BlockId(11))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 33.
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 33.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 33.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 33.
                f.end_block(BlockId(14));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
