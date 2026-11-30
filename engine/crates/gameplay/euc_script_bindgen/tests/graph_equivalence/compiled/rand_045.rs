//! Graph `rand_045` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbf5a3ba3ab3c0b66`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_045`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_045", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbf5a3ba3ab3c0b66;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(300))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-3.25, 10.0, 1.0, 10.0)))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(1.0, 0.125, 0.5, 1.0)))
        .variable("v3", PinType::Entity, Value::Entity(None))
        .delay(32)
        .host_items(&["probe::scaled", "p.quat", "p.vec4", "p.vec2", "probe::pick", "probe::poke", "p.float", "p.int"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(10)
        .block(24)
        .block(25)
        .block(30)
        .block(31)
        .delay_block(32, 0, Some(BlockId(7)))
        .block(34)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 4.
                // node 7: FloatRound
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r4: i64 = rt::round_to_int(f0_f);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 9: get "p.quat"
                if ALL { f.charge()?; }
                let r9: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(9), Value::Quat(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: Break Quat
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 6: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r6;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r3: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 5: Eq
                if ALL { f.charge()?; }
                let r2: bool = f0_f == r3;
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                if r2 { return Ok(None) } else { BlockId(0) }
            }
            1 => {
                if !ALL { f.charge_n(5)?; }
                // Block 1, from node 10.
                // node 14: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 15: variable "v0"
                if ALL { f.charge()?; }
                let r15: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 13: IntMax
                if ALL { f.charge()?; }
                let r12: i64 = i64::max(r14, r15);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let r34: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 17: get "p.vec2"
                if ALL { f.charge()?; }
                let r18: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: Break Vec2
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r18.x);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r18.y);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 19: get "p.vec2"
                if ALL { f.charge()?; }
                let r20: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec2(r20));
                }
                // node 20: get "p.vec2"
                f.charge()?;
                let r21: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                if !ALL { f.charge_n(2)?; }
                // node 18: Vec2Dot
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r20.dot(r21));
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 22: get "p.vec4"
                if ALL { f.charge()?; }
                let r26: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(26), Value::Vec4(r26));
                }
                if !ALL { f.charge_n(5)?; }
                // node 21: Break Vec4
                if ALL { f.charge()?; }
                let r22: f64 = f64::from(r26.x);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r26.y);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(r26.z);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(r26.w);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 12: Make Vec4
                if ALL { f.charge()?; }
                let r11: Vec4 = Vec4::new(r34 as f32, r17 as f32, r19 as f32, r25 as f32);
                if ALL {
                    f.set(Reg(11), Value::Vec4(r11));
                }
                // node 23: variable "v1"
                if ALL { f.charge()?; }
                let r27: Vec4 = f.var_as(1, rt::vec4_of).map_err(|e| rt::at_node(23, e))?;
                if ALL {
                    f.set(Reg(27), Value::Vec4(r27));
                }
                // node 11: Vec4Sub
                if ALL { f.charge()?; }
                let r10: Vec4 = r11 - r27;
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                // node 10: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec4(r10)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 24.
                // node 20: get "p.vec2"
                if ALL { f.charge()?; }
                let r21: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                // node 24: set "p.vec2"
                f.charge()?;
                f.host_set(3, Value::Vec2(r21)).map_err(|e| rt::at_node(24, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 25.
                // node 27: variable "v3"
                if ALL { f.charge()?; }
                let r30: Option<Entity> = f.var_as(3, rt::entity_of).map_err(|e| rt::at_node(27, e))?;
                if ALL {
                    f.set(Reg(30), Value::Entity(r30));
                }
                // node 29: variable "v3"
                if ALL { f.charge()?; }
                let r32: Option<Entity> = f.var_as(3, rt::entity_of).map_err(|e| rt::at_node(29, e))?;
                if ALL {
                    f.set(Reg(32), Value::Entity(r32));
                }
                // node 28: call "probe::pick", directly
                if ALL { f.charge()?; }
                let a0 = r30;
                let a1 = r32;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(28, rt::arg_failed("probe::pick", "b", e)))?;
                let r31: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(31), Value::Entity(r31));
                }
                // node 26: call "probe::pick", directly
                f.charge()?;
                let a0 = r30;
                let a1 = r31;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(26, rt::arg_failed("probe::pick", "b", e)))?;
                let r29: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(29), Value::Entity(r29));
                }
                // node 25: set variable "v3"
                f.charge()?;
                f.store_var(3, Value::Entity(r29)).map_err(|e| rt::at_node(25, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 25: Copy
                if ALL { f.charge()?; }
                let r28: Option<Entity> = r29;
                if ALL {
                    f.set(Reg(28), Value::Entity(r28));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            4 => {
                // Block 4, from node 30.
                // node 30: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 31.
                // node 9: get "p.quat"
                if ALL { f.charge()?; }
                let r9: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(9), Value::Quat(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: Break Quat
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 31: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Float(r6)).map_err(|e| rt::at_node(31, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 32.
                // node 33: get "p.int"
                if ALL { f.charge()?; }
                let r33: i64 = rt::int_of(&f.host_value(7, PinType::Int).map_err(|e| rt::at_node(33, e))?);
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                match f.delay(0, r33, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 34.
                // node 34: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(34, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
