//! Graph `rand_098` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa7e1a0fbc6bbc409`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_098`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_098", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa7e1a0fbc6bbc409;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(1e-7),
            Value::Float(0.0),
            Value::Int(1),
            Value::Bool(false),
            Value::Vec3(Vec3::new(0.125, -3.25, -1.0)),
            Value::Vec3(Vec3::new(0.5, 0.0, -3.25)),
            Value::Float(2.25),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(1e-7),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(1.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .do_once(4, true)
        .host_items(&["probe::bump", "p.int", "probe::id", "p.float", "p.vec3", "p.vec2", "probe::scaled"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(0)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(4)
        .block(5)
        .block(18)
        .block(19)
        .block(20)
        .block(21)
        .block(22)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                // node 9: get "p.int"
                f.charge()?;
                let r5: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: get "p.int"
                f.charge()?;
                let r6: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: IntMin
                if ALL { f.charge()?; }
                let r4: i64 = i64::min(r5, r6);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 12: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_n(4)?; }
                // node 11: IntRem
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_rem(r9, r10);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 7: IntSub
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_sub(r4, r7);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 15: FloatFloor
                if ALL { f.charge()?; }
                let r12: i64 = rt::floor_to_int(1e-7);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 17: get "p.float"
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: Eq
                if ALL { f.charge()?; }
                let r13: bool = r14 == 0.0;
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                // node 14: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r13;
                f.direct_call();
                let r11: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 6: IntMul
                if ALL { f.charge()?; }
                let r2: i64 = i64::wrapping_mul(r3, r11);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 5: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r2;
                let a1 = 1;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(5, rt::arg_failed("probe::bump", "tag", e)))?;
                let r1: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(2)), (1, BlockId(3))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 18.
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                if false { return Ok(None) } else { return Ok(None) }
            }
            4 => {
                // Block 4, from node 19.
                // node 19: set "p.vec3"
                f.charge()?;
                f.host_set(4, Value::Vec3(Vec3::new(0.125, -3.25, -1.0))).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 20.
                // node 20: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec3(Vec3::new(0.5, 0.0, -3.25))).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 21.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(7)), Some(BlockId(8)), Some(BlockId(9))]) { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                if !ALL { f.charge_n(5)?; }
                // Block 7, from node 22.
                // node 26: variable "v1"
                if ALL { f.charge()?; }
                let r18: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(26, e))?;
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 25: Make Vec2
                if ALL { f.charge()?; }
                let r17: Vec2 = Vec2::new(2.25, r18 as f32);
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                // node 28: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 29: time
                if ALL { f.charge()?; }
                let r22: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: i64 = f.tick();
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 27: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let a0 = r21;
                let a1 = r22;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(27, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r19: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                if !ALL { f.charge_n(2)?; }
                // node 24: Vec2Scale
                if ALL { f.charge()?; }
                let r16: Vec2 = r17 * r19 as f32;
                if ALL {
                    f.set(Reg(16), Value::Vec2(r16));
                }
                // node 9: get "p.int"
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: get "p.int"
                f.charge()?;
                let r6: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: IntMin
                if ALL { f.charge()?; }
                let r4: i64 = i64::min(r5, r6);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 12: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_n(4)?; }
                // node 11: IntRem
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_rem(r9, r10);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 7: IntSub
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_sub(r4, r7);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 15: FloatFloor
                if ALL { f.charge()?; }
                let r12: i64 = rt::floor_to_int(1e-7);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 17: get "p.float"
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: Eq
                if ALL { f.charge()?; }
                let r13: bool = r14 == 0.0;
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                // node 14: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r13;
                f.direct_call();
                let r11: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(6)?; }
                // node 6: IntMul
                if ALL { f.charge()?; }
                let r2: i64 = i64::wrapping_mul(r3, r11);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 31: Int to Float
                if ALL { f.charge()?; }
                let r42: f64 = rt::widen(r2);
                if ALL {
                    f.set(Reg(42), Value::Float(r42));
                }
                // node 31: Make Vec4
                if ALL { f.charge()?; }
                let r28: Vec4 = Vec4::new(r18 as f32, 0.0, 0.0, r42 as f32);
                if ALL {
                    f.set(Reg(28), Value::Vec4(r28));
                }
                // node 30: Break Vec4
                if ALL { f.charge()?; }
                let r24: f64 = f64::from(r28.x);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(r28.y);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: f64 = f64::from(r28.z);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = f64::from(r28.w);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 23: Vec2Scale
                if ALL { f.charge()?; }
                let r15: Vec2 = r16 * r25 as f32;
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                // node 22: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Vec2(r15)).map_err(|e| rt::at_node(22, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 32.
                // node 32: set variable "v0"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                f.store_var(0, f0_v).map_err(|e| rt::at_node(32, e))?;
                if !ALL { f.charge_end(2, BlockId(8))?; }
                // node 32: Copy
                if ALL { f.charge()?; }
                let f0_e = f.entity(Reg(0));
                let r29: Option<Entity> = f0_e;
                if ALL {
                    f.set(Reg(29), Value::Entity(r29));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            9 => {
                if !ALL { f.charge_n(2)?; }
                // Block 9, from node 33.
                // node 34: FloatRound
                if ALL { f.charge()?; }
                let r30: i64 = rt::round_to_int(1.0);
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 33: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Int(r30)).map_err(|e| rt::at_node(33, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
