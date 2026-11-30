//! Graph `rand_023` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x71f0e0efad57c988`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_023`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_023", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x71f0e0efad57c988;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(-1),
            Value::Vec2(Vec2::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Entity(None),
            Value::Int(-1),
            Value::Quat(Quat::IDENTITY),
            Value::Float(1234.5678),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 0.0, 0.5, 2.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.0, 0.125)))
        .do_once(8, false)
        .delay(9)
        .delay(25)
        .host_items(&["p.float", "p.vec2", "p.vec4", "fx.wrong", "probe::turn", "p.quat", "fx.note", "probe::pick", "probe::twice", "fx.mix"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(0)), &[Reg(0)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(5)), &[Reg(1)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(7)), &[])
        .block(5)
        .block(8)
        .block(8)
        .delay_block(9, 1, Some(BlockId(4)))
        .block(15)
        .block(16)
        .block(23)
        .delay_block(25, 2, Some(BlockId(8)))
        .block(26)
        .block(27)
        .block(28)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 7: get "p.vec2"
                f.charge()?;
                let r4: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                if !ALL { f.charge_n(2)?; }
                // node 6: Break Vec2
                if ALL { f.charge()?; }
                let r2: f64 = f64::from(r4.x);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                let r3: f64 = f64::from(r4.y);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                // node 5: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Float(r2)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                // node 13: get "p.vec4"
                f.charge()?;
                let r8: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                if !ALL { f.charge_end(5, BlockId(3))?; }
                // node 12: Vec4Length
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r8.length());
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 11: FloatFloor
                if ALL { f.charge()?; }
                let r6: i64 = rt::floor_to_int(r7);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 14: IntSub
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_sub(r6, -1);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 10: IntSub
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_sub(r6, r9);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(1, r5, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 15.
                // node 15: set "p.vec2"
                f.charge()?;
                f.host_set(1, Value::Vec2(Vec2::ZERO)).map_err(|e| rt::at_node(15, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 16.
                // node 20: get "p.quat"
                f.charge()?;
                let r16: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(16), Value::Quat(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: variable "v3"
                if ALL { f.charge()?; }
                let r17: Vec3 = f.var_as(3, rt::vec3_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 19: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r16;
                let a1 = r17;
                f.direct_call();
                let r15: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: QuatToEuler
                if ALL { f.charge()?; }
                let r18: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 18: Vec3Add
                if ALL { f.charge()?; }
                let r14: Vec3 = r15 + r18;
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 17: BreakVec3
                if ALL { f.charge()?; }
                let r11: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.z);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 16: call "fx.wrong"
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_of(&f.host_call_value(3, &[Value::Float(r11)], PinType::Float).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 23.
                // node 24: call "probe::pick", directly
                if ALL { f.charge()?; }
                let f0_e = f.entity(Reg(0));
                let a0 = f0_e;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
                let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                // node 20: get "p.quat"
                f.charge()?;
                let r16: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(16), Value::Quat(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: variable "v3"
                if ALL { f.charge()?; }
                let r17: Vec3 = f.var_as(3, rt::vec3_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 19: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r16;
                let a1 = r17;
                f.direct_call();
                let r15: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 23: call "fx.note"
                f.charge()?;
                f.host_call(6, &[Value::Entity(r19), Value::Vec3(r15)], None).map_err(|e| rt::at_node(23, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                BlockId(0)
            }
            7 => {
                // Block 7, from node 25.
                // node 13: get "p.vec4"
                f.charge()?;
                let r8: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                if !ALL { f.charge_end(5, BlockId(7))?; }
                // node 12: Vec4Length
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r8.length());
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 11: FloatFloor
                if ALL { f.charge()?; }
                let r6: i64 = rt::floor_to_int(r7);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 14: IntSub
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_sub(r6, -1);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 10: IntSub
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_sub(r6, r9);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.delay(2, r5, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 26.
                // node 26: call "probe::twice"
                f.charge()?;
                let r20: i64 = rt::int_of(&f.host_call_value(8, &[], PinType::Int).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 27.
                // node 20: get "p.quat"
                if ALL { f.charge()?; }
                let r16: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(16), Value::Quat(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: variable "v3"
                if ALL { f.charge()?; }
                let r17: Vec3 = f.var_as(3, rt::vec3_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 19: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r16;
                let a1 = r17;
                f.direct_call();
                let r15: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: QuatToEuler
                if ALL { f.charge()?; }
                let r18: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 18: Vec3Add
                if ALL { f.charge()?; }
                let r14: Vec3 = r15 + r18;
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 27: call "fx.note"
                if ALL { f.charge()?; }
                let f0_v = f.get(Reg(0));
                f.host_call(6, &[f0_v, Value::Vec3(r14)], None).map_err(|e| rt::at_node(27, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 28.
                // node 20: get "p.quat"
                if ALL { f.charge()?; }
                let r16: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(16), Value::Quat(r16));
                }
                if !ALL { f.charge_n(3)?; }
                // node 30: Break Quat
                if ALL { f.charge()?; }
                let r23: f64 = f64::from(r16.x);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(r16.y);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(r16.z);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: f64 = f64::from(r16.w);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 29: FloatLerp
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_lerp(1234.5678, 0.0, r24);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 28: call "fx.mix"
                if ALL { f.charge()?; }
                let r21: f64 = rt::float_of(&f.host_call_value(9, &[Value::Int(r20), Value::Float(r22)], PinType::Float).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
