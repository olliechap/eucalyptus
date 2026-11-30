//! Graph `rand_128` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xf990b5b1edb2a250`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_128`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_128", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xf990b5b1edb2a250;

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
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Transform(Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(-5),
            Value::Vec3(Vec3::new(-3.25, 0.0, 0.5)),
            Value::Vec3(Vec3::new(-1.0, 0.125, -1.0)),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 10.0)))
        .do_once(15, false)
        .delay(27)
        .gate(31, true)
        .do_once(32, false)
        .host_items(&["fx.note", "p.entity", "fx.pick", "p.vec3", "p.transform", "fx.fail", "probe::turn", "p.quat", "p.int", "p.vec4"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(12)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(15)
        .block(15)
        .block(16)
        .block(17)
        .block(18)
        .delay_block(27, 1, Some(BlockId(7)))
        .block(29)
        .block(31)
        .block(31)
        .block(31)
        .block(31)
        .block(32)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 7: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 11: get "p.vec3"
                f.charge()?;
                let r9: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                if !ALL { f.charge_n(7)?; }
                // node 10: BreakVec3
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
                // node 13: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 12: IntMax
                if ALL { f.charge()?; }
                let r10: i64 = i64::max(r12, 0);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let r38: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 9: Ge
                if ALL { f.charge()?; }
                let r5: bool = r8 >= r38;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 14: Break Transform
                if ALL { f.charge()?; }
                let r13: Vec3 = Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }.translation;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                let r14: Quat = Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }.rotation;
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                let r15: Vec3 = Transform { translation: Vec3::new(1.0, -3.25, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }.scale;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 8: call "fx.pick"
                if ALL { f.charge()?; }
                let r4: Vec3 = rt::vec3_of(&f.host_call_value(2, &[Value::Bool(r5), Value::Vec3(r13), Value::Vec3(Vec3::ZERO)], PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 6: call "fx.note"
                f.charge()?;
                f.host_call(0, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 15.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 15.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 16.
                // node 16: set "p.transform"
                f.charge()?;
                f.host_set(4, Value::Transform(Transform::IDENTITY)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 17.
                // node 17: call "fx.fail"
                f.charge()?;
                let r16: i64 = rt::int_of(&f.host_call_value(5, &[Value::Int(-5)], PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 18.
                // node 22: get "p.vec3"
                if ALL { f.charge()?; }
                let r22: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                // node 23: get "p.quat"
                f.charge()?;
                let r23: Quat = rt::quat_of(&f.host_value(7, PinType::Quat).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                if !ALL { f.charge_n(3)?; }
                // node 21: Make Transform
                if ALL { f.charge()?; }
                let r21: Transform = Transform { translation: r22, rotation: r23, scale: Vec3::new(-3.25, 0.0, 0.5) };
                if ALL {
                    f.set(Reg(21), Value::Transform(r21));
                }
                // node 20: Break Transform
                if ALL { f.charge()?; }
                let r18: Vec3 = r21.translation;
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                let r19: Quat = r21.rotation;
                if ALL {
                    f.set(Reg(19), Value::Quat(r19));
                }
                let r20: Vec3 = r21.scale;
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                // node 26: get "p.transform"
                if ALL { f.charge()?; }
                let r26: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(26), Value::Transform(r26));
                }
                if !ALL { f.charge_n(3)?; }
                // node 25: TransformInverse
                if ALL { f.charge()?; }
                let r25: Transform = r26.inverse();
                if ALL {
                    f.set(Reg(25), Value::Transform(r25));
                }
                // node 24: TransformPoint
                if ALL { f.charge()?; }
                let r24: Vec3 = r25.transform_point(Vec3::new(-1.0, 0.125, -1.0));
                if ALL {
                    f.set(Reg(24), Value::Vec3(r24));
                }
                // node 19: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r19;
                let a1 = r24;
                f.direct_call();
                let r17: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 18: set "p.vec3"
                f.charge()?;
                f.host_set(3, Value::Vec3(r17)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 27.
                // node 28: get "p.int"
                if ALL { f.charge()?; }
                let r27: i64 = rt::int_of(&f.host_value(8, PinType::Int).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                match f.delay(1, r27, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 29.
                // node 30: get "p.vec4"
                f.charge()?;
                let r28: Vec4 = rt::vec4_of(&f.host_value(9, PinType::Vec4).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(28), Value::Vec4(r28));
                }
                // node 29: set "p.vec4"
                f.charge()?;
                f.host_set(9, Value::Vec4(r28)).map_err(|e| rt::at_node(29, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7)), (1, BlockId(10))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 10, from node 31.
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.gate(2, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 31.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(2, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 31.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(2, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 31.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(2, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 32.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(3, false, Some(BlockId(14)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 32.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.do_once(3, true, Some(BlockId(14)))? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 33.
                // node 37: get "p.vec4"
                f.charge()?;
                let r35: Vec4 = rt::vec4_of(&f.host_value(9, PinType::Vec4).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(35), Value::Vec4(r35));
                }
                // node 38: get "p.vec4"
                f.charge()?;
                let r36: Vec4 = rt::vec4_of(&f.host_value(9, PinType::Vec4).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(36), Value::Vec4(r36));
                }
                if !ALL { f.charge_end(4, BlockId(14))?; }
                // node 36: Vec4Sub
                if ALL { f.charge()?; }
                let r34: Vec4 = r35 - r36;
                if ALL {
                    f.set(Reg(34), Value::Vec4(r34));
                }
                // node 35: Break Vec4
                if ALL { f.charge()?; }
                let r30: f64 = f64::from(r34.x);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                let r31: f64 = f64::from(r34.y);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                let r32: f64 = f64::from(r34.z);
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                let r33: f64 = f64::from(r34.w);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 34: Le
                if ALL { f.charge()?; }
                let r29: bool = r33 <= r32;
                if ALL {
                    f.set(Reg(29), Value::Bool(r29));
                }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                if r29 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
