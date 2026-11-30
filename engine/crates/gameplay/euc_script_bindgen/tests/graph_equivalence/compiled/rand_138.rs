//! Graph `rand_138` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x98040d804257f695`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_138`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_138", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x98040d804257f695;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
            Value::Transform(Transform { translation: Vec3::new(2.0, -3.25, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(1.0, 1.0, 2.0) }),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .host_items(&["p.entity", "p.quat", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(3)
        .block(5)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 3.
            // node 4: get "p.entity"
            f.charge()?;
            let r2: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(4, e))?);
            if ALL {
                f.set(Reg(2), Value::Entity(r2));
            }
            // node 3: set "p.entity"
            f.charge()?;
            f.host_set(0, Value::Entity(r2)).map_err(|e| rt::at_node(3, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 5.
            // node 9: get "p.vec3"
            if ALL { f.charge()?; }
            let r6: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            if !ALL { f.charge_n(4)?; }
            // node 8: TransformPoint
            if ALL { f.charge()?; }
            let r5: Vec3 = Transform { translation: Vec3::new(2.0, -3.25, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(1.0, 1.0, 2.0) }.transform_point(r6);
            if ALL {
                f.set(Reg(5), Value::Vec3(r5));
            }
            // node 7: QuatFromEuler
            if ALL { f.charge()?; }
            let r4: Quat = rt::quat_from_euler(r5);
            if ALL {
                f.set(Reg(4), Value::Quat(r4));
            }
            // node 6: QuatMul
            if ALL { f.charge()?; }
            let r3: Quat = Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 } * r4;
            if ALL {
                f.set(Reg(3), Value::Quat(r3));
            }
            // node 5: set "p.quat"
            if ALL { f.charge()?; }
            f.host_set(1, Value::Quat(r3)).map_err(|e| rt::at_node(5, e))?;
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
