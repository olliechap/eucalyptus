//! Graph `rand_120` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7376d8fe23e8552a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_120`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_120", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7376d8fe23e8552a;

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
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(10.0, 0.5, 1.0)))
        .host_items(&["fx.note", "p.entity", "p.vec3", "p.quat", "probe::poke"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 6.
            // node 7: get "p.entity"
            f.charge()?;
            let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
            if ALL {
                f.set(Reg(3), Value::Entity(r3));
            }
            // node 10: get "p.vec3"
            f.charge()?;
            let r8: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(8), Value::Vec3(r8));
            }
            // node 12: get "p.quat"
            f.charge()?;
            let r10: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(10), Value::Quat(r10));
            }
            // node 13: get "p.quat"
            f.charge()?;
            let r11: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            if !ALL { f.charge_n(5)?; }
            // node 14: time
            if ALL { f.charge()?; }
            let r12: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            let r13: i64 = f.tick();
            if ALL {
                f.set(Reg(13), Value::Int(r13));
            }
            // node 11: QuatSlerp
            if ALL { f.charge()?; }
            let r9: Quat = r10.slerp(r11, r12 as f32);
            if ALL {
                f.set(Reg(9), Value::Quat(r9));
            }
            // node 9: Make Transform
            if ALL { f.charge()?; }
            let r7: Transform = Transform { translation: r8, rotation: r9, scale: r8 };
            if ALL {
                f.set(Reg(7), Value::Transform(r7));
            }
            // node 8: Break Transform
            if ALL { f.charge()?; }
            let r4: Vec3 = r7.translation;
            if ALL {
                f.set(Reg(4), Value::Vec3(r4));
            }
            let r5: Quat = r7.rotation;
            if ALL {
                f.set(Reg(5), Value::Quat(r5));
            }
            let r6: Vec3 = r7.scale;
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            // node 6: call "fx.note"
            if ALL { f.charge()?; }
            f.host_call(0, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 15.
            // node 15: call "probe::poke", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            crate::probe::api::poke(rt::lend_mut(cx));
            if !ALL { f.charge_over(5, &[(0, BlockId(1)), (4, BlockId(2))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 16.
            // node 18: time
            if ALL { f.charge()?; }
            let r15: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: i64 = f.tick();
            if ALL {
                f.set(Reg(16), Value::Int(r16));
            }
            // node 19: time
            if ALL { f.charge()?; }
            let r17: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            let r18: i64 = f.tick();
            if ALL {
                f.set(Reg(18), Value::Int(r18));
            }
            // node 17: Ge
            if ALL { f.charge()?; }
            let r14: bool = r15 >= r17;
            if ALL {
                f.set(Reg(14), Value::Bool(r14));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            if r14 { return Ok(None) } else { return Ok(None) }
        }
        _ => Err(rt::missing_block(block)),
    }
}
