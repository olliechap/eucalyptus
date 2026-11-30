//! Graph `fx_counted_loop` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x187b38cfe1cb9b35`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_counted_loop`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_counted_loop", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x187b38cfe1cb9b35;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(1),
            Value::Float(0.0),
            Value::Float(40.0),
            Value::Int(0),
        ])
        .variable("n", PinType::Int, Value::Int(0))
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(4)
        .block(6)
        .block(7)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        let next = match block.0 {
            0 => b0::<ALL>(f)?,
            1 => b1::<ALL>(f)?,
            2 => b2::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(3)?; }
    // node 2: variable "n"
    if ALL { f.charge()?; }
    let r2: i64 = rt::int_of(&f.var(0).map_err(|e| rt::at_node(2, e))?);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    // node 3: IntAdd
    if ALL { f.charge()?; }
    let r3: i64 = i64::wrapping_add(r2, 1);
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    // node 4: set variable "n"
    if ALL { f.charge()?; }
    f.store_var(0, Value::Int(r3)).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    let r4: i64 = r3;
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_end(3, BlockId(1))?; }
    // node 5: Int to Float
    if ALL { f.charge()?; }
    let f4_f = f.float(Reg(4));
    let r8: f64 = f4_f;
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 5: Lt
    if ALL { f.charge()?; }
    let r5: bool = r8 < 40.0;
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    f.end_block(BlockId(1));
    if ALL { f.charge()?; }
    Ok(if r5 { Some(BlockId(0)) } else { Some(BlockId(2)) })
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: set variable "n"
    f.charge()?;
    f.store_var(0, Value::Int(0)).map_err(|e| rt::at_node(7, e))?;
    if !ALL { f.charge_end(2, BlockId(2))?; }
    // node 7: Copy
    if ALL { f.charge()?; }
    let r6: i64 = 0;
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    f.end_block(BlockId(2));
    if ALL { f.charge()?; }
    Ok(None)
}
