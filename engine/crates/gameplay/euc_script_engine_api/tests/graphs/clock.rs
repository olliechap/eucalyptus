//! Graph `clock` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `ad7eda00f63dc1fa8a465176c201490d`, program fingerprint `0xd475bffc41965d55`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `clock`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<euc_ecs::World> = CompiledGraph::new("clock", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd475bffc41965d55;

type F<'r> = Frame<'r, euc_ecs::World>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0xad7eda00f63dc1fa8a465176c201490d, 0, 1)
        .registers(&[
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
        ])
        .variable("seconds", PinType::Float, Value::Float(0.0))
        .variable("hour", PinType::Float, Value::Float(0.0))
        .variable("day_of_year", PinType::Int, Value::Int(0))
        .variable("year", PinType::Int, Value::Int(0))
        .host_items(&["euc_weather::time::seconds", "euc_weather::time::hour", "euc_weather::time::day_of_year", "euc_weather::time::year"])
        .entry(5, EntryEvent::Tick, Some(BlockId(0)), &[Reg(4), Reg(5)])
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .capability(HostCapability::CallFunction("euc_weather::time::day_of_year".to_string()))
        .capability(HostCapability::CallFunction("euc_weather::time::hour".to_string()))
        .capability(HostCapability::CallFunction("euc_weather::time::seconds".to_string()))
        .capability(HostCapability::CallFunction("euc_weather::time::year".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 6.
            // node 1: call "euc_weather::time::seconds", directly
            f.charge()?;
            let cx = f.direct_call();
            let r0: f64 = euc_weather::time::seconds(rt::lend(&*cx)).map_err(|e| rt::at_node(1, rt::failed("euc_weather::time::seconds", e)))?;
            if ALL {
                f.set(Reg(0), Value::Float(r0));
            }
            // node 6: set variable "seconds"
            f.charge()?;
            f.store_var(0, Value::Float(r0)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
            // node 6: Copy
            if ALL { f.charge()?; }
            let r6: f64 = r0;
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 7.
            // node 2: call "euc_weather::time::hour", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            let r1: f64 = f64::from(euc_weather::time::hour(rt::lend(&*cx)).map_err(|e| rt::at_node(2, rt::failed("euc_weather::time::hour", e)))?);
            if ALL {
                f.set(Reg(1), Value::Float(r1));
            }
            // node 7: set variable "hour"
            f.charge()?;
            f.store_var(1, Value::Float(r1)).map_err(|e| rt::at_node(7, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(1))])?; }
            // node 7: Copy
            if ALL { f.charge()?; }
            let r7: f64 = r1;
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 8.
            // node 3: call "euc_weather::time::day_of_year", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            let r2: i64 = i64::from(euc_weather::time::day_of_year(rt::lend(&*cx)).map_err(|e| rt::at_node(3, rt::failed("euc_weather::time::day_of_year", e)))?);
            if ALL {
                f.set(Reg(2), Value::Int(r2));
            }
            // node 8: set variable "day_of_year"
            f.charge()?;
            f.store_var(2, Value::Int(r2)).map_err(|e| rt::at_node(8, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(2))])?; }
            // node 8: Copy
            if ALL { f.charge()?; }
            let r8: i64 = r2;
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 9.
            // node 4: call "euc_weather::time::year", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            let r3: i64 = i64::from(euc_weather::time::year(rt::lend(&*cx)).map_err(|e| rt::at_node(4, rt::failed("euc_weather::time::year", e)))?);
            if ALL {
                f.set(Reg(3), Value::Int(r3));
            }
            // node 9: set variable "year"
            f.charge()?;
            f.store_var(3, Value::Int(r3)).map_err(|e| rt::at_node(9, e))?;
            if !ALL { f.charge_end(2, BlockId(3))?; }
            // node 9: Copy
            if ALL { f.charge()?; }
            let r9: i64 = r3;
            if ALL {
                f.set(Reg(9), Value::Int(r9));
            }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
