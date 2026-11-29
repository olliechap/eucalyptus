//! Graph `rand_091` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2415578fc239b13d`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_091`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_091", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2415578fc239b13d;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 2.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(2)).map_err(|e| rt::at_node(5, e))?;
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(6, e))?;
    // node 4: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(3));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(4, rt::arg_failed("probe::pick", "b", e)))?;
    let r1: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(1), Value::Entity(r1));
    // node 3: call "probe::pick", directly
    f.charge()?;
    let a0 = r1;
    let a1 = r1;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(3, rt::arg_failed("probe::pick", "b", e)))?;
    let r0: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(0), Value::Entity(r0));
    // node 2: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r0)).map_err(|e| rt::at_node(2, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 11: IntMul
    f.charge()?;
    let r6: i64 = i64::wrapping_mul(r8, 1);
    f.set(Reg(6), Value::Int(r6));
    // node 10: IntRem
    f.charge()?;
    let r5: i64 = rt::int_rem(r6, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 16: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(16, e))?;
    // node 14: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(11));
    let a1 = f.boolean(Reg(12));
    f.direct_call();
    let r10: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(10), Value::Int(r10));
    // node 13: IntSub
    f.charge()?;
    let r9: i64 = i64::wrapping_sub(r10, 0);
    f.set(Reg(9), Value::Int(r9));
    // node 9: IntRem
    f.charge()?;
    let r4: i64 = rt::int_rem(r5, r9);
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(2));
    f.charge()?;
    f.delay(0, r4, None)
}
