//! Graph `rand_110` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xffe39bf62d423e82`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_110`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_110", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xffe39bf62d423e82;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(true),
            Value::Transform(Transform::IDENTITY),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(1.0, 2.0, 2.0, 10.0)))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(10.0, 2.0)))
        .host_items(&["fx.fail", "p.vec2", "p.quat", "p.transform", "probe::twice", "fx.note", "probe::pick", "p.entity", "p.float", "p.vec3"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .block(4)
        .block(9)
        .block(10)
        .block(11)
        .block(14)
        .block(15)
        .block(20)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 8: get "p.vec2"
                f.charge()?;
                let r7: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec2(r7));
                }
                if !ALL { f.charge_n(4)?; }
                // node 7: Break Vec2
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r7.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r7.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 6: FloatAbs
                if ALL { f.charge()?; }
                let r4: f64 = f64::abs(r5);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 5: FloatFloor
                if ALL { f.charge()?; }
                let r3: i64 = rt::floor_to_int(r4);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 4: call "fx.fail"
                if ALL { f.charge()?; }
                let r2: i64 = rt::int_of(&f.host_call_value(0, &[Value::Int(r3)], PinType::Int).map_err(|e| rt::at_node(4, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 9.
                f.end_block(BlockId(1));
                f.charge()?;
                if true { BlockId(2) } else { return Ok(None) }
            }
            2 => {
                // Block 2, from node 10.
                // node 10: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 11.
                // node 13: get "p.transform"
                f.charge()?;
                let r11: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 12: Break Transform
                if ALL { f.charge()?; }
                let r8: Vec3 = r11.translation;
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                let r9: Quat = r11.rotation;
                if ALL {
                    f.set(Reg(9), Value::Quat(r9));
                }
                let r10: Vec3 = r11.scale;
                if ALL {
                    f.set(Reg(10), Value::Vec3(r10));
                }
                // node 11: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Quat(r9)).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 14.
                // node 14: call "probe::twice"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_call_value(4, &[], PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 15.
                // node 17: get "p.entity"
                if ALL { f.charge()?; }
                let r14: Option<Entity> = rt::entity_of(&f.host_value(7, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                // node 16: call "probe::pick", directly
                f.charge()?;
                let a0 = r14;
                let a1 = r14;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
                let r13: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(13), Value::Entity(r13));
                }
                if !ALL { f.charge_n(3)?; }
                // node 19: TransformInverse
                if ALL { f.charge()?; }
                let r18: Transform = Transform::IDENTITY.inverse();
                if ALL {
                    f.set(Reg(18), Value::Transform(r18));
                }
                // node 18: Break Transform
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
                // node 15: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(5, &[Value::Entity(r13), Value::Vec3(r17)], None).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 20.
                // node 23: get "p.vec3"
                if ALL { f.charge()?; }
                let r24: Vec3 = rt::vec3_of(&f.host_value(9, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(24), Value::Vec3(r24));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: QuatFromEuler
                if ALL { f.charge()?; }
                let r23: Quat = rt::quat_from_euler(r24);
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                // node 21: Break Quat
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r23.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r23.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(r23.z);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r23.w);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 20: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(8, Value::Float(r19)).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
