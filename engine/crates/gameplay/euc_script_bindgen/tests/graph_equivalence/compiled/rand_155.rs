//! Graph `rand_155` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x9eaf992d289d57c3`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_155`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_155", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x9eaf992d289d57c3;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Entity(None),
            Value::Bool(true),
            Value::Float(-3.75),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .do_once(4, false)
        .host_items(&["p.quat", "fx.note", "fx.pick", "p.vec3", "p.transform", "p.vec4", "p.float"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(4)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(4)
        .block(4)
        .block(5)
        .block(6)
        .block(7)
        .block(17)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::EmitEvents)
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
                // node 5: set "p.quat"
                f.charge()?;
                f.host_set(0, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 6.
                // node 6: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 7.
                // node 10: get "p.vec3"
                f.charge()?;
                let r3: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                if !ALL { f.charge_n(6)?; }
                // node 12: time
                if ALL { f.charge()?; }
                let r5: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: i64 = f.tick();
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 13: time
                if ALL { f.charge()?; }
                let r7: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: i64 = f.tick();
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 14: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 11: FloatClamp
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_clamp(r5, r7, r9);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 9: Vec3Scale
                if ALL { f.charge()?; }
                let r2: Vec3 = r3 * r4 as f32;
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                // node 16: get "p.transform"
                if ALL { f.charge()?; }
                let r14: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 15: Break Transform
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
                // node 8: call "fx.pick"
                if ALL { f.charge()?; }
                let r1: Vec3 = rt::vec3_of(&f.host_call_value(2, &[Value::Bool(true), Value::Vec3(r2), Value::Vec3(r13)], PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(1), Value::Vec3(r1));
                }
                // node 7: call "fx.note"
                f.charge()?;
                f.host_call(1, &[Value::Entity(None), Value::Vec3(r1)], None).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 17.
                // node 21: get "p.float"
                if ALL { f.charge()?; }
                let r18: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 22: get "p.float"
                f.charge()?;
                let r19: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                if !ALL { f.charge_n(6)?; }
                // node 23: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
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
                // node 20: Make Vec4
                if ALL { f.charge()?; }
                let r17: Vec4 = Vec4::new(r18 as f32, r19 as f32, r20 as f32, r22 as f32);
                if ALL {
                    f.set(Reg(17), Value::Vec4(r17));
                }
                // node 19: Vec4Sub
                if ALL { f.charge()?; }
                let r16: Vec4 = r17 - r17;
                if ALL {
                    f.set(Reg(16), Value::Vec4(r16));
                }
                // node 18: Vec4Scale
                if ALL { f.charge()?; }
                let r15: Vec4 = r16 * -3.75;
                if ALL {
                    f.set(Reg(15), Value::Vec4(r15));
                }
                // node 17: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Vec4(r15)).map_err(|e| rt::at_node(17, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
