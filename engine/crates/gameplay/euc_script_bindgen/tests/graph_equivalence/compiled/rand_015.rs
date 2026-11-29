//! Graph `rand_015` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6a464cb360895e83`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_015`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_015", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6a464cb360895e83;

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

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    // node 8: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = true;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
    let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(4), Value::Entity(r4));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    // node 9: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 10.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(5)))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(5)))
}

/// Block 5, from node 11.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.delay(1, 0, Some(BlockId(6)))
}

/// Block 6, from node 12.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 17: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(17, e))?;
    // node 16: IntAdd
    f.charge()?;
    let r10: i64 = i64::wrapping_add(f.int(Reg(11)), f.int(Reg(1)));
    f.set(Reg(10), Value::Int(r10));
    // node 15: IntSub
    f.charge()?;
    let r9: i64 = i64::wrapping_sub(r8, r10);
    f.set(Reg(9), Value::Int(r9));
    // node 13: IntAdd
    f.charge()?;
    let r6: i64 = i64::wrapping_add(r8, r9);
    f.set(Reg(6), Value::Int(r6));
    // node 21: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(19)).map_err(|e| rt::at_node(21, e))?;
    // node 20: Break Transform
    f.charge()?;
    let r16: Vec3 = f.transform(Reg(19)).translation;
    f.set(Reg(16), Value::Vec3(r16));
    let r17: Quat = f.transform(Reg(19)).rotation;
    f.set(Reg(17), Value::Quat(r17));
    let r18: Vec3 = f.transform(Reg(19)).scale;
    f.set(Reg(18), Value::Vec3(r18));
    // node 23: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(21)).map_err(|e| rt::at_node(23, e))?;
    // node 22: TransformPoint
    f.charge()?;
    let r20: Vec3 = f.transform(Reg(21)).transform_point(r18);
    f.set(Reg(20), Value::Vec3(r20));
    // node 19: Vec3Sub
    f.charge()?;
    let r15: Vec3 = r16 - r20;
    f.set(Reg(15), Value::Vec3(r15));
    // node 26: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(24)).map_err(|e| rt::at_node(26, e))?;
    // node 27: time
    f.charge()?;
    let r25: f64 = f.game_seconds();
    f.set(Reg(25), Value::Float(r25));
    let r26: i64 = f.tick();
    f.set(Reg(26), Value::Int(r26));
    // node 25: IntRem
    f.charge()?;
    let r23: i64 = rt::int_rem(f.int(Reg(24)), r26);
    f.set(Reg(23), Value::Int(r23));
    // node 24: IntMul
    f.charge()?;
    let r22: i64 = i64::wrapping_mul(f.int(Reg(11)), r23);
    f.set(Reg(22), Value::Int(r22));
    // node 18: Int to Float
    f.charge()?;
    let r29: f64 = rt::widen(r22);
    f.set(Reg(29), Value::Float(r29));
    // node 18: wind
    f.charge()?;
    let wind = f.wind(r15, r29 as f32);
    let r12: Vec3 = wind.0;
    f.set(Reg(12), Value::Vec3(r12));
    let r13: f64 = wind.1;
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = wind.2;
    f.set(Reg(14), Value::Float(r14));
    // node 12: call "fx.mix"
    f.charge()?;
    f.host_call(2, &[Value::Int(r6), Value::Float(r14)], Some(Reg(5))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
