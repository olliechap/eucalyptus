//! Graph `rand_062` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0497b80ce127482b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_062`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_062", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0497b80ce127482b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }),
            Value::Float(0.0),
            Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }),
            Value::Quat(Quat::IDENTITY),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 1.0, 0.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 0.5, 2.0) }))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .host_items(&["fx.note", "probe::pick", "probe::scaled", "p.vec3", "p.transform"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .block(4)
        .block(13)
        .block(14)
        .block(16)
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 5: call "probe::pick", directly
                f.charge()?;
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = f2_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(5, rt::arg_failed("probe::pick", "b", e)))?;
                let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: QuatToEuler
                if ALL { f.charge()?; }
                let r6: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 });
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 9: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = 0.0;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r7: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 7: Vec3Scale
                if ALL { f.charge()?; }
                let r5: Vec3 = r6 * r7 as f32;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 12: get "p.vec3"
                if ALL { f.charge()?; }
                let r10: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec3(r10));
                }
                if !ALL { f.charge_n(4)?; }
                // node 11: QuatRotate
                if ALL { f.charge()?; }
                let r9: Vec3 = Quat::IDENTITY.rotate(r10);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 10: QuatRotate
                if ALL { f.charge()?; }
                let r8: Vec3 = Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }.rotate(r9);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 6: Vec3Sub
                if ALL { f.charge()?; }
                let r4: Vec3 = r5 - r8;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 4: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(0, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 13.
                // node 13: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 14.
                // node 15: get "p.transform"
                if ALL { f.charge()?; }
                let r12: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(12), Value::Transform(r12));
                }
                // node 14: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Transform(r12)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 14: Copy
                if ALL { f.charge()?; }
                let r11: Transform = r12;
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            3 => {
                // Block 3, from node 16.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
