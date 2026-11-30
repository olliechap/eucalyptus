//! Graph `rand_181` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa043a7d08af5b87b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_181`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_181", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa043a7d08af5b87b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(13),
            Value::Float(0.0),
            Value::Int(2147483648),
            Value::Int(2147483648),
            Value::Int(-5),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .delay(24)
        .host_items(&["p.int", "p.vec2", "p.float", "p.bool", "probe::ratio", "probe::id"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(16)
        .block(18)
        .delay_block(24, 0, Some(BlockId(5)))
        .block(25)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(5, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(1)
            }
            1 => {
                if !ALL { f.charge_n(6)?; }
                // Block 1, from node 6.
                // node 10: variable "v0"
                if ALL { f.charge()?; }
                let r11: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r41: f64 = f1_f;
                if ALL {
                    f.set(Reg(41), Value::Float(r41));
                }
                // node 9: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r11, r41 as f32);
                let r8: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                let r9: f64 = wind.1;
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = wind.2;
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 11: BreakVec3
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r8.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r8.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r8.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 8: Vec3Scale
                if ALL { f.charge()?; }
                let r7: Vec3 = r8 * r12 as f32;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 14: get "p.int"
                if ALL { f.charge()?; }
                let r17: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                if !ALL { f.charge_n(6)?; }
                // node 15: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 13: IntDiv
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_div(r17, r19);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 12: IntMul
                if ALL { f.charge()?; }
                let r15: i64 = i64::wrapping_mul(13, r16);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 7: Int to Float
                if ALL { f.charge()?; }
                let r43: f64 = rt::widen(r15);
                if ALL {
                    f.set(Reg(43), Value::Float(r43));
                }
                // node 7: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r7, r43 as f32);
                let r4: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                let r5: f64 = wind.1;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = wind.2;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 6: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec3(r4)).map_err(|e| rt::at_node(6, e))?;
                // node 6: Copy
                f.charge()?;
                let r3: Vec3 = r4;
                f.set(Reg(3), Value::Vec3(r3));
                if !ALL { f.charge_over(4, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 16.
                // node 15: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 17: IntSub
                if ALL { f.charge()?; }
                let r20: i64 = i64::wrapping_sub(2147483648, r19);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 16: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Int(r20)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 18.
                // node 22: variable "v1"
                if ALL { f.charge()?; }
                let r24: Vec2 = f.var_as(1, rt::vec2_of).map_err(|e| rt::at_node(22, e))?;
                if ALL {
                    f.set(Reg(24), Value::Vec2(r24));
                }
                // node 23: get "p.float"
                if ALL { f.charge()?; }
                let r25: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                if !ALL { f.charge_n(4)?; }
                // node 21: Vec2Scale
                if ALL { f.charge()?; }
                let r23: Vec2 = r24 * r25 as f32;
                if ALL {
                    f.set(Reg(23), Value::Vec2(r23));
                }
                // node 20: Vec2Add
                if ALL { f.charge()?; }
                let r22: Vec2 = r23 + r24;
                if ALL {
                    f.set(Reg(22), Value::Vec2(r22));
                }
                // node 19: Vec2Sub
                if ALL { f.charge()?; }
                let r21: Vec2 = r22 - r22;
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                // node 18: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Vec2(r21)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3)), (1, BlockId(4))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 24.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(0, 2147483648, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_n(2)?; }
                // Block 5, from node 25.
                // node 29: time
                if ALL { f.charge()?; }
                let r29: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                let r30: i64 = f.tick();
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 30: get "p.bool"
                if ALL { f.charge()?; }
                let r31: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(31), Value::Bool(r31));
                }
                // node 28: call "probe::id", directly
                f.charge()?;
                let a0 = r30;
                let a1 = r31;
                f.direct_call();
                let r28: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                if !ALL { f.charge_n(3)?; }
                // node 32: time
                if ALL { f.charge()?; }
                let r33: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                let r34: i64 = f.tick();
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                // node 31: IntRem
                if ALL { f.charge()?; }
                let r32: i64 = rt::int_rem(-5, r34);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                // node 27: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r28;
                let a1 = r32;
                f.direct_call();
                let r27: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(27, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                if !ALL { f.charge_n(5)?; }
                // node 35: time
                if ALL { f.charge()?; }
                let r39: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                let r40: i64 = f.tick();
                if ALL {
                    f.set(Reg(40), Value::Int(r40));
                }
                // node 34: Vec3Scale
                if ALL { f.charge()?; }
                let f3_v3 = f.vec3(Reg(3));
                let r38: Vec3 = f3_v3 * r39 as f32;
                if ALL {
                    f.set(Reg(38), Value::Vec3(r38));
                }
                // node 33: BreakVec3
                if ALL { f.charge()?; }
                let r35: f64 = f64::from(r38.x);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                let r36: f64 = f64::from(r38.y);
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                let r37: f64 = f64::from(r38.z);
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                // node 26: Lt
                if ALL { f.charge()?; }
                let r26: bool = r27 < r35;
                if ALL {
                    f.set(Reg(26), Value::Bool(r26));
                }
                // node 25: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Bool(r26)).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
