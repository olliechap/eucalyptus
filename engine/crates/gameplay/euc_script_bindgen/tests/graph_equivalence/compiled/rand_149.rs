//! Graph `rand_149` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x46acd0117b765d83`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_149`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_149", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x46acd0117b765d83;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, -1.0)))
        .gate(10, true)
        .host_items(&["fx.mix", "p.int", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(4)), &[Reg(3)])
        .block(5)
        .block(10)
        .block(10)
        .block(10)
        .block(10)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 6: get "p.int"
                f.charge()?;
                let r5: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 9: get "p.transform"
                f.charge()?;
                let r10: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: Break Transform
                if ALL { f.charge()?; }
                let r7: Vec3 = r10.translation;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                let r8: Quat = r10.rotation;
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                let r9: Vec3 = r10.scale;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 7: Vec3Dot
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r7.dot(r7));
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 5: call "fx.mix"
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_of(&f.host_call_value(0, &[Value::Int(r5), Value::Float(r6)], PinType::Float).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 10.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 10.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 10.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
