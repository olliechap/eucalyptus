//! Graph `rand_007` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x769acfeeaf679c36`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_007`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_007", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x769acfeeaf679c36;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::new(-1.0, 0.125)),
            Value::Float(-42.125),
            Value::Float(0.0),
            Value::Float(2.25),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .host_items(&["p.vec2", "p.vec4", "p.vec3", "fx.pick", "p.bool", "p.quat"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(1)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(14)
        .block(25)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 7: set "p.vec2"
                f.charge()?;
                f.host_set(0, Value::Vec2(Vec2::new(-1.0, 0.125))).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 8.
                // node 12: get "p.vec4"
                f.charge()?;
                let r9: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                // node 13: get "p.vec4"
                f.charge()?;
                let r10: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                if !ALL { f.charge_end(4, BlockId(1))?; }
                // node 11: Vec4Sub
                if ALL { f.charge()?; }
                let r8: Vec4 = r9 - r10;
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 10: Break Vec4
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
                // node 9: Ne
                if ALL { f.charge()?; }
                let r3: bool = -42.125 != r4;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r3 { BlockId(2) } else { return Ok(None) }
            }
            2 => {
                // Block 2, from node 14.
                // node 18: get "p.bool"
                f.charge()?;
                let r16: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                // node 19: get "p.vec3"
                f.charge()?;
                let r17: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 20: get "p.vec3"
                f.charge()?;
                let r18: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 17: call "fx.pick"
                f.charge()?;
                let r15: Vec3 = rt::vec3_of(&f.host_call_value(3, &[Value::Bool(r16), Value::Vec3(r17), Value::Vec3(r18)], PinType::Vec3).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 21: Int to Float
                if ALL { f.charge()?; }
                let r28: f64 = rt::widen(r21);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 21: Make Quat
                if ALL { f.charge()?; }
                let r19: Quat = rt::quat_make(0.0, 2.25, r20 as f32, r28 as f32);
                if ALL {
                    f.set(Reg(19), Value::Quat(r19));
                }
                // node 24: get "p.quat"
                if ALL { f.charge()?; }
                let r23: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                if !ALL { f.charge_n(4)?; }
                // node 23: QuatToEuler
                if ALL { f.charge()?; }
                let r22: Vec3 = rt::quat_to_euler(r23);
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                // node 16: Make Transform
                if ALL { f.charge()?; }
                let r14: Transform = Transform { translation: r15, rotation: r19, scale: r22 };
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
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
                // node 14: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec3(r13)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 25.
                // node 25: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
