//! Graph `rand_180` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xe8011e837f2f6207`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_180`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_180", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xe8011e837f2f6207;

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
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(-1.0),
            Value::Float(0.0),
            Value::Bool(true),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::new(-1.0, 0.0, 1.0, -3.25)),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, 0.5, 0.0), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(0.5, -1.0, 1.0) }))
        .gate(7, true)
        .host_items(&["probe::twice", "p.entity", "p.bool", "p.int", "probe::place", "p.transform", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(7)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .block(9)
        .block(11)
        .block(13)
        .block(16)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: call "probe::twice"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(6, e))?);
                f.set(Reg(3), Value::Int(r3));
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(4))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 4, from node 7.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 7.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 8.
                // node 8: set "p.entity"
                f.charge()?;
                f.host_set(1, Value::Entity(None)).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 9.
                // node 10: Le
                if ALL { f.charge()?; }
                let r4: bool = -1.0 <= 0.0;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                // node 9: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Bool(r4)).map_err(|e| rt::at_node(9, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                BlockId(5)
            }
            7 => {
                if !ALL { f.charge_end(2, BlockId(7))?; }
                // Block 7, from node 11.
                // node 12: BoolNot
                if ALL { f.charge()?; }
                let r5: bool = !true;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                if r5 { return Ok(None) } else { BlockId(8) }
            }
            8 => {
                // Block 8, from node 13.
                // node 15: get "p.int"
                f.charge()?;
                let r7: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: IntMax
                if ALL { f.charge()?; }
                let f3_i = f.int(Reg(3));
                let r6: i64 = i64::max(r7, f3_i);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 13: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Int(r6)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 16.
                // node 20: get "p.transform"
                if ALL { f.charge()?; }
                let r14: Transform = rt::transform_of(&f.host_value(5, PinType::Transform).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: Break Transform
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
                // node 22: get "p.vec3"
                if ALL { f.charge()?; }
                let r16: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                // node 23: get "p.vec3"
                f.charge()?;
                let r17: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 21: Vec3Sub
                if ALL { f.charge()?; }
                let r15: Vec3 = r16 - r17;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 18: Make Transform
                if ALL { f.charge()?; }
                let r10: Transform = Transform { translation: r11, rotation: r12, scale: r15 };
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                // node 24: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 17: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r10;
                let a1 = Vec2::ZERO;
                let a2 = Vec4::new(-1.0, 0.0, 1.0, -3.25);
                let a3 = r18;
                f.direct_call();
                let r9: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(9), Value::Transform(r9));
                }
                // node 16: set variable "v1"
                f.charge()?;
                f.store_var(1, Value::Transform(r9)).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_end(2, BlockId(9))?; }
                // node 16: Copy
                if ALL { f.charge()?; }
                let r8: Transform = r9;
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
