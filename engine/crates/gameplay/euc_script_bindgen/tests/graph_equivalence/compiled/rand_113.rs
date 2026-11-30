//! Graph `rand_113` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5750c2c269279d49`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_113`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_113", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5750c2c269279d49;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(10.0, 10.0)))
        .delay(4)
        .host_items(&["p.int", "p.entity"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(13)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(4)?; }
                // Block 0, from node 4.
                // node 8: time
                if ALL { f.charge()?; }
                let r3: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: i64 = f.tick();
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 7: FloatRound
                if ALL { f.charge()?; }
                let r2: i64 = rt::round_to_int(r3);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 10: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 11: get "p.int"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: IntAdd
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_add(r7, r8);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 6: IntSub
                if ALL { f.charge()?; }
                let r1: i64 = i64::wrapping_sub(r2, r5);
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                // node 12: get "p.int"
                if ALL { f.charge()?; }
                let r9: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 5: IntAdd
                if ALL { f.charge()?; }
                let r0: i64 = i64::wrapping_add(r1, r9);
                if ALL {
                    f.set(Reg(0), Value::Int(r0));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r0, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                if !ALL { f.charge_n(2)?; }
                // Block 1, from node 13.
                // node 14: variable "v0"
                if ALL { f.charge()?; }
                let r10: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 13: set "p.entity"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Entity(r10)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 15.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 16.
                // node 16: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
