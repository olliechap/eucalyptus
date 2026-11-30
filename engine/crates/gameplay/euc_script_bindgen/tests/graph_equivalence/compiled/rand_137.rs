//! Graph `rand_137` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x59e92070480f3972`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_137`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_137", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x59e92070480f3972;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 0.5, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 0.5, -1.0) }))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .do_once(15, true)
        .do_once(19, true)
        .host_items(&["fx.count", "p.float", "p.vec2", "p.bool", "probe::twice", "p.vec3", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(5)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(15)
        .block(15)
        .block(16)
        .block(18)
        .block(19)
        .block(19)
        .block(20)
        .block(23)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: call "fx.count"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 10: get "p.float"
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(3)?; }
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
                // node 9: Make Vec2
                if ALL { f.charge()?; }
                let r6: Vec2 = Vec2::new(r7 as f32, r8 as f32);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                // node 13: get "p.vec2"
                if ALL { f.charge()?; }
                let r11: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                // node 14: get "p.float"
                f.charge()?;
                let r12: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_end(4, BlockId(1))?; }
                // node 12: Vec2Scale
                if ALL { f.charge()?; }
                let r10: Vec2 = r11 * r12 as f32;
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                // node 8: Vec2Dot
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r6.dot(r10));
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 7: Ge
                if ALL { f.charge()?; }
                let r4: bool = r5 >= r12;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r4 { BlockId(2) } else { BlockId(4) }
            }
            2 => {
                // Block 2, from node 15.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 15.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(0, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 16.
                // node 17: get "p.bool"
                f.charge()?;
                let r13: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                if r13 { return Ok(None) } else { return Ok(None) }
            }
            5 => {
                // Block 5, from node 18.
                // node 18: call "probe::twice"
                f.charge()?;
                let r14: i64 = rt::int_of(&f.host_call_value(4, &[], PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 19.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.do_once(1, false, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 19.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 20.
                // node 22: get "p.transform"
                f.charge()?;
                let r18: Transform = rt::transform_of(&f.host_value(6, PinType::Transform).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(18), Value::Transform(r18));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: Break Transform
                if ALL { f.charge()?; }
                let r15: Vec3 = r18.translation;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                let r16: Quat = r18.rotation;
                if ALL {
                    f.set(Reg(16), Value::Quat(r16));
                }
                let r17: Vec3 = r18.scale;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 20: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Vec3(r17)).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 23.
                // node 13: get "p.vec2"
                if ALL { f.charge()?; }
                let r11: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                // node 14: get "p.float"
                f.charge()?;
                let r12: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_n(2)?; }
                // node 12: Vec2Scale
                if ALL { f.charge()?; }
                let r10: Vec2 = r11 * r12 as f32;
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                // node 26: get "p.vec2"
                if ALL { f.charge()?; }
                let r21: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                // node 27: get "p.vec2"
                f.charge()?;
                let r22: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec2(r22));
                }
                if !ALL { f.charge_n(3)?; }
                // node 25: Vec2Add
                if ALL { f.charge()?; }
                let r20: Vec2 = r21 + r22;
                if ALL {
                    f.set(Reg(20), Value::Vec2(r20));
                }
                // node 24: Vec2Sub
                if ALL { f.charge()?; }
                let r19: Vec2 = r10 - r20;
                if ALL {
                    f.set(Reg(19), Value::Vec2(r19));
                }
                // node 23: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec2(r19)).map_err(|e| rt::at_node(23, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
