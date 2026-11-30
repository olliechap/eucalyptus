//! Graph `rand_019` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0fc0c0e96044755a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_019`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_019", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0fc0c0e96044755a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::new(-3.25, 0.125, 2.0)),
            Value::Vec3(Vec3::new(1.0, -3.25, 10.0)),
        ])
        .variable("v0", PinType::Int, Value::Int(2))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 0.0)))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 0.125, 1.0)))
        .host_items(&["p.vec3", "p.transform", "probe::turn", "p.quat", "p.int"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(4)
        .block(6)
        .block(7)
        .block(11)
        .block(17)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 4.
            // node 5: get "p.vec3"
            f.charge()?;
            let r3: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(3), Value::Vec3(r3));
            }
            // node 4: set variable "v3"
            f.charge()?;
            f.store_var(3, Value::Vec3(r3)).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
            // node 4: Copy
            if ALL { f.charge()?; }
            let r2: Vec3 = r3;
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 6: emit "e1"
            if ALL { f.charge()?; }
            f.emit(0).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 7.
            // node 10: get "p.transform"
            if ALL { f.charge()?; }
            let r6: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(6), Value::Transform(r6));
            }
            if !ALL { f.charge_n(3)?; }
            // node 9: TransformMul
            if ALL { f.charge()?; }
            let r5: Transform = r6.mul_transform(&r6);
            if ALL {
                f.set(Reg(5), Value::Transform(r5));
            }
            // node 8: TransformInverse
            if ALL { f.charge()?; }
            let r4: Transform = r5.inverse();
            if ALL {
                f.set(Reg(4), Value::Transform(r4));
            }
            // node 7: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(1, Value::Transform(r4)).map_err(|e| rt::at_node(7, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 11.
            // node 15: get "p.quat"
            if ALL { f.charge()?; }
            let r12: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(12), Value::Quat(r12));
            }
            // node 14: call "probe::turn", directly
            f.charge()?;
            let a0 = r12;
            let a1 = Vec3::new(-3.25, 0.125, 2.0);
            f.direct_call();
            let r11: Vec3 = crate::probe::api::turn(a0, a1);
            if ALL {
                f.set(Reg(11), Value::Vec3(r11));
            }
            if !ALL { f.charge_n(4)?; }
            // node 13: BreakVec3
            if ALL { f.charge()?; }
            let r8: f64 = f64::from(r11.x);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            let r9: f64 = f64::from(r11.y);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: f64 = f64::from(r11.z);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 16: wind
            if ALL { f.charge()?; }
            let wind = f.wind(Vec3::new(1.0, -3.25, 10.0), r9 as f32);
            let r13: Vec3 = wind.0;
            if ALL {
                f.set(Reg(13), Value::Vec3(r13));
            }
            let r14: f64 = wind.1;
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = wind.2;
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            // node 12: MakeVec3
            if ALL { f.charge()?; }
            let r7: Vec3 = Vec3::new(r8 as f32, r15 as f32, r9 as f32);
            if ALL {
                f.set(Reg(7), Value::Vec3(r7));
            }
            // node 11: set "p.vec3"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec3(r7)).map_err(|e| rt::at_node(11, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 17.
            // node 18: get "p.int"
            if ALL { f.charge()?; }
            let r17: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(17), Value::Int(r17));
            }
            // node 17: set variable "v1"
            f.charge()?;
            f.store_var(1, Value::Int(r17)).map_err(|e| rt::at_node(17, e))?;
            if !ALL { f.charge_end(2, BlockId(4))?; }
            // node 17: Copy
            if ALL { f.charge()?; }
            let r16: i64 = r17;
            if ALL {
                f.set(Reg(16), Value::Int(r16));
            }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
