//! Graph `rand_041` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x88327d40b419174f`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_041`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_041", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x88327d40b419174f;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 9: BreakVec3
    f.charge()?;
    let r4: f64 = f64::from(f.vec3(Reg(7)).x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(f.vec3(Reg(7)).y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(f.vec3(Reg(7)).z);
    f.set(Reg(6), Value::Float(r6));
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 13: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 11: FloatLerp
    f.charge()?;
    let r8: f64 = rt::float_lerp(f.float(Reg(9)), f.float(Reg(9)), r10);
    f.set(Reg(8), Value::Float(r8));
    // node 8: Le
    f.charge()?;
    let r3: bool = r4 <= r8;
    f.set(Reg(3), Value::Bool(r3));
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(13)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Ge
    f.charge()?;
    let r12: bool = f.float(Reg(13)) >= r6;
    f.set(Reg(12), Value::Bool(r12));
    // node 7: BoolOr
    f.charge()?;
    let r2: bool = r3 || r12;
    f.set(Reg(2), Value::Bool(r2));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r2 { Some(BlockId(3)) } else { Some(BlockId(4)) })
}

/// Block 3, from node 16.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: call "fx.count"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(14))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 17.
fn b4(f: &mut F<'_>) -> Step {
    // node 17: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 18.
fn b5(f: &mut F<'_>) -> Step {
    // node 19: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(15)).map_err(|e| rt::at_node(19, e))?;
    // node 18: set "p.vec4"
    f.charge()?;
    f.host_set(4, f.get(Reg(15))).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    // node 22: IntAdd
    f.charge()?;
    let r17: i64 = i64::wrapping_add(0, f.int(Reg(14)));
    f.set(Reg(17), Value::Int(r17));
    // node 24: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 26: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(22)).map_err(|e| rt::at_node(26, e))?;
    // node 25: EntityValid
    f.charge()?;
    let r21: bool = matches!(f.get(Reg(22)), Value::Entity(Some(_)));
    f.set(Reg(21), Value::Bool(r21));
    // node 23: call "probe::id", directly
    f.charge()?;
    let a0 = r20;
    let a1 = r21;
    f.direct_call();
    let r18: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(18), Value::Int(r18));
    // node 21: IntMax
    f.charge()?;
    let r16: i64 = i64::max(r17, r18);
    f.set(Reg(16), Value::Int(r16));
    // node 20: set "p.int"
    f.charge()?;
    f.host_set(5, Value::Int(r16)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
