//! Graph `rand_141` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb46eeed4af4cfeb3`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_141`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_141", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb46eeed4af4cfeb3;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, 65536, Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(6, e))?;
    // node 5: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = true;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
    let r2: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(2), Value::Entity(r2));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(4)))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(4)))
}

/// Block 4, from node 8.
fn b4(f: &mut F<'_>) -> Step {
    // node 8: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    // node 9: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 10.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(8)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(15, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = f.entity(Reg(9));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(7), Value::Entity(r7));
    // node 16: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(16, e))?;
    // node 12: call "probe::pick", directly
    f.charge()?;
    let a0 = r7;
    let a1 = f.entity(Reg(10));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = r6;
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 20: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(15)).map_err(|e| rt::at_node(20, e))?;
    // node 19: Int to Float
    f.charge()?;
    let r24: f64 = f.float(Reg(15));
    f.set(Reg(24), Value::Float(r24));
    // node 19: Int to Float
    f.charge()?;
    let r25: f64 = f.float(Reg(15));
    f.set(Reg(25), Value::Float(r25));
    // node 19: Make Vec2
    f.charge()?;
    let r14: Vec2 = Vec2::new(r24 as f32, r25 as f32);
    f.set(Reg(14), Value::Vec2(r14));
    // node 18: Break Vec2
    f.charge()?;
    let r12: f64 = f64::from(r14.x);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(r14.y);
    f.set(Reg(13), Value::Float(r13));
    // node 23: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(19)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Vec2Add
    f.charge()?;
    let r18: Vec2 = f.vec2(Reg(19)) + Vec2::new(0.0, 2.0);
    f.set(Reg(18), Value::Vec2(r18));
    // node 21: Break Vec2
    f.charge()?;
    let r16: f64 = f64::from(r18.x);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(r18.y);
    f.set(Reg(17), Value::Float(r17));
    // node 17: Le
    f.charge()?;
    let r11: bool = r12 <= r17;
    f.set(Reg(11), Value::Bool(r11));
    // node 10: call "probe::tag", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r11;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(10, rt::arg_failed("probe::tag", "e", e)))?;
    let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(4), Value::Entity(r4));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 24.
fn b7(f: &mut F<'_>) -> Step {
    // node 24: call "fx.wrong"
    f.charge()?;
    f.host_call(5, &[Value::Float(0.0)], Some(Reg(20))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
