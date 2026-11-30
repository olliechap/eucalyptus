//! Graph `rand_177` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x78b026071d77bcd8`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_177`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_177", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x78b026071d77bcd8;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
            Value::Float(0.0),
            Value::Float(7.0),
            Value::Float(0.0),
            Value::Int(7),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .do_once(29, false)
        .delay(31)
        .delay(36)
        .host_items(&["fx.wrong", "p.float", "p.quat", "fx.spin", "p.vec3", "p.vec4", "p.int"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(3)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(8)), &[])
        .block(4)
        .block(6)
        .block(7)
        .block(15)
        .block(17)
        .block(28)
        .block(29)
        .block(29)
        .block(30)
        .delay_block(31, 1, Some(BlockId(10)))
        .delay_block(36, 2, None)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 5: get "p.float"
                f.charge()?;
                let r2: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                // node 4: call "fx.wrong"
                f.charge()?;
                let r1: f64 = rt::float_of(&f.host_call_value(0, &[Value::Float(r2)], PinType::Float).map_err(|e| rt::at_node(4, e))?);
                if ALL {
                    f.set(Reg(1), Value::Float(r1));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, Some(BlockId(2))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                // node 11: get "p.vec3"
                f.charge()?;
                let r6: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: QuatFromEuler
                if ALL { f.charge()?; }
                let r5: Quat = rt::quat_from_euler(r6);
                if ALL {
                    f.set(Reg(5), Value::Quat(r5));
                }
                // node 13: get "p.quat"
                if ALL { f.charge()?; }
                let r11: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 9: call "fx.spin"
                if ALL { f.charge()?; }
                let r4: Quat = rt::quat_of(&f.host_call_value(3, &[Value::Quat(r5), Value::Float(r7)], PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                if !ALL { f.charge_n(3)?; }
                // node 14: Break Quat
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 8: QuatSlerp
                if ALL { f.charge()?; }
                let r3: Quat = r4.slerp(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, r15 as f32);
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                // node 7: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Quat(r3)).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 15.
                // node 16: variable "v1"
                if ALL { f.charge()?; }
                let r17: Transform = f.var_as(1, rt::transform_of).map_err(|e| rt::at_node(16, e))?;
                if ALL {
                    f.set(Reg(17), Value::Transform(r17));
                }
                // node 15: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Transform(r17)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(5, &[(1, BlockId(3))])?; }
                // node 15: Copy
                if ALL { f.charge()?; }
                let r16: Transform = r17;
                if ALL {
                    f.set(Reg(16), Value::Transform(r16));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 17.
                // node 21: variable "v0"
                if ALL { f.charge()?; }
                let r22: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 20: Int to Float
                if ALL { f.charge()?; }
                let r45: f64 = rt::widen(r22);
                if ALL {
                    f.set(Reg(45), Value::Float(r45));
                }
                // node 22: get "p.float"
                if ALL { f.charge()?; }
                let r23: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                if !ALL { f.charge_n(3)?; }
                // node 20: Make Vec2
                if ALL { f.charge()?; }
                let r21: Vec2 = Vec2::new(r45 as f32, r23 as f32);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                // node 19: Break Vec2
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r21.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r21.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 13: get "p.quat"
                if ALL { f.charge()?; }
                let r11: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(5)?; }
                // node 14: Break Quat
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 25: variable "v0"
                if ALL { f.charge()?; }
                let r26: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(25, e))?;
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 24: Int to Float
                if ALL { f.charge()?; }
                let r47: f64 = rt::widen(r26);
                if ALL {
                    f.set(Reg(47), Value::Float(r47));
                }
                // node 24: FloatLerp
                if ALL { f.charge()?; }
                let r25: f64 = rt::float_lerp(7.0, r14, r47);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 27: get "p.quat"
                if ALL { f.charge()?; }
                let r31: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(31), Value::Quat(r31));
                }
                if !ALL { f.charge_end(4, BlockId(4))?; }
                // node 26: Break Quat
                if ALL { f.charge()?; }
                let r27: f64 = f64::from(r31.x);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                let r28: f64 = f64::from(r31.y);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                let r29: f64 = f64::from(r31.z);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                let r30: f64 = f64::from(r31.w);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 23: FloatAdd
                if ALL { f.charge()?; }
                let r24: f64 = rt::float_add(r25, r27);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 18: Ne
                if ALL { f.charge()?; }
                let r18: bool = r19 != r24;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                if r18 { BlockId(5) } else { BlockId(7) }
            }
            5 => {
                // Block 5, from node 28.
                // node 13: get "p.quat"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: Break Quat
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 28: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Float(r14)).map_err(|e| rt::at_node(28, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 29.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.do_once(0, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 29.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(0, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 30.
                // node 30: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(30, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 31.
                // node 34: get "p.vec4"
                if ALL { f.charge()?; }
                let r34: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(34), Value::Vec4(r34));
                }
                // node 35: get "p.vec4"
                f.charge()?;
                let r35: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(35), Value::Vec4(r35));
                }
                if !ALL { f.charge_end(3, BlockId(9))?; }
                // node 33: Vec4Dot
                if ALL { f.charge()?; }
                let r33: f64 = f64::from(r34.dot(r35));
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 32: FloatFloor
                if ALL { f.charge()?; }
                let r32: i64 = rt::floor_to_int(r33);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                match f.delay(1, r32, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                if !ALL { f.charge_n(5)?; }
                // Block 10, from node 36.
                // node 40: time
                if ALL { f.charge()?; }
                let r39: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                let r40: i64 = f.tick();
                if ALL {
                    f.set(Reg(40), Value::Int(r40));
                }
                // node 21: variable "v0"
                if ALL { f.charge()?; }
                let r22: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 39: IntMin
                if ALL { f.charge()?; }
                let r38: i64 = i64::min(r40, r22);
                if ALL {
                    f.set(Reg(38), Value::Int(r38));
                }
                // node 38: IntMin
                if ALL { f.charge()?; }
                let r37: i64 = i64::min(r38, 7);
                if ALL {
                    f.set(Reg(37), Value::Int(r37));
                }
                // node 42: get "p.int"
                if ALL { f.charge()?; }
                let r42: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(42, e))?);
                if ALL {
                    f.set(Reg(42), Value::Int(r42));
                }
                // node 43: get "p.int"
                f.charge()?;
                let r43: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(43, e))?);
                if ALL {
                    f.set(Reg(43), Value::Int(r43));
                }
                if !ALL { f.charge_end(3, BlockId(10))?; }
                // node 41: IntDiv
                if ALL { f.charge()?; }
                let r41: i64 = rt::int_div(r42, r43);
                if ALL {
                    f.set(Reg(41), Value::Int(r41));
                }
                // node 37: IntMul
                if ALL { f.charge()?; }
                let r36: i64 = i64::wrapping_mul(r37, r41);
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.delay(2, r36, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
