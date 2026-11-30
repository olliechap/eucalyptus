//! Graph `rand_057` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb327d5af0205bf6b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_057`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_057", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb327d5af0205bf6b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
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
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(-5),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Int(-5),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(10.0, 0.0, 1.0)),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(-1.0, 1.0, -1.0, 0.0)))
        .host_items(&["fx.fail", "p.int", "p.float", "fx.wrong", "p.vec3", "p.quat", "p.transform", "p.vec2", "p.vec4"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(13)
        .block(15)
        .block(16)
        .block(17)
        .block(24)
        .block(25)
        .block(38)
        .block(39)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 11: get "p.int"
                f.charge()?;
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 12: get "p.int"
                f.charge()?;
                let r9: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 10: IntSub
                if ALL { f.charge()?; }
                let r7: i64 = i64::wrapping_sub(r8, r9);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 9: IntSub
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_sub(r7, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 8: IntRem
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_rem(-5, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 7: call "fx.fail"
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_of(&f.host_call_value(0, &[Value::Int(r5)], PinType::Int).map_err(|e| rt::at_node(7, e))?);
                f.set(Reg(4), Value::Int(r4));
                if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 13.
                // node 14: BreakVec3
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(Vec3::ZERO.x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(Vec3::ZERO.y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(Vec3::ZERO.z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 13: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Float(r10)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 15.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 16.
                f.end_block(BlockId(3));
                f.charge()?;
                if false { BlockId(4) } else { BlockId(7) }
            }
            4 => {
                // Block 4, from node 17.
                // node 21: get "p.vec3"
                f.charge()?;
                let r19: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                if !ALL { f.charge_n(2)?; }
                // node 20: BreakVec3
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r19.x);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r19.y);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = f64::from(r19.z);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 23: get "p.vec3"
                if ALL { f.charge()?; }
                let r23: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec3(r23));
                }
                // node 11: get "p.int"
                f.charge()?;
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 12: get "p.int"
                f.charge()?;
                let r9: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(8)?; }
                // node 10: IntSub
                if ALL { f.charge()?; }
                let r7: i64 = i64::wrapping_sub(r8, r9);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 9: IntSub
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_sub(r7, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 8: IntRem
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_rem(-5, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 22: Int to Float
                if ALL { f.charge()?; }
                let r48: f64 = rt::widen(r5);
                if ALL {
                    f.set(Reg(48), Value::Float(r48));
                }
                // node 22: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r23, r48 as f32);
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
                // node 19: Make Vec2
                if ALL { f.charge()?; }
                let r15: Vec2 = Vec2::new(r17 as f32, r21 as f32);
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                // node 18: Vec2Length
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(r15.length());
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 17: call "fx.wrong"
                if ALL { f.charge()?; }
                let r13: f64 = rt::float_of(&f.host_call_value(3, &[Value::Float(r14)], PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 24.
                // node 24: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(24, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 25.
                // node 29: get "p.transform"
                if ALL { f.charge()?; }
                let r29: Transform = rt::transform_of(&f.host_value(6, PinType::Transform).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(29), Value::Transform(r29));
                }
                if !ALL { f.charge_n(3)?; }
                // node 28: TransformInverse
                if ALL { f.charge()?; }
                let r28: Transform = r29.inverse();
                if ALL {
                    f.set(Reg(28), Value::Transform(r28));
                }
                // node 27: Break Transform
                if ALL { f.charge()?; }
                let r25: Vec3 = r28.translation;
                if ALL {
                    f.set(Reg(25), Value::Vec3(r25));
                }
                let r26: Quat = r28.rotation;
                if ALL {
                    f.set(Reg(26), Value::Quat(r26));
                }
                let r27: Vec3 = r28.scale;
                if ALL {
                    f.set(Reg(27), Value::Vec3(r27));
                }
                // node 32: get "p.int"
                if ALL { f.charge()?; }
                let r32: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                if !ALL { f.charge_n(4)?; }
                // node 31: Int to Float
                if ALL { f.charge()?; }
                let r50: f64 = rt::widen(r32);
                if ALL {
                    f.set(Reg(50), Value::Float(r50));
                }
                // node 31: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r31: Quat = rt::quat_from_axis_angle(Vec3::new(10.0, 0.0, 1.0), r50 as f32);
                if ALL {
                    f.set(Reg(31), Value::Quat(r31));
                }
                // node 30: QuatInverse
                if ALL { f.charge()?; }
                let r30: Quat = r31.inverse();
                if ALL {
                    f.set(Reg(30), Value::Quat(r30));
                }
                // node 35: get "p.vec2"
                if ALL { f.charge()?; }
                let r36: Vec2 = rt::vec2_of(&f.host_value(7, PinType::Vec2).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(36), Value::Vec2(r36));
                }
                if !ALL { f.charge_n(2)?; }
                // node 34: Break Vec2
                if ALL { f.charge()?; }
                let r34: f64 = f64::from(r36.x);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                let r35: f64 = f64::from(r36.y);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                // node 37: get "p.vec3"
                if ALL { f.charge()?; }
                let r40: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(40), Value::Vec3(r40));
                }
                // node 11: get "p.int"
                f.charge()?;
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 12: get "p.int"
                f.charge()?;
                let r9: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(6)?; }
                // node 10: IntSub
                if ALL { f.charge()?; }
                let r7: i64 = i64::wrapping_sub(r8, r9);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 36: Int to Float
                if ALL { f.charge()?; }
                let r51: f64 = rt::widen(r7);
                if ALL {
                    f.set(Reg(51), Value::Float(r51));
                }
                // node 36: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r40, r51 as f32);
                let r37: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(37), Value::Vec3(r37));
                }
                let r38: f64 = wind.1;
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                let r39: f64 = wind.2;
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                // node 33: FloatAdd
                if ALL { f.charge()?; }
                let r33: f64 = rt::float_add(r34, r38);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 26: QuatSlerp
                if ALL { f.charge()?; }
                let r24: Quat = r26.slerp(r30, r33 as f32);
                if ALL {
                    f.set(Reg(24), Value::Quat(r24));
                }
                // node 25: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Quat(r24)).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 38.
                // node 38: call "fx.fail"
                f.charge()?;
                let f4_v = f.get(Reg(4));
                let r41: i64 = rt::int_of(&f.host_call_value(0, &[f4_v], PinType::Int).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(41), Value::Int(r41));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 39.
                // node 40: get "p.vec4"
                if ALL { f.charge()?; }
                let r43: Vec4 = rt::vec4_of(&f.host_value(8, PinType::Vec4).map_err(|e| rt::at_node(40, e))?);
                if ALL {
                    f.set(Reg(43), Value::Vec4(r43));
                }
                // node 39: set variable "v2"
                f.charge()?;
                f.store_var(2, Value::Vec4(r43)).map_err(|e| rt::at_node(39, e))?;
                if !ALL { f.charge_end(2, BlockId(8))?; }
                // node 39: Copy
                if ALL { f.charge()?; }
                let r42: Vec4 = r43;
                if ALL {
                    f.set(Reg(42), Value::Vec4(r42));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
