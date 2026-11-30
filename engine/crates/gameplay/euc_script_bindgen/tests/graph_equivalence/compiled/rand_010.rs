//! Graph `rand_010` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x900a5554127f72f0`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_010`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_010", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x900a5554127f72f0;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(true),
            Value::Vec2(Vec2::new(1.0, 1.0)),
            Value::Float(0.1),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.0, 10.0)))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v3", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .host_items(&["p.float", "p.int", "probe::ratio", "p.quat", "p.transform", "p.vec2", "probe::scaled", "p.vec3", "probe::poke"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(7)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(8)
        .block(16)
        .block(17)
        .block(20)
        .block(31)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                f.end_block(BlockId(0));
                f.charge()?;
                if true { BlockId(1) } else { BlockId(2) }
            }
            1 => {
                // Block 1, from node 7.
                // node 7: set variable "v2"
                f.charge()?;
                f.store_var(2, Value::Vec2(Vec2::new(1.0, 1.0))).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // node 7: Copy
                if ALL { f.charge()?; }
                let r3: Vec2 = Vec2::new(1.0, 1.0);
                if ALL {
                    f.set(Reg(3), Value::Vec2(r3));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            2 => {
                // Block 2, from node 8.
                // node 12: get "p.int"
                f.charge()?;
                let r7: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 13: get "p.int"
                f.charge()?;
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 11: IntMax
                if ALL { f.charge()?; }
                let r6: i64 = i64::max(r7, r8);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 10: Int to Float
                if ALL { f.charge()?; }
                let r34: f64 = rt::widen(r6);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 15: get "p.int"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 14: call "probe::ratio", directly
                f.charge()?;
                let a0 = 0;
                let a1 = r10;
                f.direct_call();
                let r9: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(14, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(3)?; }
                // node 10: FloatMax
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_max(r34, r9);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 9: FloatDiv
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_div(0.1, r5);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 8: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Float(r4)).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 16.
                // node 15: get "p.int"
                f.charge()?;
                let r10: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: Int to Float
                if ALL { f.charge()?; }
                let r36: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                // node 16: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Float(r36)).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 17.
                // node 19: get "p.transform"
                if ALL { f.charge()?; }
                let r14: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 18: Break Transform
                if ALL { f.charge()?; }
                let r11: Vec3 = r14.translation;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: Quat = r14.rotation;
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                let r13: Vec3 = r14.scale;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 17: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Quat(r12)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 20.
                // node 24: variable "v0"
                if ALL { f.charge()?; }
                let r19: Vec2 = f.var_as(0, rt::vec2_of).map_err(|e| rt::at_node(24, e))?;
                if ALL {
                    f.set(Reg(19), Value::Vec2(r19));
                }
                // node 25: get "p.vec2"
                if ALL { f.charge()?; }
                let r20: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec2(r20));
                }
                if !ALL { f.charge_n(2)?; }
                // node 23: Vec2Sub
                if ALL { f.charge()?; }
                let r18: Vec2 = r19 - r20;
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: Int to Float
                if ALL { f.charge()?; }
                let r37: f64 = rt::widen(r8);
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                // node 22: Vec2Scale
                if ALL { f.charge()?; }
                let r17: Vec2 = r18 * r37 as f32;
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                // node 12: get "p.int"
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 11: IntMax
                if ALL { f.charge()?; }
                let r6: i64 = i64::max(r7, r8);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 28: time
                if ALL { f.charge()?; }
                let r23: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: i64 = f.tick();
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 27: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let a0 = r6;
                let a1 = r23;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(27, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r22: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 30: get "p.vec3"
                f.charge()?;
                let r26: Vec3 = rt::vec3_of(&f.host_value(7, PinType::Vec3).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(26), Value::Vec3(r26));
                }
                if !ALL { f.charge_n(4)?; }
                // node 29: Vec3Dot
                if ALL { f.charge()?; }
                let r25: f64 = f64::from(r26.dot(Vec3::ZERO));
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 26: Make Vec2
                if ALL { f.charge()?; }
                let r21: Vec2 = Vec2::new(r22 as f32, r25 as f32);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                // node 21: Vec2Sub
                if ALL { f.charge()?; }
                let r16: Vec2 = r17 - r21;
                if ALL {
                    f.set(Reg(16), Value::Vec2(r16));
                }
                // node 20: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Vec2(r16)).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(5))])?; }
                // node 20: Copy
                if ALL { f.charge()?; }
                let r15: Vec2 = r16;
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 31.
                // node 31: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 32.
                // node 32: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(32, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 33.
                // node 35: variable "v3"
                if ALL { f.charge()?; }
                let r30: Transform = f.var_as(3, rt::transform_of).map_err(|e| rt::at_node(35, e))?;
                if ALL {
                    f.set(Reg(30), Value::Transform(r30));
                }
                // node 34: Break Transform
                if ALL { f.charge()?; }
                let r27: Vec3 = r30.translation;
                if ALL {
                    f.set(Reg(27), Value::Vec3(r27));
                }
                let r28: Quat = r30.rotation;
                if ALL {
                    f.set(Reg(28), Value::Quat(r28));
                }
                let r29: Vec3 = r30.scale;
                if ALL {
                    f.set(Reg(29), Value::Vec3(r29));
                }
                // node 33: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Quat(r28)).map_err(|e| rt::at_node(33, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
