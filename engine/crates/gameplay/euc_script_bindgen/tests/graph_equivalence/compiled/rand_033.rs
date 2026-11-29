//! Graph `rand_033` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x339c48f383b47f6f`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_033`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_033", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x339c48f383b47f6f;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        6 => b6(f),
        7 => b7(f),
        8 => b8(f),
        9 => b9(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(1)).map_err(|e| rt::at_node(6, e))?;
    // node 5: set "p.entity"
    f.charge()?;
    f.host_set(0, f.get(Reg(1))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 7: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 8.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), Some(BlockId(6)), Some(BlockId(7))]))
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    // node 10: EntityValid
    f.charge()?;
    let r2: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
    f.set(Reg(2), Value::Bool(r2));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(if r2 { None } else { None })
}

/// Block 6, from node 11.
fn b6(f: &mut F<'_>) -> Step {
    // node 12: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(3)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, f.int(Reg(3)), None)
}

/// Block 7, from node 13.
fn b7(f: &mut F<'_>) -> Step {
    // node 13: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Bool(false)).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    let r4: bool = false;
    f.set(Reg(4), Value::Bool(r4));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 14.
fn b8(f: &mut F<'_>) -> Step {
    // node 14: call "probe::twice"
    f.charge()?;
    f.host_call(1, &[], Some(Reg(5))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 15.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.delay(2, 0, None)
}
