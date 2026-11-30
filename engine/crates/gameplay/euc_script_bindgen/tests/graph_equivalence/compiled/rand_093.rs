//! Graph `rand_093` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x77211ab9caf3f520`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_093`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_093", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x77211ab9caf3f520;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, -1.0, 0.125), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 1.0, 2.0) }))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .host_items(&["probe::tag", "p.entity", "p.float", "p.vec3", "p.quat", "p.transform", "probe::pick"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(2)), &[Reg(0)])
        .block(3)
        .block(7)
        .block(15)
        .block(17)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 3.
            // node 5: get "p.entity"
            f.charge()?;
            let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(3), Value::Entity(r3));
            }
            // node 6: get "p.entity"
            f.charge()?;
            let r4: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
            if ALL {
                f.set(Reg(4), Value::Entity(r4));
            }
            if !ALL { f.charge_n(2)?; }
            // node 4: EntityEq
            if ALL { f.charge()?; }
            let r2: bool = Value::Entity(r3) == Value::Entity(r4);
            if ALL {
                f.set(Reg(2), Value::Bool(r2));
            }
            // node 3: call "probe::tag", directly
            if ALL { f.charge()?; }
            let a0 = None;
            let a1 = r2;
            let cx = f.direct_call();
            let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(3, rt::arg_failed("probe::tag", "e", e)))?;
            let r1: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
            if ALL {
                f.set(Reg(1), Value::Entity(r1));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 7.
            // node 11: get "p.vec3"
            if ALL { f.charge()?; }
            let r10: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(10), Value::Vec3(r10));
            }
            if !ALL { f.charge_n(3)?; }
            // node 10: BreakVec3
            if ALL { f.charge()?; }
            let r7: f64 = f64::from(r10.x);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: f64 = f64::from(r10.y);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            let r9: f64 = f64::from(r10.z);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 9: Make Vec2
            if ALL { f.charge()?; }
            let r6: Vec2 = Vec2::new(r9 as f32, r9 as f32);
            if ALL {
                f.set(Reg(6), Value::Vec2(r6));
            }
            // node 14: get "p.quat"
            if ALL { f.charge()?; }
            let r16: Quat = rt::quat_of(&f.host_value(4, PinType::Quat).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(16), Value::Quat(r16));
            }
            if !ALL { f.charge_n(4)?; }
            // node 13: Break Quat
            if ALL { f.charge()?; }
            let r12: f64 = f64::from(r16.x);
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            let r13: f64 = f64::from(r16.y);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            let r14: f64 = f64::from(r16.z);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = f64::from(r16.w);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            // node 12: Make Vec2
            if ALL { f.charge()?; }
            let r11: Vec2 = Vec2::new(r8 as f32, r12 as f32);
            if ALL {
                f.set(Reg(11), Value::Vec2(r11));
            }
            // node 8: Vec2Dot
            if ALL { f.charge()?; }
            let r5: f64 = f64::from(r6.dot(r11));
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 7: set "p.float"
            if ALL { f.charge()?; }
            f.host_set(2, Value::Float(r5)).map_err(|e| rt::at_node(7, e))?;
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        2 => {
            if !ALL { f.charge_n(2)?; }
            // Block 2, from node 15.
            // node 16: variable "v0"
            if ALL { f.charge()?; }
            let r17: Transform = f.var_as(0, rt::transform_of).map_err(|e| rt::at_node(16, e))?;
            if ALL {
                f.set(Reg(17), Value::Transform(r17));
            }
            // node 15: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(5, Value::Transform(r17)).map_err(|e| rt::at_node(15, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 17.
            // node 18: call "probe::pick", directly
            if ALL { f.charge()?; }
            let a0 = None;
            let a1 = None;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::pick", "b", e)))?;
            let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(19), Value::Entity(r19));
            }
            // node 5: get "p.entity"
            f.charge()?;
            let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(3), Value::Entity(r3));
            }
            // node 6: get "p.entity"
            f.charge()?;
            let r4: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
            if ALL {
                f.set(Reg(4), Value::Entity(r4));
            }
            if !ALL { f.charge_n(2)?; }
            // node 4: EntityEq
            if ALL { f.charge()?; }
            let r2: bool = Value::Entity(r3) == Value::Entity(r4);
            if ALL {
                f.set(Reg(2), Value::Bool(r2));
            }
            // node 17: call "probe::tag", directly
            if ALL { f.charge()?; }
            let a0 = r19;
            let a1 = r2;
            let cx = f.direct_call();
            let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::tag", "e", e)))?;
            let r18: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
            if ALL {
                f.set(Reg(18), Value::Entity(r18));
            }
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
