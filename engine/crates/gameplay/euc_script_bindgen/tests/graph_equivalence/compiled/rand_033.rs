//! Graph `rand_033` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x339c48f383b47f6f`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_033`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_033", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x339c48f383b47f6f;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Int(0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .variable("v1", PinType::Int, Value::Int(1))
        .variable("v2", PinType::Int, Value::Int(1))
        .do_once(4, true)
        .delay(11)
        .delay(15)
        .host_items(&["p.entity", "probe::twice"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(4)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(8)), &[])
        .block(4)
        .block(4)
        .block(5)
        .block(7)
        .block(8)
        .block(9)
        .delay_block(11, 1, None)
        .block(13)
        .block(14)
        .delay_block(15, 2, None)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                // node 6: get "p.entity"
                f.charge()?;
                let r1: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(1), Value::Entity(r1));
                }
                // node 5: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r1)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 7.
                // node 7: emit "e2"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 8.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(5)), Some(BlockId(6)), Some(BlockId(7))]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_end(2, BlockId(5))?; }
                // Block 5, from node 9.
                // node 10: EntityValid
                if ALL { f.charge()?; }
                let r2: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                if r2 { return Ok(None) } else { return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_end(2, BlockId(6))?; }
                // Block 6, from node 11.
                // node 12: variable "v1"
                if ALL { f.charge()?; }
                let r3: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.delay(1, r3, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 13.
                // node 13: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Bool(false)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_end(2, BlockId(7))?; }
                // node 13: Copy
                if ALL { f.charge()?; }
                let r4: bool = false;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            8 => {
                // Block 8, from node 14.
                // node 14: call "probe::twice"
                f.charge()?;
                let r5: i64 = rt::int_of(&f.host_call_value(1, &[], PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8)), (1, BlockId(9))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 15.
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                match f.delay(2, 0, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
