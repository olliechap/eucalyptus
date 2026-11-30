//! Graph `rand_102` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1ce77eeb8006675f`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_102`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_102", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1ce77eeb8006675f;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .gate(9, false)
        .host_items(&["p.vec3", "p.quat", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .block(3)
        .block(9)
        .block(9)
        .block(9)
        .block(9)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                // node 5: get "p.quat"
                f.charge()?;
                let r3: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                // node 8: get "p.transform"
                f.charge()?;
                let r8: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                if !ALL { f.charge_n(4)?; }
                // node 7: Break Transform
                if ALL { f.charge()?; }
                let r5: Vec3 = r8.translation;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                let r6: Quat = r8.rotation;
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                let r7: Vec3 = r8.scale;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 6: QuatToEuler
                if ALL { f.charge()?; }
                let r4: Vec3 = rt::quat_to_euler(r6);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 4: QuatRotate
                if ALL { f.charge()?; }
                let r2: Vec3 = r3.rotate(r4);
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                // node 3: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(3, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(4))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 4, from node 9.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 9.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 9.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
