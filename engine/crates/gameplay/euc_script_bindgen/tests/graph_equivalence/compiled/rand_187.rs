//! Graph `rand_187` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb535ee057ffae688`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_187`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_187", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb535ee057ffae688;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(2.0, 2.0, 0.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .do_once(7, true)
        .delay(8)
        .host_items(&["probe::poke", "p.int", "p.transform", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(7)
        .delay_block(8, 1, None)
        .block(10)
        .block(11)
        .block(12)
        .block(14)
        .block(17)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // Block 3, from node 8.
                // node 9: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r3: i64 = i64::max(f1_i, f1_i);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(1, r3, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                // node 10: set "p.int"
                f.charge()?;
                let f1_v = f.get(Reg(1));
                f.host_set(1, f1_v).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 11.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(6)), Some(BlockId(7))]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 12.
                // node 13: get "p.transform"
                f.charge()?;
                let r4: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(4), Value::Transform(r4));
                }
                // node 12: set "p.transform"
                f.charge()?;
                f.host_set(2, Value::Transform(r4)).map_err(|e| rt::at_node(12, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                if !ALL { f.charge_n(3)?; }
                // Block 7, from node 14.
                // node 16: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 15: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r5: i64 = i64::max(f1_i, r7);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 14: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Int(r5)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 17.
                // node 18: get "p.bool"
                if ALL { f.charge()?; }
                let r8: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 17: set "p.bool"
                f.charge()?;
                f.host_set(3, Value::Bool(r8)).map_err(|e| rt::at_node(17, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
