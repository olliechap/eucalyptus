//! Graph `rand_003` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4ea3a8e39f6560d0`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_003`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_003", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4ea3a8e39f6560d0;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Transform(Transform { translation: Vec3::new(0.125, -3.25, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(2.0, 2.0, -1.0) }),
            Value::Float(0.0),
            Value::Vec4(Vec4::new(2.0, 1.0, 1.0, 0.0)),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
        ])
        .variable("v0", PinType::Float, Value::Float(-3.75))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .gate(21, false)
        .host_items(&["p.vec3", "p.quat", "probe::place", "p.vec2", "p.vec4", "fx.note", "p.entity"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(16)
        .block(17)
        .block(20)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .block(22)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                f.end_block(BlockId(0));
                f.charge()?;
                if false { return Ok(None) } else { BlockId(1) }
            }
            1 => {
                // Block 1, from node 4.
                // node 8: get "p.vec3"
                f.charge()?;
                let r6: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 9: get "p.quat"
                f.charge()?;
                let r7: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(7), Value::Quat(r7));
                }
                // node 10: get "p.vec3"
                f.charge()?;
                let r8: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 7: Make Transform
                if ALL { f.charge()?; }
                let r5: Transform = Transform { translation: r6, rotation: r7, scale: r8 };
                if ALL {
                    f.set(Reg(5), Value::Transform(r5));
                }
                // node 6: TransformInverse
                if ALL { f.charge()?; }
                let r4: Transform = r5.inverse();
                if ALL {
                    f.set(Reg(4), Value::Transform(r4));
                }
                // node 13: get "p.vec2"
                if ALL { f.charge()?; }
                let r11: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                if !ALL { f.charge_n(3)?; }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r20: f64 = f1_f;
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 12: Vec2Scale
                if ALL { f.charge()?; }
                let r10: Vec2 = r11 * r20 as f32;
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                // node 15: get "p.vec4"
                if ALL { f.charge()?; }
                let r13: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(13), Value::Vec4(r13));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: Vec4Add
                if ALL { f.charge()?; }
                let r12: Vec4 = Vec4::new(2.0, 1.0, 1.0, 0.0) + r13;
                if ALL {
                    f.set(Reg(12), Value::Vec4(r12));
                }
                // node 11: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = Transform { translation: Vec3::new(0.125, -3.25, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(2.0, 2.0, -1.0) };
                let a1 = r10;
                let a2 = r12;
                let f0_f = f.float(Reg(0));
                let a3 = f0_f;
                f.direct_call();
                let r9: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(9), Value::Transform(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 5: TransformMul
                if ALL { f.charge()?; }
                let r3: Transform = r4.mul_transform(&r9);
                if ALL {
                    f.set(Reg(3), Value::Transform(r3));
                }
                // node 4: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Transform(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // node 4: Copy
                if ALL { f.charge()?; }
                let r2: Transform = r3;
                if ALL {
                    f.set(Reg(2), Value::Transform(r2));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            2 => {
                // Block 2, from node 16.
                // node 16: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 17.
                // node 18: get "p.entity"
                if ALL { f.charge()?; }
                let r14: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: QuatToEuler
                if ALL { f.charge()?; }
                let r15: Vec3 = rt::quat_to_euler(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 });
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 17: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(5, &[Value::Entity(r14), Value::Vec3(r15)], None).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 20.
                // node 20: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(7))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 7, from node 21.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Close, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 21.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 21.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 21.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 22.
                // node 23: get "p.entity"
                f.charge()?;
                let r16: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                // node 24: get "p.vec3"
                f.charge()?;
                let r17: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 22: call "fx.note"
                f.charge()?;
                f.host_call(5, &[Value::Entity(r16), Value::Vec3(r17)], None).map_err(|e| rt::at_node(22, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
