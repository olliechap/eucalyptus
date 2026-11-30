//! Graph `rand_014` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfaa32535417daaa0`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_014`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_014", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfaa32535417daaa0;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::new(0.5, 10.0)),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Int, Value::Int(5))
        .variable("v1", PinType::Int, Value::Int(1))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(2.0, 0.5)))
        .variable("v3", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, 0.5)))
        .host_items(&["fx.wrong", "p.vec2", "p.int", "fx.count", "p.vec3", "p.transform", "probe::tag", "probe::pick", "p.entity", "p.bool"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(6)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(7)), &[])
        .block(5)
        .block(6)
        .block(7)
        .block(13)
        .block(14)
        .block(17)
        .block(18)
        .block(19)
        .block(24)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(1)), Some(BlockId(2))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                // node 10: get "p.vec2"
                f.charge()?;
                let r6: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                if !ALL { f.charge_n(6)?; }
                // node 12: variable "v0"
                if ALL { f.charge()?; }
                let r8: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 11: Int to Float
                if ALL { f.charge()?; }
                let r27: f64 = rt::widen(r8);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 11: FloatMax
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_max(r27, 0.0);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 9: Vec2Scale
                if ALL { f.charge()?; }
                let r5: Vec2 = r6 * r7 as f32;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 8: Break Vec2
                if ALL { f.charge()?; }
                let r3: f64 = f64::from(r5.x);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: f64 = f64::from(r5.y);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 7: call "fx.wrong"
                if ALL { f.charge()?; }
                let r2: f64 = rt::float_of(&f.host_call_value(0, &[Value::Float(r3)], PinType::Float).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 13.
                // node 13: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 14.
                // node 16: Vec2Length
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(Vec2::new(0.5, 10.0).length());
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 15: FloatFloor
                if ALL { f.charge()?; }
                let r9: i64 = rt::floor_to_int(r10);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 14: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Int(r9)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 17.
                // node 10: get "p.vec2"
                if ALL { f.charge()?; }
                let r6: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                if !ALL { f.charge_n(5)?; }
                // node 12: variable "v0"
                if ALL { f.charge()?; }
                let r8: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 11: Int to Float
                if ALL { f.charge()?; }
                let r30: f64 = rt::widen(r8);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 11: FloatMax
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_max(r30, 0.0);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 9: Vec2Scale
                if ALL { f.charge()?; }
                let r5: Vec2 = r6 * r7 as f32;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 17: set variable "v3"
                if ALL { f.charge()?; }
                f.store_var(3, Value::Vec2(r5)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_end(2, BlockId(5))?; }
                // node 17: Copy
                if ALL { f.charge()?; }
                let r11: Vec2 = r5;
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            6 => {
                // Block 6, from node 18.
                // node 18: call "fx.count"
                f.charge()?;
                let r12: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 19.
                // node 23: get "p.transform"
                f.charge()?;
                let r18: Transform = rt::transform_of(&f.host_value(5, PinType::Transform).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(18), Value::Transform(r18));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: Break Transform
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
                // node 21: QuatFromEuler
                if ALL { f.charge()?; }
                let r14: Quat = rt::quat_from_euler(r17);
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                // node 20: QuatToEuler
                if ALL { f.charge()?; }
                let r13: Vec3 = rt::quat_to_euler(r14);
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 19: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec3(r13)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 24.
                // node 28: get "p.entity"
                if ALL { f.charge()?; }
                let r23: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(23), Value::Entity(r23));
                }
                // node 27: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let a1 = r23;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(27, rt::arg_failed("probe::pick", "b", e)))?;
                let r22: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(22), Value::Entity(r22));
                }
                // node 29: get "p.entity"
                f.charge()?;
                let r24: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(24), Value::Entity(r24));
                }
                // node 26: call "probe::pick", directly
                f.charge()?;
                let a0 = r22;
                let a1 = r24;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(26, rt::arg_failed("probe::pick", "b", e)))?;
                let r21: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(21), Value::Entity(r21));
                }
                // node 30: get "p.entity"
                f.charge()?;
                let r25: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(25), Value::Entity(r25));
                }
                // node 25: call "probe::pick", directly
                f.charge()?;
                let a0 = r21;
                let a1 = r25;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(25, rt::arg_failed("probe::pick", "b", e)))?;
                let r20: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(20), Value::Entity(r20));
                }
                // node 31: get "p.bool"
                f.charge()?;
                let r26: bool = rt::bool_of(&f.host_value(9, PinType::Bool).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(26), Value::Bool(r26));
                }
                // node 24: call "probe::tag", directly
                f.charge()?;
                let a0 = r20;
                let a1 = r26;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(24, rt::arg_failed("probe::tag", "e", e)))?;
                let r19: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
