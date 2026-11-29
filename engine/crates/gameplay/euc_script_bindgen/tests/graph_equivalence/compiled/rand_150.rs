//! Graph `rand_150` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5ce9412ee917d908`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_150`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_150", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5ce9412ee917d908;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 7: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 8.
fn b3(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = f.entity(Reg(2));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(7), Value::Entity(r7));
    // node 10: call "probe::pick", directly
    f.charge()?;
    let a0 = r7;
    let a1 = f.entity(Reg(8));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 13: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(13, e))?;
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = r6;
    let a1 = f.entity(Reg(9));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 15: Int to Float
    f.charge()?;
    let r15: f64 = f.float(Reg(1));
    f.set(Reg(15), Value::Float(r15));
    // node 15: Le
    f.charge()?;
    let r11: bool = r15 <= -3.75;
    f.set(Reg(11), Value::Bool(r11));
    // node 14: BoolAnd
    f.charge()?;
    let r10: bool = r11 && r11;
    f.set(Reg(10), Value::Bool(r10));
    // node 8: call "probe::tag", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r10;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
    let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(4), Value::Entity(r4));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 16.
fn b4(f: &mut F<'_>) -> Step {
    // node 18: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    f.set(Reg(13), Value::Float(r13));
    let r14: i64 = f.tick();
    f.set(Reg(14), Value::Int(r14));
    // node 17: FloatMax
    f.charge()?;
    let r12: f64 = rt::float_max(r13, 0.0);
    f.set(Reg(12), Value::Float(r12));
    // node 16: set "p.float"
    f.charge()?;
    f.host_set(3, Value::Float(r12)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
