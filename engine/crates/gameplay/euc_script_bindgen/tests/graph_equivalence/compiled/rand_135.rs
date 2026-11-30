//! Graph `rand_135` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x16c871c7849ec260`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_135`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_135", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x16c871c7849ec260;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Entity(None),
            Value::Entity(None),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
        ])
        .variable("v0", PinType::Int, Value::Int(300))
        .variable("v1", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-1.0, -1.0, -3.25), rotation: Quat::IDENTITY, scale: Vec3::new(1.0, 0.5, 0.5) }))
        .host_items(&["fx.note", "probe::pick", "p.entity", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 9: get "p.entity"
            f.charge()?;
            let r6: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(6), Value::Entity(r6));
            }
            // node 10: get "p.entity"
            f.charge()?;
            let r7: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(7), Value::Entity(r7));
            }
            // node 8: call "probe::pick", directly
            f.charge()?;
            let a0 = r6;
            let a1 = r7;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
            let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(5), Value::Entity(r5));
            }
            // node 7: call "probe::pick", directly
            f.charge()?;
            let f2_e = f.entity(Reg(2));
            let a0 = f2_e;
            let a1 = r5;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
            let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(4), Value::Entity(r4));
            }
            // node 12: call "probe::pick", directly
            f.charge()?;
            let a0 = None;
            let a1 = None;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
            let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(9), Value::Entity(r9));
            }
            // node 14: get "p.entity"
            f.charge()?;
            let r11: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(11), Value::Entity(r11));
            }
            // node 13: call "probe::pick", directly
            f.charge()?;
            let a0 = r11;
            let a1 = r11;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
            let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(10), Value::Entity(r10));
            }
            // node 11: call "probe::pick", directly
            f.charge()?;
            let a0 = r9;
            let a1 = r10;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
            let r8: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(8), Value::Entity(r8));
            }
            // node 6: call "probe::pick", directly
            f.charge()?;
            let a0 = r4;
            let a1 = r8;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::pick", "b", e)))?;
            let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(3), Value::Entity(r3));
            }
            if !ALL { f.charge_n(2)?; }
            // node 15: QuatToEuler
            if ALL { f.charge()?; }
            let r12: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            // node 5: call "fx.note"
            if ALL { f.charge()?; }
            f.host_call(0, &[Value::Entity(r3), Value::Vec3(r12)], None).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 16.
            // node 17: get "p.transform"
            if ALL { f.charge()?; }
            let r13: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(13), Value::Transform(r13));
            }
            // node 16: set "p.transform"
            f.charge()?;
            f.host_set(3, Value::Transform(r13)).map_err(|e| rt::at_node(16, e))?;
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
