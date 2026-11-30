//! Graph `rand_096` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5aa7fd9a5f845287`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_096`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_096", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5aa7fd9a5f845287;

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
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::new(-1.0, -1.0, 0.125, 0.0)),
            Value::Int(5),
            Value::Bool(false),
            Value::Vec3(Vec3::new(2.0, -1.0, 0.5)),
            Value::Int(5),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.5, -3.25)))
        .delay(15)
        .host_items(&["p.vec4", "p.transform", "p.vec2", "p.vec3", "fx.note", "p.entity", "p.quat"])
        .events(&["e2", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(3)])
        .block(5)
        .block(6)
        .block(7)
        .block(14)
        .delay_block(15, 0, Some(BlockId(5)))
        .block(20)
        .block(21)
        .block(25)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: set "p.vec4"
                f.charge()?;
                f.host_set(0, Value::Vec4(Vec4::new(-1.0, -1.0, 0.125, 0.0))).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 6: emit "e2"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                BlockId(2)
            }
            2 => {
                // Block 2, from node 7.
                // node 11: get "p.transform"
                f.charge()?;
                let r10: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: TransformInverse
                if ALL { f.charge()?; }
                let r9: Transform = r10.inverse();
                if ALL {
                    f.set(Reg(9), Value::Transform(r9));
                }
                // node 13: get "p.transform"
                if ALL { f.charge()?; }
                let r12: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(12), Value::Transform(r12));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: TransformInverse
                if ALL { f.charge()?; }
                let r11: Transform = r12.inverse();
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                // node 9: TransformMul
                if ALL { f.charge()?; }
                let r8: Transform = r9.mul_transform(&r11);
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 8: Break Transform
                if ALL { f.charge()?; }
                let r5: Vec3 = r8.translation;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                let r6: Quat = r8.rotation;
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                let r7: Vec3 = r8.scale;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 7: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec3(r5)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 7: Copy
                if ALL { f.charge()?; }
                let r4: Vec3 = r5;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            3 => {
                // Block 3, from node 14.
                // node 14: emit "e0"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(3)), (5, BlockId(4))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 15.
                // node 19: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 18: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r15: i64 = i64::max(f1_i, r17);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 17: IntMul
                if ALL { f.charge()?; }
                let r14: i64 = i64::wrapping_mul(5, r15);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 16: IntMul
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_mul(r14, r14);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(0, r13, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 20.
                f.end_block(BlockId(5));
                f.charge()?;
                if false { BlockId(2) } else { BlockId(6) }
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 21.
                // node 19: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 24: get "p.vec3"
                if ALL { f.charge()?; }
                let r22: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                if !ALL { f.charge_n(3)?; }
                // node 23: BreakVec3
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r22.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r22.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(r22.z);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 22: Make Vec2
                if ALL { f.charge()?; }
                let r18: Vec2 = Vec2::new(r16 as f32, r21 as f32);
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                // node 21: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec2(r18)).map_err(|e| rt::at_node(21, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 25.
                // node 26: get "p.entity"
                if ALL { f.charge()?; }
                let r23: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(23), Value::Entity(r23));
                }
                if !ALL { f.charge_n(3)?; }
                // node 30: variable "v0"
                if ALL { f.charge()?; }
                let r27: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(30, e))?;
                if ALL {
                    f.set(Reg(27), Value::Vec3(r27));
                }
                // node 29: Vec3Add
                if ALL { f.charge()?; }
                let r26: Vec3 = r27 + Vec3::new(2.0, -1.0, 0.5);
                if ALL {
                    f.set(Reg(26), Value::Vec3(r26));
                }
                // node 11: get "p.transform"
                if ALL { f.charge()?; }
                let r10: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: TransformInverse
                if ALL { f.charge()?; }
                let r9: Transform = r10.inverse();
                if ALL {
                    f.set(Reg(9), Value::Transform(r9));
                }
                // node 13: get "p.transform"
                if ALL { f.charge()?; }
                let r12: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(12), Value::Transform(r12));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: TransformInverse
                if ALL { f.charge()?; }
                let r11: Transform = r12.inverse();
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                // node 9: TransformMul
                if ALL { f.charge()?; }
                let r8: Transform = r9.mul_transform(&r11);
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 8: Break Transform
                if ALL { f.charge()?; }
                let r5: Vec3 = r8.translation;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                let r6: Quat = r8.rotation;
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                let r7: Vec3 = r8.scale;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 32: get "p.transform"
                if ALL { f.charge()?; }
                let r31: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(31), Value::Transform(r31));
                }
                if !ALL { f.charge_n(5)?; }
                // node 31: Break Transform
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
                // node 28: Make Transform
                if ALL { f.charge()?; }
                let r25: Transform = Transform { translation: r26, rotation: r6, scale: r30 };
                if ALL {
                    f.set(Reg(25), Value::Transform(r25));
                }
                // node 33: TransformPoint
                if ALL { f.charge()?; }
                let r32: Vec3 = r9.transform_point(r30);
                if ALL {
                    f.set(Reg(32), Value::Vec3(r32));
                }
                // node 27: TransformPoint
                if ALL { f.charge()?; }
                let r24: Vec3 = r25.transform_point(r32);
                if ALL {
                    f.set(Reg(24), Value::Vec3(r24));
                }
                // node 25: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(4, &[Value::Entity(r23), Value::Vec3(r24)], None).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                if !ALL { f.charge_n(9)?; }
                // Block 8, from node 34.
                // node 19: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 18: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r15: i64 = i64::max(f1_i, r17);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 17: IntMul
                if ALL { f.charge()?; }
                let r14: i64 = i64::wrapping_mul(5, r15);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 16: IntMul
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_mul(r14, r14);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 36: Int to Float
                if ALL { f.charge()?; }
                let r46: f64 = rt::widen(r13);
                if ALL {
                    f.set(Reg(46), Value::Float(r46));
                }
                // node 37: time
                if ALL { f.charge()?; }
                let r35: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                let r36: i64 = f.tick();
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                // node 38: time
                if ALL { f.charge()?; }
                let r37: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                let r38: i64 = f.tick();
                if ALL {
                    f.set(Reg(38), Value::Int(r38));
                }
                // node 36: MakeVec3
                if ALL { f.charge()?; }
                let r34: Vec3 = Vec3::new(r46 as f32, r35 as f32, r37 as f32);
                if ALL {
                    f.set(Reg(34), Value::Vec3(r34));
                }
                // node 39: get "p.quat"
                if ALL { f.charge()?; }
                let r39: Quat = rt::quat_of(&f.host_value(6, PinType::Quat).map_err(|e| rt::at_node(39, e))?);
                if ALL {
                    f.set(Reg(39), Value::Quat(r39));
                }
                if !ALL { f.charge_n(3)?; }
                // node 40: variable "v0"
                if ALL { f.charge()?; }
                let r40: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(40, e))?;
                if ALL {
                    f.set(Reg(40), Value::Vec3(r40));
                }
                // node 35: Make Transform
                if ALL { f.charge()?; }
                let r33: Transform = Transform { translation: r34, rotation: r39, scale: r40 };
                if ALL {
                    f.set(Reg(33), Value::Transform(r33));
                }
                // node 34: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Transform(r33)).map_err(|e| rt::at_node(34, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
