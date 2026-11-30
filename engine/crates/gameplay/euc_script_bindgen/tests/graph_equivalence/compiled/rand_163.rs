//! Graph `rand_163` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfaaf2e05d33cc5cf`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_163`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_163", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfaaf2e05d33cc5cf;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform { translation: Vec3::new(-1.0, 0.125, 0.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(0.5, -1.0, 2.0) }),
            Value::Transform(Transform { translation: Vec3::new(1.0, -1.0, -3.25), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 2.0, 1.0) }),
            Value::Float(0.0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, 2.0, 0.5), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(1.0, 2.0, 0.5) }))
        .variable("v3", PinType::Bool, Value::Bool(false))
        .host_items(&["p.transform", "probe::place", "p.vec2", "p.vec4", "p.vec3", "p.int"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .block(3)
        .block(12)
        .block(13)
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 3.
            // node 7: get "p.vec2"
            f.charge()?;
            let r5: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(7, e))?);
            if ALL {
                f.set(Reg(5), Value::Vec2(r5));
            }
            if !ALL { f.charge_n(3)?; }
            // node 6: Int to Float
            if ALL { f.charge()?; }
            let f1_f = f.float(Reg(1));
            let r12: f64 = f1_f;
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            // node 6: Vec2Scale
            if ALL { f.charge()?; }
            let r4: Vec2 = r5 * r12 as f32;
            if ALL {
                f.set(Reg(4), Value::Vec2(r4));
            }
            // node 9: get "p.vec4"
            if ALL { f.charge()?; }
            let r7: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(7), Value::Vec4(r7));
            }
            if !ALL { f.charge_n(2)?; }
            // node 8: Vec4Sub
            if ALL { f.charge()?; }
            let r6: Vec4 = r7 - r7;
            if ALL {
                f.set(Reg(6), Value::Vec4(r6));
            }
            // node 11: get "p.vec3"
            if ALL { f.charge()?; }
            let r9: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec3(r9));
            }
            if !ALL { f.charge_n(2)?; }
            // node 10: Vec3Length
            if ALL { f.charge()?; }
            let r8: f64 = f64::from(r9.length());
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 5: call "probe::place", directly
            if ALL { f.charge()?; }
            let a0 = Transform { translation: Vec3::new(1.0, -1.0, -3.25), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 2.0, 1.0) };
            let a1 = r4;
            let a2 = r6;
            let a3 = r8;
            f.direct_call();
            let r3: Transform = crate::probe::api::place(a0, a1, a2, a3);
            if ALL {
                f.set(Reg(3), Value::Transform(r3));
            }
            if !ALL { f.charge_n(2)?; }
            // node 4: TransformMul
            if ALL { f.charge()?; }
            let r2: Transform = Transform { translation: Vec3::new(-1.0, 0.125, 0.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(0.5, -1.0, 2.0) }.mul_transform(&r3);
            if ALL {
                f.set(Reg(2), Value::Transform(r2));
            }
            // node 3: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Transform(r2)).map_err(|e| rt::at_node(3, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 12.
            // node 12: set "p.int"
            if ALL { f.charge()?; }
            f.host_set(5, Value::Int(0)).map_err(|e| rt::at_node(12, e))?;
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        2 => {
            // Block 2, from node 13.
            // node 13: emit "e0"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(13, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
