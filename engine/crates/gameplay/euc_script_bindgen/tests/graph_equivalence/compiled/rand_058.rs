//! Graph `rand_058` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x64b383b388418beb`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_058`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_058", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x64b383b388418beb;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(-1),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Vec2(Vec2::new(10.0, 2.0)),
            Value::Float(0.0),
            Value::Int(-1),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(0.5, 2.0, 0.0)),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v1", PinType::Float, Value::Float(-3.75))
        .variable("v2", PinType::Float, Value::Float(-3.75))
        .host_items(&["p.int", "p.transform", "probe::place", "p.vec2", "p.float", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(10)
        .block(18)
        .block(33)
        .block(34)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 9: get "p.int"
                f.charge()?;
                let r6: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                if !ALL { f.charge_end(6, BlockId(0))?; }
                // node 8: IntDiv
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_div(-1, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 7: IntMax
                if ALL { f.charge()?; }
                let r4: i64 = i64::max(r5, r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r38: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r39: f64 = rt::widen(r5);
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                // node 6: Gt
                if ALL { f.charge()?; }
                let r3: bool = r38 > r39;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                if r3 { BlockId(1) } else { return Ok(None) }
            }
            1 => {
                if !ALL { f.charge_n(9)?; }
                // Block 1, from node 10.
                // node 13: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r40: f64 = f1_f;
                if ALL {
                    f.set(Reg(40), Value::Float(r40));
                }
                // node 14: variable "v1"
                if ALL { f.charge()?; }
                let r10: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 15: variable "v2"
                if ALL { f.charge()?; }
                let r11: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 13: MakeVec3
                if ALL { f.charge()?; }
                let r9: Vec3 = Vec3::new(r40 as f32, r10 as f32, r11 as f32);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 17: variable "v1"
                if ALL { f.charge()?; }
                let r13: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(17, e))?;
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 16: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r12: Quat = rt::quat_from_axis_angle(r9, r13 as f32);
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                // node 12: Make Transform
                if ALL { f.charge()?; }
                let r8: Transform = Transform { translation: r9, rotation: r12, scale: r9 };
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 11: TransformMul
                if ALL { f.charge()?; }
                let r7: Transform = r8.mul_transform(&r8);
                if ALL {
                    f.set(Reg(7), Value::Transform(r7));
                }
                // node 10: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Transform(r7)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                // Block 2, from node 18.
                // node 22: get "p.transform"
                f.charge()?;
                let r17: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(17), Value::Transform(r17));
                }
                if !ALL { f.charge_n(11)?; }
                // node 21: TransformMul
                if ALL { f.charge()?; }
                let r16: Transform = r17.mul_transform(&Transform::IDENTITY);
                if ALL {
                    f.set(Reg(16), Value::Transform(r16));
                }
                // node 13: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r42: f64 = f1_f;
                if ALL {
                    f.set(Reg(42), Value::Float(r42));
                }
                // node 14: variable "v1"
                if ALL { f.charge()?; }
                let r10: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 15: variable "v2"
                if ALL { f.charge()?; }
                let r11: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 13: MakeVec3
                if ALL { f.charge()?; }
                let r9: Vec3 = Vec3::new(r42 as f32, r10 as f32, r11 as f32);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 17: variable "v1"
                if ALL { f.charge()?; }
                let r13: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(17, e))?;
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 16: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r12: Quat = rt::quat_from_axis_angle(r9, r13 as f32);
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                // node 12: Make Transform
                if ALL { f.charge()?; }
                let r8: Transform = Transform { translation: r9, rotation: r12, scale: r9 };
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 11: TransformMul
                if ALL { f.charge()?; }
                let r7: Transform = r8.mul_transform(&r8);
                if ALL {
                    f.set(Reg(7), Value::Transform(r7));
                }
                // node 20: TransformMul
                if ALL { f.charge()?; }
                let r15: Transform = r16.mul_transform(&r7);
                if ALL {
                    f.set(Reg(15), Value::Transform(r15));
                }
                // node 25: get "p.vec2"
                if ALL { f.charge()?; }
                let r20: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec2(r20));
                }
                // node 26: get "p.vec2"
                f.charge()?;
                let r21: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                if !ALL { f.charge_n(3)?; }
                // node 24: Vec2Add
                if ALL { f.charge()?; }
                let r19: Vec2 = r20 + r21;
                if ALL {
                    f.set(Reg(19), Value::Vec2(r19));
                }
                // node 23: Vec2Add
                if ALL { f.charge()?; }
                let r18: Vec2 = r19 + Vec2::new(10.0, 2.0);
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                // node 29: get "p.float"
                if ALL { f.charge()?; }
                let r24: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 30: get "p.int"
                f.charge()?;
                let r25: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                if !ALL { f.charge_n(2)?; }
                // node 28: Int to Float
                if ALL { f.charge()?; }
                let r44: f64 = rt::widen(r25);
                if ALL {
                    f.set(Reg(44), Value::Float(r44));
                }
                // node 9: get "p.int"
                if ALL { f.charge()?; }
                let r6: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                if !ALL { f.charge_n(4)?; }
                // node 8: IntDiv
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_div(-1, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 28: Int to Float
                if ALL { f.charge()?; }
                let r46: f64 = rt::widen(r5);
                if ALL {
                    f.set(Reg(46), Value::Float(r46));
                }
                // node 28: Make Vec4
                if ALL { f.charge()?; }
                let r23: Vec4 = Vec4::new(r24 as f32, r11 as f32, r44 as f32, r46 as f32);
                if ALL {
                    f.set(Reg(23), Value::Vec4(r23));
                }
                // node 32: get "p.int"
                if ALL { f.charge()?; }
                let r29: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                if !ALL { f.charge_n(5)?; }
                // node 31: Int to Float
                if ALL { f.charge()?; }
                let r48: f64 = rt::widen(r29);
                if ALL {
                    f.set(Reg(48), Value::Float(r48));
                }
                // node 31: wind
                if ALL { f.charge()?; }
                let wind = f.wind(Vec3::new(0.5, 2.0, 0.0), r48 as f32);
                let r26: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(26), Value::Vec3(r26));
                }
                let r27: f64 = wind.1;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                let r28: f64 = wind.2;
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 27: Vec4Scale
                if ALL { f.charge()?; }
                let r22: Vec4 = r23 * r28 as f32;
                if ALL {
                    f.set(Reg(22), Value::Vec4(r22));
                }
                // node 19: Int to Float
                if ALL { f.charge()?; }
                let r49: f64 = rt::widen(r5);
                if ALL {
                    f.set(Reg(49), Value::Float(r49));
                }
                // node 19: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r15;
                let a1 = r18;
                let a2 = r22;
                let a3 = r49;
                f.direct_call();
                let r14: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
                // node 18: set "p.transform"
                f.charge()?;
                f.host_set(1, Value::Transform(r14)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 33.
                // node 13: Int to Float
                if ALL { f.charge()?; }
                let r50: f64 = f1_f;
                if ALL {
                    f.set(Reg(50), Value::Float(r50));
                }
                // node 14: variable "v1"
                if ALL { f.charge()?; }
                let r10: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 15: variable "v2"
                if ALL { f.charge()?; }
                let r11: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 13: MakeVec3
                if ALL { f.charge()?; }
                let r9: Vec3 = Vec3::new(r50 as f32, r10 as f32, r11 as f32);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 33: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Vec3(r9)).map_err(|e| rt::at_node(33, e))?;
                if !ALL { f.charge_over(8, &[(0, BlockId(3)), (7, BlockId(4))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 34.
                // node 38: time
                if ALL { f.charge()?; }
                let r33: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                let r34: i64 = f.tick();
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                // node 37: FloatFloor
                if ALL { f.charge()?; }
                let r32: i64 = rt::floor_to_int(r33);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                // node 39: time
                if ALL { f.charge()?; }
                let r35: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                let r36: i64 = f.tick();
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                // node 36: IntMax
                if ALL { f.charge()?; }
                let r31: i64 = i64::max(r32, r36);
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 35: Int to Float
                if ALL { f.charge()?; }
                let r52: f64 = rt::widen(r31);
                if ALL {
                    f.set(Reg(52), Value::Float(r52));
                }
                // node 35: Eq
                if ALL { f.charge()?; }
                let r30: bool = 0.0 == r52;
                if ALL {
                    f.set(Reg(30), Value::Bool(r30));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                if r30 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
