//! Graph `rand_077` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x027d8eeb5c72e978`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_077`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_077", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x027d8eeb5c72e978;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Bool(true)).map_err(|e| rt::at_node(5, e))?;
    // node 5: Copy
    f.charge()?;
    let r2: bool = true;
    f.set(Reg(2), Value::Bool(r2));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 9: Vec4Dot
    f.charge()?;
    let r6: f64 = f64::from(f.vec4(Reg(7)).dot(f.vec4(Reg(8))));
    f.set(Reg(6), Value::Float(r6));
    // node 8: FloatRound
    f.charge()?;
    let r5: i64 = rt::round_to_int(r6);
    f.set(Reg(5), Value::Int(r5));
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(4, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(11));
    let a1 = f.entity(Reg(11));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(10), Value::Entity(r10));
    // node 12: EntityValid
    f.charge()?;
    let r9: bool = matches!(Value::Entity(r10), Value::Entity(Some(_)));
    f.set(Reg(9), Value::Bool(r9));
    // node 7: call "probe::id", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r9;
    f.direct_call();
    let r4: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(4), Value::Int(r4));
    // node 17: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    f.set(Reg(14), Value::Float(r14));
    let r15: i64 = f.tick();
    f.set(Reg(15), Value::Int(r15));
    // node 19: get "p.entity"
    f.charge()?;
    f.host_get(4, Reg(17)).map_err(|e| rt::at_node(19, e))?;
    // node 18: EntityEq
    f.charge()?;
    let r16: bool = f.get(Reg(17)) == f.get(Reg(11));
    f.set(Reg(16), Value::Bool(r16));
    // node 16: call "probe::id", directly
    f.charge()?;
    let a0 = r15;
    let a1 = r16;
    f.direct_call();
    let r13: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(13), Value::Int(r13));
    // node 21: get "p.int"
    f.charge()?;
    f.host_get(5, Reg(19)).map_err(|e| rt::at_node(21, e))?;
    // node 22: get "p.int"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(22, e))?;
    // node 20: IntMin
    f.charge()?;
    let r18: i64 = i64::min(f.int(Reg(19)), f.int(Reg(20)));
    f.set(Reg(18), Value::Int(r18));
    // node 15: IntRem
    f.charge()?;
    let r12: i64 = rt::int_rem(r13, r18);
    f.set(Reg(12), Value::Int(r12));
    // node 6: call "probe::bump", directly
    f.charge()?;
    let a0 = r4;
    let a1 = r12;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "tag", e)))?;
    let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}
