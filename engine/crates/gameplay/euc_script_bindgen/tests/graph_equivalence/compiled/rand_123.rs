//! Graph `rand_123` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xea1debd0f7c59462`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_123`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_123", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xea1debd0f7c59462;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Vec4(Vec4::new(0.0, -1.0, 0.125, 2.0)),
            Value::Vec4(Vec4::new(-1.0, 0.0, 0.125, 10.0)),
            Value::Int(0),
            Value::Float(-1.0),
            Value::Float(7.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(1.0, 0.0, -1.0, 0.125)))
        .host_items(&["p.vec4", "probe::bump", "p.entity", "p.transform", "p.vec3", "probe::poke", "p.float", "probe::scaled", "probe::id", "p.int", "fx.fail"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(8)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(12)
        .block(15)
        .block(18)
        .block(19)
        .block(25)
        .block(28)
        .block(29)
        .block(35)
        .block(36)
        .block(38)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(3)?; }
                // Block 0, from node 6.
                // node 10: variable "v2"
                if ALL { f.charge()?; }
                let r7: Vec4 = f.var_as(2, rt::vec4_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(7), Value::Vec4(r7));
                }
                // node 9: Vec4Add
                if ALL { f.charge()?; }
                let r6: Vec4 = r7 + Vec4::new(0.0, -1.0, 0.125, 2.0);
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                // node 11: get "p.vec4"
                if ALL { f.charge()?; }
                let r8: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: Vec4Sub
                if ALL { f.charge()?; }
                let r5: Vec4 = r6 - r8;
                if ALL {
                    f.set(Reg(5), Value::Vec4(r5));
                }
                // node 7: Vec4Add
                if ALL { f.charge()?; }
                let r4: Vec4 = r5 + Vec4::new(-1.0, 0.0, 0.125, 10.0);
                if ALL {
                    f.set(Reg(4), Value::Vec4(r4));
                }
                // node 6: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Vec4(r4)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(5, &[(1, BlockId(0))])?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let r3: Vec4 = r4;
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 12.
                // node 14: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 13: IntMul
                if ALL { f.charge()?; }
                let r10: i64 = i64::wrapping_mul(0, r12);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 12: call "probe::bump", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r10;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "tag", e)))?;
                let r9: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                f.set(Reg(9), Value::Int(r9));
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 15.
                // node 17: get "p.entity"
                if ALL { f.charge()?; }
                let r14: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 16: EntityValid
                if ALL { f.charge()?; }
                let r13: bool = matches!(Value::Entity(r14), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r13 { return Ok(None) } else { return Ok(None) }
            }
            3 => {
                // Block 3, from node 18.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(4)), Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 19.
                // node 14: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 23: get "p.transform"
                if ALL { f.charge()?; }
                let r21: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(21), Value::Transform(r21));
                }
                // node 24: get "p.vec3"
                f.charge()?;
                let r22: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: TransformPoint
                if ALL { f.charge()?; }
                let r20: Vec3 = r21.transform_point(r22);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                // node 21: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r20, 7.0);
                let r17: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                let r18: f64 = wind.1;
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: f64 = wind.2;
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 20: MakeVec3
                if ALL { f.charge()?; }
                let r16: Vec3 = Vec3::new(r11 as f32, -1.0, r18 as f32);
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                // node 19: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Vec3(r16)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(6, &[(1, BlockId(4)), (5, BlockId(5))])?; }
                // node 19: Copy
                if ALL { f.charge()?; }
                let r15: Vec3 = r16;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 25.
                // node 27: Int to Float
                if ALL { f.charge()?; }
                let f9_f = f.float(Reg(9));
                let r40: f64 = f9_f;
                if ALL {
                    f.set(Reg(40), Value::Float(r40));
                }
                // node 27: Gt
                if ALL { f.charge()?; }
                let r24: bool = r40 > 0.0;
                if ALL {
                    f.set(Reg(24), Value::Bool(r24));
                }
                // node 26: BoolNot
                if ALL { f.charge()?; }
                let r23: bool = !r24;
                if ALL {
                    f.set(Reg(23), Value::Bool(r23));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                if r23 { return Ok(None) } else { return Ok(None) }
            }
            6 => {
                // Block 6, from node 28.
                // node 28: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(4, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 29.
                // node 14: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 13: IntMul
                if ALL { f.charge()?; }
                let r10: i64 = i64::wrapping_mul(0, r12);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 33: get "p.int"
                if ALL { f.charge()?; }
                let r28: i64 = rt::int_of(&f.host_value(9, PinType::Int).map_err(|e| rt::at_node(33, e))?);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                if !ALL { f.charge_n(3)?; }
                // node 27: Int to Float
                if ALL { f.charge()?; }
                let f9_f = f.float(Reg(9));
                let r43: f64 = f9_f;
                if ALL {
                    f.set(Reg(43), Value::Float(r43));
                }
                // node 27: Gt
                if ALL { f.charge()?; }
                let r24: bool = r43 > 0.0;
                if ALL {
                    f.set(Reg(24), Value::Bool(r24));
                }
                // node 32: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r28;
                let a1 = r24;
                f.direct_call();
                let r27: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                if !ALL { f.charge_n(2)?; }
                // node 31: Int to Float
                if ALL { f.charge()?; }
                let r45: f64 = rt::widen(r27);
                if ALL {
                    f.set(Reg(45), Value::Float(r45));
                }
                // node 34: get "p.float"
                if ALL { f.charge()?; }
                let r29: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                if !ALL { f.charge_n(2)?; }
                // node 31: FloatSub
                if ALL { f.charge()?; }
                let r26: f64 = rt::float_sub(r45, r29);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 30: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let a0 = r10;
                let a1 = r26;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(30, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r25: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 29: set "p.float"
                f.charge()?;
                f.host_set(6, Value::Float(r25)).map_err(|e| rt::at_node(29, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 35.
                // node 35: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(35, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 36.
                // node 37: get "p.int"
                if ALL { f.charge()?; }
                let r31: i64 = rt::int_of(&f.host_value(9, PinType::Int).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 36: call "fx.fail"
                f.charge()?;
                let r30: i64 = rt::int_of(&f.host_call_value(10, &[Value::Int(r31)], PinType::Int).map_err(|e| rt::at_node(36, e))?);
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 38.
                // node 40: get "p.int"
                if ALL { f.charge()?; }
                let r33: i64 = rt::int_of(&f.host_value(9, PinType::Int).map_err(|e| rt::at_node(40, e))?);
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                if !ALL { f.charge_n(2)?; }
                // node 39: Int to Float
                if ALL { f.charge()?; }
                let r46: f64 = rt::widen(r33);
                if ALL {
                    f.set(Reg(46), Value::Float(r46));
                }
                // node 41: get "p.int"
                if ALL { f.charge()?; }
                let r34: i64 = rt::int_of(&f.host_value(9, PinType::Int).map_err(|e| rt::at_node(41, e))?);
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                if !ALL { f.charge_end(3, BlockId(10))?; }
                // node 39: Int to Float
                if ALL { f.charge()?; }
                let r47: f64 = rt::widen(r34);
                if ALL {
                    f.set(Reg(47), Value::Float(r47));
                }
                // node 39: Ge
                if ALL { f.charge()?; }
                let r32: bool = r46 >= r47;
                if ALL {
                    f.set(Reg(32), Value::Bool(r32));
                }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                if r32 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
