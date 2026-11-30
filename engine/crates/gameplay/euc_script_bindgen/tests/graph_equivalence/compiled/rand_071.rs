//! Graph `rand_071` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x476248991360febd`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_071`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_071", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x476248991360febd;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }),
            Value::Float(0.0),
            Value::Float(-3.75),
            Value::Int(-1),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Float, Value::Float(0.001))
        .variable("v3", PinType::Entity, Value::Entity(None))
        .delay(4)
        .gate(20, false)
        .do_once(21, false)
        .delay(30)
        .host_items(&["p.quat", "p.entity", "p.vec3", "probe::turn", "p.float", "p.transform", "p.int"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(10)), &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(8)
        .block(10)
        .block(11)
        .block(12)
        .block(19)
        .block(20)
        .block(20)
        .block(20)
        .block(20)
        .block(21)
        .block(21)
        .block(22)
        .delay_block(30, 3, None)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 7: get "p.quat"
                f.charge()?;
                let r5: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(5), Value::Quat(r5));
                }
                if !ALL { f.charge_end(3, BlockId(0))?; }
                // node 6: Break Quat
                if ALL { f.charge()?; }
                let r1: f64 = f64::from(r5.x);
                if ALL {
                    f.set(Reg(1), Value::Float(r1));
                }
                let r2: f64 = f64::from(r5.y);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                let r3: f64 = f64::from(r5.z);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: f64 = f64::from(r5.w);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 5: FloatRound
                if ALL { f.charge()?; }
                let r0: i64 = rt::round_to_int(r1);
                if ALL {
                    f.set(Reg(0), Value::Int(r0));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r0, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 8.
                // node 9: get "p.entity"
                f.charge()?;
                let r7: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 8: set variable "v3"
                f.charge()?;
                f.store_var(3, Value::Entity(r7)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(1))])?; }
                // node 8: Copy
                if ALL { f.charge()?; }
                let r6: Option<Entity> = r7;
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 10: set "p.entity"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Entity(r6)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 11.
                // node 11: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 12.
                // node 16: variable "v0"
                if ALL { f.charge()?; }
                let r14: Quat = f.var_as(0, rt::quat_of).map_err(|e| rt::at_node(16, e))?;
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                // node 15: Break Quat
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
                // node 18: get "p.vec3"
                if ALL { f.charge()?; }
                let r18: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                if !ALL { f.charge_n(3)?; }
                // node 17: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r18, r13 as f32);
                let r15: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                let r16: f64 = wind.1;
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = wind.2;
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 14: MakeVec3
                if ALL { f.charge()?; }
                let r9: Vec3 = Vec3::new(r10 as f32, 0.0, r16 as f32);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 13: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 };
                let a1 = r9;
                f.direct_call();
                let r8: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 12: set "p.vec3"
                f.charge()?;
                f.host_set(2, Value::Vec3(r8)).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 19.
                // node 19: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Float(-3.75)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(7))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 7, from node 20.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 20.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 20.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 20.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 21.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.do_once(2, false, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 21.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.do_once(2, true, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 22.
                // node 25: get "p.transform"
                f.charge()?;
                let r23: Transform = rt::transform_of(&f.host_value(5, PinType::Transform).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(23), Value::Transform(r23));
                }
                if !ALL { f.charge_n(2)?; }
                // node 24: Break Transform
                if ALL { f.charge()?; }
                let r20: Vec3 = r23.translation;
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                let r21: Quat = r23.rotation;
                if ALL {
                    f.set(Reg(21), Value::Quat(r21));
                }
                let r22: Vec3 = r23.scale;
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                // node 28: get "p.vec3"
                if ALL { f.charge()?; }
                let r29: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(29), Value::Vec3(r29));
                }
                if !ALL { f.charge_n(5)?; }
                // node 29: time
                if ALL { f.charge()?; }
                let r30: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                let r31: i64 = f.tick();
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 27: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r28: Quat = rt::quat_from_axis_angle(r29, r30 as f32);
                if ALL {
                    f.set(Reg(28), Value::Quat(r28));
                }
                // node 26: Break Quat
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
                // node 23: Vec3Scale
                if ALL { f.charge()?; }
                let r19: Vec3 = r20 * r24 as f32;
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                // node 22: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec3(r19)).map_err(|e| rt::at_node(22, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(12))])?; }
                f.end_block(BlockId(12));
                if ALL { f.charge()?; }
                // Block 13, from node 30.
                // node 34: time
                if ALL { f.charge()?; }
                let r35: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                let r36: i64 = f.tick();
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                // node 35: get "p.int"
                if ALL { f.charge()?; }
                let r37: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(37), Value::Int(r37));
                }
                if !ALL { f.charge_end(4, BlockId(13))?; }
                // node 33: IntAdd
                if ALL { f.charge()?; }
                let r34: i64 = i64::wrapping_add(r36, r37);
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                // node 32: IntMax
                if ALL { f.charge()?; }
                let r33: i64 = i64::max(r34, -1);
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                // node 31: IntMul
                if ALL { f.charge()?; }
                let r32: i64 = i64::wrapping_mul(r33, r36);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                f.end_block(BlockId(13));
                if ALL { f.charge()?; }
                match f.delay(3, r32, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
