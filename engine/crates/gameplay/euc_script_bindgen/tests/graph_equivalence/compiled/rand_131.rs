//! Graph `rand_131` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc48dd62219c32b49`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_131`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_131", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc48dd62219c32b49;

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

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: get "p.vec4"
    f.charge()?;
    f.host_get(1, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 8: Vec4Dot
    f.charge()?;
    let r4: f64 = f64::from(Vec4::new(2.0, 0.125, 2.0, -3.25).dot(f.vec4(Reg(5))));
    f.set(Reg(4), Value::Float(r4));
    // node 7: Lt
    f.charge()?;
    let r3: bool = r4 < f.float(Reg(0));
    f.set(Reg(3), Value::Bool(r3));
    // node 12: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 13: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(13, e))?;
    // node 11: Vec2Dot
    f.charge()?;
    let r7: f64 = f64::from(f.vec2(Reg(8)).dot(f.vec2(Reg(9))));
    f.set(Reg(7), Value::Float(r7));
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 10: Ge
    f.charge()?;
    let r6: bool = r7 >= f.float(Reg(10));
    f.set(Reg(6), Value::Bool(r6));
    // node 6: BoolXor
    f.charge()?;
    let r2: bool = r3 ^ r6;
    f.set(Reg(2), Value::Bool(r2));
    // node 5: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    // node 16: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(12)).map_err(|e| rt::at_node(16, e))?;
    // node 18: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 21: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(17)).map_err(|e| rt::at_node(21, e))?;
    // node 22: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(18)).map_err(|e| rt::at_node(22, e))?;
    // node 20: FloatMin
    f.charge()?;
    let r16: f64 = rt::float_min(f.float(Reg(17)), f.float(Reg(18)));
    f.set(Reg(16), Value::Float(r16));
    // node 24: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(20)).map_err(|e| rt::at_node(24, e))?;
    // node 23: IntMax
    f.charge()?;
    let r19: i64 = i64::max(f.int(Reg(20)), -5);
    f.set(Reg(19), Value::Int(r19));
    // node 19: call "probe::weigh", directly
    f.charge()?;
    let a0 = r16;
    let a1 = r19;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::weigh", "y", e)))?;
    let r15: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(15), Value::Float(r15));
    // node 17: Le
    f.charge()?;
    let r13: bool = f.float(Reg(14)) <= r15;
    f.set(Reg(13), Value::Bool(r13));
    // node 15: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(12));
    let a1 = r13;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(15, rt::arg_failed("probe::tag", "e", e)))?;
    let r11: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(11), Value::Entity(r11));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 25.
fn b3(f: &mut F<'_>) -> Step {
    // node 25: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(11))).map_err(|e| rt::at_node(25, e))?;
    // node 25: Copy
    f.charge()?;
    f.set(Reg(21), f.get(Reg(11)));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
