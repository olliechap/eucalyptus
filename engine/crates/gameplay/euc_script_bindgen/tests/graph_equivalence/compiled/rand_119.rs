//! Graph `rand_119` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcec713a47e0e3d9d`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_119`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_119", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcec713a47e0e3d9d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(-42.125),
            Value::Float(-1.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(1e-7),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(300),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(0.5, 0.5, 0.0)))
        .delay(19)
        .host_items(&["p.vec4", "p.float", "p.vec2", "probe::poke", "p.int", "fx.mix", "probe::turn", "p.vec3", "probe::twice", "probe::bump"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(17)
        .block(18)
        .delay_block(19, 0, Some(BlockId(4)))
        .block(27)
        .block(34)
        .block(35)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 10: get "p.float"
                f.charge()?;
                let r9: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 11: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 9: Make Vec4
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r8: Vec4 = Vec4::new(r9 as f32, f0_f as f32, r10 as f32, -1.0);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 8: Break Vec4
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r8.x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r8.y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r8.z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r8.w);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 14: get "p.vec2"
                if ALL { f.charge()?; }
                let r15: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: Break Vec2
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(r15.x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r15.y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 16: get "p.vec2"
                if ALL { f.charge()?; }
                let r17: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: Vec2Dot
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r17.dot(Vec2::ZERO));
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 12: FloatMul
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_mul(r14, r16);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 7: Make Vec4
                if ALL { f.charge()?; }
                let r3: Vec4 = Vec4::new(-42.125, r5 as f32, r12 as f32, 1e-7);
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                // node 6: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec4(r3)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 17.
                // node 17: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 18.
                // node 18: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 19.
                // node 21: get "p.int"
                f.charge()?;
                let r19: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                if !ALL { f.charge_n(3)?; }
                // node 24: time
                if ALL { f.charge()?; }
                let r22: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: i64 = f.tick();
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 23: IntRem
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r21: i64 = rt::int_rem(f1_i, r23);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 26: get "p.float"
                if ALL { f.charge()?; }
                let r25: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                if !ALL { f.charge_end(4, BlockId(3))?; }
                // node 25: FloatFloor
                if ALL { f.charge()?; }
                let r24: i64 = rt::floor_to_int(r25);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 22: IntMax
                if ALL { f.charge()?; }
                let r20: i64 = i64::max(r21, r24);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 20: IntSub
                if ALL { f.charge()?; }
                let r18: i64 = i64::wrapping_sub(r19, r20);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r18, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 27.
                // node 30: get "p.vec3"
                f.charge()?;
                let r29: Vec3 = rt::vec3_of(&f.host_value(7, PinType::Vec3).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(29), Value::Vec3(r29));
                }
                // node 29: call "probe::turn", directly
                f.charge()?;
                let a0 = Quat::IDENTITY;
                let a1 = r29;
                f.direct_call();
                let r28: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(28), Value::Vec3(r28));
                }
                // node 33: get "p.float"
                f.charge()?;
                let r32: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(33, e))?);
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                if !ALL { f.charge_n(2)?; }
                // node 32: Vec3Scale
                if ALL { f.charge()?; }
                let r31: Vec3 = r28 * r32 as f32;
                if ALL {
                    f.set(Reg(31), Value::Vec3(r31));
                }
                // node 14: get "p.vec2"
                if ALL { f.charge()?; }
                let r15: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                if !ALL { f.charge_n(4)?; }
                // node 13: Break Vec2
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(r15.x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r15.y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 31: Vec3Scale
                if ALL { f.charge()?; }
                let r30: Vec3 = r31 * r13 as f32;
                if ALL {
                    f.set(Reg(30), Value::Vec3(r30));
                }
                // node 28: Vec3Dot
                if ALL { f.charge()?; }
                let r27: f64 = f64::from(r28.dot(r30));
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 27: call "fx.mix"
                if ALL { f.charge()?; }
                let r26: f64 = rt::float_of(&f.host_call_value(5, &[Value::Int(0), Value::Float(r27)], PinType::Float).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 34.
                // node 34: call "probe::twice"
                if ALL { f.charge()?; }
                let r33: i64 = rt::int_of(&f.host_call_value(8, &[], PinType::Int).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 35.
                // node 21: get "p.int"
                if ALL { f.charge()?; }
                let r19: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                if !ALL { f.charge_n(5)?; }
                // node 38: IntMul
                if ALL { f.charge()?; }
                let r37: i64 = i64::wrapping_mul(r19, 300);
                if ALL {
                    f.set(Reg(37), Value::Int(r37));
                }
                // node 37: IntMin
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r36: i64 = i64::min(f1_i, r37);
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 36: IntAdd
                if ALL { f.charge()?; }
                let r35: i64 = i64::wrapping_add(r36, r11);
                if ALL {
                    f.set(Reg(35), Value::Int(r35));
                }
                // node 40: get "p.int"
                if ALL { f.charge()?; }
                let r39: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(40, e))?);
                if ALL {
                    f.set(Reg(39), Value::Int(r39));
                }
                if !ALL { f.charge_n(2)?; }
                // node 39: IntSub
                if ALL { f.charge()?; }
                let r38: i64 = i64::wrapping_sub(0, r39);
                if ALL {
                    f.set(Reg(38), Value::Int(r38));
                }
                // node 35: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r35;
                let a1 = r38;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(35, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(35, rt::arg_failed("probe::bump", "tag", e)))?;
                let r34: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
