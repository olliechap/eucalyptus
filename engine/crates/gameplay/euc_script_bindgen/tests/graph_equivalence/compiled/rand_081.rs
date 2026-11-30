//! Graph `rand_081` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xff7f57aefae3f0d9`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_081`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_081", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xff7f57aefae3f0d9;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, 1.0, 2.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(0.5, 2.0, 1.0) }))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, -1.0, 10.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(2.0, 2.0, 2.0) }))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 1.0, -1.0)))
        .delay(4)
        .host_items(&["probe::id", "p.int", "probe::poke"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(0)])
        .block(3)
        .delay_block(4, 0, None)
        .block(9)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(1)), Some(BlockId(2))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                // node 7: get "p.int"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_n(4)?; }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r6: f64 = rt::widen(r3);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 8: Vec3Length
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(Vec3::ZERO.length());
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 6: Lt
                if ALL { f.charge()?; }
                let r2: bool = r6 < r4;
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                // node 5: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = 0;
                let a1 = r2;
                f.direct_call();
                let r1: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                f.end_block(BlockId(1));
                f.charge()?;
                match f.delay(0, r1, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 9.
                // node 9: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
