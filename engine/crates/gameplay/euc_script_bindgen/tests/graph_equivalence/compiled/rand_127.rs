//! Graph `rand_127` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xe271053aa16fa4f5`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_127`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_127", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xe271053aa16fa4f5;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set "p.transform"
    f.charge()?;
    f.host_set(0, f.get(Reg(3))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }), f.get(Reg(0))], Some(Reg(4))).map_err(|e| rt::at_node(9, e))?;
    // node 8: set "p.quat"
    f.charge()?;
    f.host_set(1, f.get(Reg(4))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: set "p.vec2"
    f.charge()?;
    f.host_set(3, Value::Vec2(Vec2::new(0.125, 10.0))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(15, e))?;
    // node 16: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 14: IntDiv
    f.charge()?;
    let r7: i64 = rt::int_div(f.int(Reg(8)), r10);
    f.set(Reg(7), Value::Int(r7));
    // node 13: IntAdd
    f.charge()?;
    let r6: i64 = i64::wrapping_add(r7, 5);
    f.set(Reg(6), Value::Int(r6));
    // node 17: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    f.set(Reg(11), Value::Float(r11));
    let r12: i64 = f.tick();
    f.set(Reg(12), Value::Int(r12));
    // node 12: IntMax
    f.charge()?;
    let r5: i64 = i64::max(r6, r12);
    f.set(Reg(5), Value::Int(r5));
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, r5, None)
}

/// Block 4, from node 18.
fn b4(f: &mut F<'_>) -> Step {
    // node 20: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(2));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(20, rt::arg_failed("probe::pick", "b", e)))?;
    let r14: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(14), Value::Entity(r14));
    // node 22: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(22, e))?;
    // node 21: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(16));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
    let r15: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(15), Value::Entity(r15));
    // node 19: EntityEq
    f.charge()?;
    let r13: bool = Value::Entity(r14) == Value::Entity(r15);
    f.set(Reg(13), Value::Bool(r13));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(if r13 { Some(BlockId(5)) } else { Some(BlockId(7)) })
}

/// Block 5, from node 23.
fn b5(f: &mut F<'_>) -> Step {
    // node 23: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 24.
fn b6(f: &mut F<'_>) -> Step {
    // node 24: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 25.
fn b7(f: &mut F<'_>) -> Step {
    // node 25: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 26.
fn b8(f: &mut F<'_>) -> Step {
    // node 26: call "probe::twice"
    f.charge()?;
    f.host_call(8, &[], Some(Reg(17))).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
