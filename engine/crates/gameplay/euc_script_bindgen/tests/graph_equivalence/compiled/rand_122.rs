//! Graph `rand_122` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc9d6d76471c80ee9`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_122`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_122", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc9d6d76471c80ee9;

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
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Vec4(Vec4::new(-3.25, 0.0, 0.125, -1.0)),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Float(0.0),
            Value::Float(-0.0),
        ])
        .variable("v0", PinType::Float, Value::Float(0.0))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v3", PinType::Int, Value::Int(1))
        .do_once(14, true)
        .do_once(20, true)
        .host_items(&["probe::ratio", "fx.fail", "probe::twice", "fx.wrong", "p.vec3", "p.float", "p.vec4"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(5)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(6)), &[])
        .block(5)
        .block(14)
        .block(14)
        .block(15)
        .block(16)
        .block(17)
        .block(19)
        .block(20)
        .block(20)
        .block(21)
        .block(26)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(5)?; }
                // Block 0, from node 5.
                // node 8: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r5: i64 = i64::max(f1_i, 0);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: variable "v3"
                if ALL { f.charge()?; }
                let r7: i64 = f.var_as(3, rt::int_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 9: IntMax
                if ALL { f.charge()?; }
                let r6: i64 = i64::max(r7, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 7: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r6;
                f.direct_call();
                let r4: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(7, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                if !ALL { f.charge_end(4, BlockId(0))?; }
                // node 13: variable "v2"
                if ALL { f.charge()?; }
                let r11: Vec2 = f.var_as(2, rt::vec2_of).map_err(|e| rt::at_node(13, e))?;
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                // node 12: Vec2Length
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r11.length());
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 6: Eq
                if ALL { f.charge()?; }
                let r3: bool = r4 == r10;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                if r3 { BlockId(1) } else { BlockId(1) }
            }
            1 => {
                // Block 1, from node 14.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 14.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_n(4)?; }
                // Block 3, from node 15.
                // node 10: variable "v3"
                if ALL { f.charge()?; }
                let r7: i64 = f.var_as(3, rt::int_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 9: IntMax
                if ALL { f.charge()?; }
                let r6: i64 = i64::max(r7, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 15: call "fx.fail"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_call_value(1, &[Value::Int(r6)], PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 16.
                // node 16: call "probe::twice"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                if !ALL { f.charge_n(2)?; }
                // Block 5, from node 17.
                // node 18: Vec4Length
                if ALL { f.charge()?; }
                let r15: f64 = f64::from(Vec4::new(-3.25, 0.0, 0.125, -1.0).length());
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 17: call "fx.wrong"
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_of(&f.host_call_value(3, &[Value::Float(r15)], PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 19.
                // node 19: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6)), (1, BlockId(7))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 20.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.do_once(1, false, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 20.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                if !ALL { f.charge_n(9)?; }
                // Block 9, from node 21.
                // node 25: variable "v0"
                if ALL { f.charge()?; }
                let r21: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(25, e))?;
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 24: QuatSlerp
                if ALL { f.charge()?; }
                let r20: Quat = Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.slerp(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, r21 as f32);
                if ALL {
                    f.set(Reg(20), Value::Quat(r20));
                }
                // node 23: QuatToEuler
                if ALL { f.charge()?; }
                let r19: Vec3 = rt::quat_to_euler(r20);
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                // node 10: variable "v3"
                if ALL { f.charge()?; }
                let r7: i64 = f.var_as(3, rt::int_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 9: IntMax
                if ALL { f.charge()?; }
                let r6: i64 = i64::max(r7, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 22: Int to Float
                if ALL { f.charge()?; }
                let r35: f64 = rt::widen(r6);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                // node 22: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r19, r35 as f32);
                let r16: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                let r17: f64 = wind.1;
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = wind.2;
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 21: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec3(r16)).map_err(|e| rt::at_node(21, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 26.
                // node 30: get "p.float"
                if ALL { f.charge()?; }
                let r26: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                if !ALL { f.charge_n(4)?; }
                // node 31: variable "v0"
                if ALL { f.charge()?; }
                let r27: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(31, e))?;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 32: time
                if ALL { f.charge()?; }
                let r28: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                let r29: i64 = f.tick();
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                // node 29: Make Vec4
                if ALL { f.charge()?; }
                let r25: Vec4 = Vec4::new(-0.0, r26 as f32, r27 as f32, r28 as f32);
                if ALL {
                    f.set(Reg(25), Value::Vec4(r25));
                }
                // node 33: get "p.vec4"
                if ALL { f.charge()?; }
                let r30: Vec4 = rt::vec4_of(&f.host_value(6, PinType::Vec4).map_err(|e| rt::at_node(33, e))?);
                if ALL {
                    f.set(Reg(30), Value::Vec4(r30));
                }
                if !ALL { f.charge_n(3)?; }
                // node 28: Vec4Sub
                if ALL { f.charge()?; }
                let r24: Vec4 = r25 - r30;
                if ALL {
                    f.set(Reg(24), Value::Vec4(r24));
                }
                // node 27: Vec4Length
                if ALL { f.charge()?; }
                let r23: f64 = f64::from(r24.length());
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 26: call "fx.wrong"
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_of(&f.host_call_value(3, &[Value::Float(r23)], PinType::Float).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
