//! Graph `rand_129` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd86c161616ce9677`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_129`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_129", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd86c161616ce9677;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .host_items(&["p.entity", "p.bool", "probe::pick", "fx.count", "p.vec2", "p.vec3", "fx.pick", "p.transform", "p.float"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(15)
        .block(16)
        .block(18)
        .block(19)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 5: set "p.entity"
            f.charge()?;
            let f2_v = f.get(Reg(2));
            f.host_set(0, f2_v).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 8: get "p.entity"
            if ALL { f.charge()?; }
            let r4: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(4), Value::Entity(r4));
            }
            // node 11: get "p.entity"
            f.charge()?;
            let r7: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(7), Value::Entity(r7));
            }
            // node 12: get "p.entity"
            f.charge()?;
            let r8: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(8), Value::Entity(r8));
            }
            // node 10: call "probe::pick", directly
            f.charge()?;
            let a0 = r7;
            let a1 = r8;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
            let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(6), Value::Entity(r6));
            }
            // node 14: get "p.entity"
            f.charge()?;
            let r10: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(10), Value::Entity(r10));
            }
            // node 13: call "probe::pick", directly
            f.charge()?;
            let a0 = r10;
            let a1 = None;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
            let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(9), Value::Entity(r9));
            }
            // node 9: call "probe::pick", directly
            f.charge()?;
            let a0 = r6;
            let a1 = r9;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
            let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(5), Value::Entity(r5));
            }
            if !ALL { f.charge_n(2)?; }
            // node 7: EntityEq
            if ALL { f.charge()?; }
            let r3: bool = Value::Entity(r4) == Value::Entity(r5);
            if ALL {
                f.set(Reg(3), Value::Bool(r3));
            }
            // node 6: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(1, Value::Bool(r3)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 15.
            // node 15: call "fx.count"
            if ALL { f.charge()?; }
            let r11: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(11), Value::Int(r11));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 16.
            // node 17: get "p.vec2"
            if ALL { f.charge()?; }
            let r12: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(12), Value::Vec2(r12));
            }
            // node 16: set "p.vec2"
            f.charge()?;
            f.host_set(4, Value::Vec2(r12)).map_err(|e| rt::at_node(16, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 18.
            // node 18: emit "e2"
            if ALL { f.charge()?; }
            f.emit(0).map_err(|e| rt::at_node(18, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 19.
            // node 8: get "p.entity"
            if ALL { f.charge()?; }
            let r4: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(4), Value::Entity(r4));
            }
            // node 11: get "p.entity"
            f.charge()?;
            let r7: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(7), Value::Entity(r7));
            }
            // node 12: get "p.entity"
            f.charge()?;
            let r8: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(8), Value::Entity(r8));
            }
            // node 10: call "probe::pick", directly
            f.charge()?;
            let a0 = r7;
            let a1 = r8;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
            let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(6), Value::Entity(r6));
            }
            // node 14: get "p.entity"
            f.charge()?;
            let r10: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(10), Value::Entity(r10));
            }
            // node 13: call "probe::pick", directly
            f.charge()?;
            let a0 = r10;
            let a1 = None;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
            let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(9), Value::Entity(r9));
            }
            // node 9: call "probe::pick", directly
            f.charge()?;
            let a0 = r6;
            let a1 = r9;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
            let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(5), Value::Entity(r5));
            }
            if !ALL { f.charge_n(2)?; }
            // node 7: EntityEq
            if ALL { f.charge()?; }
            let r3: bool = Value::Entity(r4) == Value::Entity(r5);
            if ALL {
                f.set(Reg(3), Value::Bool(r3));
            }
            // node 23: get "p.transform"
            if ALL { f.charge()?; }
            let r16: Transform = rt::transform_of(&f.host_value(7, PinType::Transform).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(16), Value::Transform(r16));
            }
            if !ALL { f.charge_n(2)?; }
            // node 22: TransformInverse
            if ALL { f.charge()?; }
            let r15: Transform = r16.inverse();
            if ALL {
                f.set(Reg(15), Value::Transform(r15));
            }
            // node 24: get "p.vec3"
            if ALL { f.charge()?; }
            let r17: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
            if ALL {
                f.set(Reg(17), Value::Vec3(r17));
            }
            if !ALL { f.charge_n(2)?; }
            // node 21: TransformPoint
            if ALL { f.charge()?; }
            let r14: Vec3 = r15.transform_point(r17);
            if ALL {
                f.set(Reg(14), Value::Vec3(r14));
            }
            // node 27: get "p.vec3"
            if ALL { f.charge()?; }
            let r20: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(20), Value::Vec3(r20));
            }
            // node 28: get "p.float"
            f.charge()?;
            let r21: f64 = rt::float_of(&f.host_value(8, PinType::Float).map_err(|e| rt::at_node(28, e))?);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            if !ALL { f.charge_n(2)?; }
            // node 26: QuatFromAxisAngle
            if ALL { f.charge()?; }
            let r19: Quat = rt::quat_from_axis_angle(r20, r21 as f32);
            if ALL {
                f.set(Reg(19), Value::Quat(r19));
            }
            // node 29: get "p.vec3"
            if ALL { f.charge()?; }
            let r22: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(29, e))?);
            if ALL {
                f.set(Reg(22), Value::Vec3(r22));
            }
            if !ALL { f.charge_n(2)?; }
            // node 25: QuatRotate
            if ALL { f.charge()?; }
            let r18: Vec3 = r19.rotate(r22);
            if ALL {
                f.set(Reg(18), Value::Vec3(r18));
            }
            // node 20: call "fx.pick"
            if ALL { f.charge()?; }
            let r13: Vec3 = rt::vec3_of(&f.host_call_value(6, &[Value::Bool(r3), Value::Vec3(r14), Value::Vec3(r18)], PinType::Vec3).map_err(|e| rt::at_node(20, e))?);
            if ALL {
                f.set(Reg(13), Value::Vec3(r13));
            }
            // node 19: set "p.vec3"
            f.charge()?;
            f.host_set(5, Value::Vec3(r13)).map_err(|e| rt::at_node(19, e))?;
            f.end_block(BlockId(5));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
