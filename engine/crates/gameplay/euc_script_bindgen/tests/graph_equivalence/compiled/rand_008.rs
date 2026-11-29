//! Graph `rand_008` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x51cc33fbc72afb70`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_008`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_008", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x51cc33fbc72afb70;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 10: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = f.entity(Reg(3));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(7), Value::Entity(r7));
    // node 9: EntityEq
    f.charge()?;
    let r5: bool = Value::Entity(r6) == Value::Entity(r7);
    f.set(Reg(5), Value::Bool(r5));
    // node 8: BoolXor
    f.charge()?;
    let r4: bool = true ^ r5;
    f.set(Reg(4), Value::Bool(r4));
    // node 7: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r4)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1(f: &mut F<'_>) -> Step {
    // node 15: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(15, e))?;
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(7), Value::Entity(r7));
    // node 14: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(11));
    let a1 = r7;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
    let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(10), Value::Entity(r10));
    // node 18: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 17: call "probe::pick", directly
    f.charge()?;
    let a0 = r10;
    let a1 = f.entity(Reg(14));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(17, rt::arg_failed("probe::pick", "b", e)))?;
    let r13: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(13), Value::Entity(r13));
    // node 16: EntityValid
    f.charge()?;
    let r12: bool = matches!(Value::Entity(r13), Value::Entity(Some(_)));
    f.set(Reg(12), Value::Bool(r12));
    // node 13: call "probe::tag", directly
    f.charge()?;
    let a0 = r10;
    let a1 = r12;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::tag", "e", e)))?;
    let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(9), Value::Entity(r9));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    // node 22: FloatMul
    f.charge()?;
    let r18: f64 = rt::float_mul(-0.0, -0.0);
    f.set(Reg(18), Value::Float(r18));
    // node 21: FloatFloor
    f.charge()?;
    let r17: i64 = rt::floor_to_int(r18);
    f.set(Reg(17), Value::Int(r17));
    // node 23: Int to Float
    f.charge()?;
    let r27: f64 = rt::widen(r17);
    f.set(Reg(27), Value::Float(r27));
    // node 23: FloatFloor
    f.charge()?;
    let r19: i64 = rt::floor_to_int(r27);
    f.set(Reg(19), Value::Int(r19));
    // node 20: IntDiv
    f.charge()?;
    let r16: i64 = rt::int_div(r17, r19);
    f.set(Reg(16), Value::Int(r16));
    // node 19: call "probe::bump", directly
    f.charge()?;
    let a0 = 0;
    let a1 = r16;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::bump", "tag", e)))?;
    let r15: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(15), Value::Int(r15));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 24.
fn b3(f: &mut F<'_>) -> Step {
    // node 25: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(20)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, f.int(Reg(20)), None)
}
