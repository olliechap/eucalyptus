//! Graph `rand_173` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x660f37df343967d4`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_173`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_173", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x660f37df343967d4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::new(0.0, 1.0, 2.0)),
            Value::Float(-42.125),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-1.0, 0.125, 10.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(0.5, 1.0, 0.5) }))
        .variable("v1", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v2", PinType::Bool, Value::Bool(true))
        .host_items(&["p.vec3", "p.transform", "p.bool", "p.vec4"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(8)
        .block(10)
        .block(15)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 5: emit "e0"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 7: Vec3Scale
            if ALL { f.charge()?; }
            let r2: Vec3 = Vec3::new(0.0, 1.0, 2.0) * -42.125;
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            // node 6: set "p.vec3"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 8.
            // node 9: get "p.transform"
            if ALL { f.charge()?; }
            let r3: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(3), Value::Transform(r3));
            }
            // node 8: set "p.transform"
            f.charge()?;
            f.host_set(1, Value::Transform(r3)).map_err(|e| rt::at_node(8, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 10.
            // node 12: get "p.bool"
            f.charge()?;
            let r5: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(5), Value::Bool(r5));
            }
            if !ALL { f.charge_n(4)?; }
            // node 14: variable "v2"
            if ALL { f.charge()?; }
            let r7: bool = f.var_as(2, rt::bool_of).map_err(|e| rt::at_node(14, e))?;
            if ALL {
                f.set(Reg(7), Value::Bool(r7));
            }
            // node 13: BoolOr
            if ALL { f.charge()?; }
            let r6: bool = r7 || r7;
            if ALL {
                f.set(Reg(6), Value::Bool(r6));
            }
            // node 11: BoolXor
            if ALL { f.charge()?; }
            let r4: bool = r5 ^ r6;
            if ALL {
                f.set(Reg(4), Value::Bool(r4));
            }
            // node 10: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(2, Value::Bool(r4)).map_err(|e| rt::at_node(10, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 15.
            // node 17: get "p.vec4"
            if ALL { f.charge()?; }
            let r9: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec4(r9));
            }
            if !ALL { f.charge_n(2)?; }
            // node 16: Vec4Scale
            if ALL { f.charge()?; }
            let f0_f = f.float(Reg(0));
            let r8: Vec4 = r9 * f0_f as f32;
            if ALL {
                f.set(Reg(8), Value::Vec4(r8));
            }
            // node 15: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(3, Value::Vec4(r8)).map_err(|e| rt::at_node(15, e))?;
            f.end_block(BlockId(4));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
