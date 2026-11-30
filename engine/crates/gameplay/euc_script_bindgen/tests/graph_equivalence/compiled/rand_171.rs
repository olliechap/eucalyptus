//! Graph `rand_171` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x60c765b233fcd448`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_171`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_171", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x60c765b233fcd448;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(5000000000),
            Value::Int(-1),
            Value::Transform(Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }),
            Value::Float(0.1),
            Value::Transform(Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 2.0, 0.125, 2.0)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(10.0, 10.0, 10.0, 1.0)))
        .delay(6)
        .delay(10)
        .host_items(&["p.int", "p.quat", "p.transform", "fx.pick", "p.bool", "p.vec3", "probe::place", "p.vec2", "p.vec4"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .delay_block(6, 0, Some(BlockId(1)))
        .delay_block(10, 1, Some(BlockId(2)))
        .block(12)
        .block(14)
        .block(19)
        .block(20)
        .block(29)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 6.
                // node 8: FloatFloor
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r4: i64 = rt::floor_to_int(f0_f);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 9: get "p.int"
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 7: IntAdd
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_add(r4, r5);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r3, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // Block 1, from node 10.
                // node 11: IntMin
                if ALL { f.charge()?; }
                let r6: i64 = i64::min(5000000000, -1);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.delay(1, r6, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                if !ALL { f.charge_n(2)?; }
                // Block 2, from node 12.
                // node 13: variable "v0"
                if ALL { f.charge()?; }
                let r8: Vec4 = f.var_as(0, rt::vec4_of).map_err(|e| rt::at_node(13, e))?;
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 12: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Vec4(r8)).map_err(|e| rt::at_node(12, e))?;
                // node 12: Copy
                f.charge()?;
                let r7: Vec4 = r8;
                f.set(Reg(7), Value::Vec4(r7));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(3)?; }
                // Block 3, from node 14.
                // node 17: Break Transform
                if ALL { f.charge()?; }
                let r11: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.translation;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: Quat = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.rotation;
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                let r13: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.scale;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 16: QuatSlerp
                if ALL { f.charge()?; }
                let r10: Quat = r12.slerp(r12, 0.1);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                // node 18: get "p.quat"
                if ALL { f.charge()?; }
                let r14: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 15: QuatMul
                if ALL { f.charge()?; }
                let r9: Quat = r10 * r14;
                if ALL {
                    f.set(Reg(9), Value::Quat(r9));
                }
                // node 14: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Quat(r9)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3)), (1, BlockId(4))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 19.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(5)), None]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 20.
                // node 24: get "p.bool"
                f.charge()?;
                let r18: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 25: get "p.vec3"
                f.charge()?;
                let r19: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                // node 26: get "p.vec3"
                f.charge()?;
                let r20: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                // node 23: call "fx.pick"
                f.charge()?;
                let r17: Vec3 = rt::vec3_of(&f.host_call_value(3, &[Value::Bool(r18), Value::Vec3(r19), Value::Vec3(r20)], PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 17: Break Transform
                if ALL { f.charge()?; }
                let r11: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.translation;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: Quat = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.rotation;
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                let r13: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.scale;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 27: BreakVec3
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 22: Vec3Scale
                if ALL { f.charge()?; }
                let r16: Vec3 = r17 * r21 as f32;
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                // node 28: get "p.vec3"
                if ALL { f.charge()?; }
                let r24: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(24), Value::Vec3(r24));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: Make Transform
                if ALL { f.charge()?; }
                let r15: Transform = Transform { translation: r16, rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: r24 };
                if ALL {
                    f.set(Reg(15), Value::Transform(r15));
                }
                // node 20: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Transform(r15)).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(7, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 29.
                // node 33: variable "v1"
                if ALL { f.charge()?; }
                let r28: Vec4 = f.var_as(1, rt::vec4_of).map_err(|e| rt::at_node(33, e))?;
                if ALL {
                    f.set(Reg(28), Value::Vec4(r28));
                }
                // node 32: Vec4Dot
                if ALL { f.charge()?; }
                let f7_v4 = f.vec4(Reg(7));
                let r27: f64 = f64::from(r28.dot(f7_v4));
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 17: Break Transform
                if ALL { f.charge()?; }
                let r11: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.translation;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: Quat = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.rotation;
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                let r13: Vec3 = Transform { translation: Vec3::new(0.0, 0.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 1.0) }.scale;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 27: BreakVec3
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 31: Make Vec2
                if ALL { f.charge()?; }
                let r26: Vec2 = Vec2::new(r27 as f32, r22 as f32);
                if ALL {
                    f.set(Reg(26), Value::Vec2(r26));
                }
                // node 36: get "p.vec2"
                if ALL { f.charge()?; }
                let r31: Vec2 = rt::vec2_of(&f.host_value(7, PinType::Vec2).map_err(|e| rt::at_node(36, e))?);
                if ALL {
                    f.set(Reg(31), Value::Vec2(r31));
                }
                // node 37: get "p.vec2"
                f.charge()?;
                let r32: Vec2 = rt::vec2_of(&f.host_value(7, PinType::Vec2).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(32), Value::Vec2(r32));
                }
                if !ALL { f.charge_n(2)?; }
                // node 35: Vec2Dot
                if ALL { f.charge()?; }
                let r30: f64 = f64::from(r31.dot(r32));
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 9: get "p.int"
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_n(5)?; }
                // node 38: Int to Float
                if ALL { f.charge()?; }
                let r46: f64 = rt::widen(r5);
                if ALL {
                    f.set(Reg(46), Value::Float(r46));
                }
                // node 39: time
                if ALL { f.charge()?; }
                let r34: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                let r35: i64 = f.tick();
                if ALL {
                    f.set(Reg(35), Value::Int(r35));
                }
                // node 38: FloatMul
                if ALL { f.charge()?; }
                let r33: f64 = rt::float_mul(r46, r34);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 34: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r47: f64 = f1_f;
                if ALL {
                    f.set(Reg(47), Value::Float(r47));
                }
                // node 41: get "p.vec4"
                if ALL { f.charge()?; }
                let r37: Vec4 = rt::vec4_of(&f.host_value(8, PinType::Vec4).map_err(|e| rt::at_node(41, e))?);
                if ALL {
                    f.set(Reg(37), Value::Vec4(r37));
                }
                if !ALL { f.charge_n(3)?; }
                // node 40: Vec4Length
                if ALL { f.charge()?; }
                let r36: f64 = f64::from(r37.length());
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                // node 34: Make Vec4
                if ALL { f.charge()?; }
                let r29: Vec4 = Vec4::new(r30 as f32, r33 as f32, r47 as f32, r36 as f32);
                if ALL {
                    f.set(Reg(29), Value::Vec4(r29));
                }
                // node 30: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = Transform::IDENTITY;
                let a1 = r26;
                let a2 = r29;
                let a3 = r34;
                f.direct_call();
                let r25: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(25), Value::Transform(r25));
                }
                // node 29: set "p.transform"
                f.charge()?;
                f.host_set(2, Value::Transform(r25)).map_err(|e| rt::at_node(29, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
