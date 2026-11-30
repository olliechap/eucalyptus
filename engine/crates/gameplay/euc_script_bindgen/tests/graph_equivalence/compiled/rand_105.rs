//! Graph `rand_105` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7002a1f69c56b311`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_105`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_105", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7002a1f69c56b311;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(0.5, 2.0, -3.25)))
        .variable("v2", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .host_items(&["p.transform", "p.vec2", "p.vec4", "p.vec3", "fx.note", "p.entity", "probe::turn"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(1)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(7)
        .block(8)
        .block(17)
        .block(21)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 6: get "p.transform"
                f.charge()?;
                let r3: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(3), Value::Transform(r3));
                }
                // node 5: set "p.transform"
                f.charge()?;
                f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(5, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                // node 11: get "p.vec4"
                f.charge()?;
                let r9: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: Break Vec4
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
                // node 14: get "p.vec3"
                if ALL { f.charge()?; }
                let r14: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                if !ALL { f.charge_n(6)?; }
                // node 15: variable "v1"
                if ALL { f.charge()?; }
                let r15: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 13: Vec3Add
                if ALL { f.charge()?; }
                let r13: Vec3 = r14 + r15;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 16: Break Vec4
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 12: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r13, r16 as f32);
                let r10: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(10), Value::Vec3(r10));
                }
                let r11: f64 = wind.1;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = wind.2;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 9: Make Vec2
                if ALL { f.charge()?; }
                let r4: Vec2 = Vec2::new(r8 as f32, r11 as f32);
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                // node 8: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Vec2(r4)).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 17.
                // node 18: get "p.entity"
                f.charge()?;
                let r20: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(20), Value::Entity(r20));
                }
                if !ALL { f.charge_n(2)?; }
                // node 20: Break Transform
                if ALL { f.charge()?; }
                let r22: Vec3 = Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }.translation;
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                let r23: Quat = Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }.rotation;
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                let r24: Vec3 = Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }.scale;
                if ALL {
                    f.set(Reg(24), Value::Vec3(r24));
                }
                // node 19: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r23;
                let a1 = r22;
                f.direct_call();
                let r21: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(21), Value::Vec3(r21));
                }
                // node 17: call "fx.note"
                f.charge()?;
                f.host_call(4, &[Value::Entity(r20), Value::Vec3(r21)], None).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3)), (1, BlockId(4))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 21.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
