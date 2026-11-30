//! Graph `rand_067` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc66f307f0f464e80`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_067`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_067", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc66f307f0f464e80;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::new(-1.0, -1.0, 2.0)),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .variable("v3", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .gate(14, false)
        .host_items(&["p.transform", "p.quat", "p.vec3", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .block(15)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 10: get "p.quat"
                f.charge()?;
                let r6: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                // node 11: get "p.vec3"
                f.charge()?;
                let r7: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                if !ALL { f.charge_n(5)?; }
                // node 9: QuatRotate
                if ALL { f.charge()?; }
                let r5: Vec3 = r6.rotate(r7);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 12: variable "v3"
                if ALL { f.charge()?; }
                let r8: Quat = f.var_as(3, rt::quat_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                // node 8: Make Transform
                if ALL { f.charge()?; }
                let r4: Transform = Transform { translation: r5, rotation: r8, scale: Vec3::new(-1.0, -1.0, 2.0) };
                if ALL {
                    f.set(Reg(4), Value::Transform(r4));
                }
                // node 7: TransformInverse
                if ALL { f.charge()?; }
                let r3: Transform = r4.inverse();
                if ALL {
                    f.set(Reg(3), Value::Transform(r3));
                }
                // node 6: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 13.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(0)), Some(BlockId(2)), Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 14.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 14.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 14.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 14.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 15.
                // node 19: get "p.vec2"
                f.charge()?;
                let r12: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(12), Value::Vec2(r12));
                }
                if !ALL { f.charge_n(5)?; }
                // node 18: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r17: f64 = f1_f;
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 18: Vec2Scale
                if ALL { f.charge()?; }
                let r11: Vec2 = r12 * r17 as f32;
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                // node 20: variable "v1"
                if ALL { f.charge()?; }
                let r13: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(20, e))?;
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 17: Vec2Scale
                if ALL { f.charge()?; }
                let r10: Vec2 = r11 * r13 as f32;
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                // node 22: get "p.vec2"
                if ALL { f.charge()?; }
                let r15: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                if !ALL { f.charge_n(3)?; }
                // node 21: Vec2Add
                if ALL { f.charge()?; }
                let r14: Vec2 = r10 + r15;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 16: Vec2Add
                if ALL { f.charge()?; }
                let r9: Vec2 = r10 + r14;
                if ALL {
                    f.set(Reg(9), Value::Vec2(r9));
                }
                // node 15: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Vec2(r9)).map_err(|e| rt::at_node(15, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
