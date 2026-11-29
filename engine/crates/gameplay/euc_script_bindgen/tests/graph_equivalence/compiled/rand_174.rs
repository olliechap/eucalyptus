//! Graph `rand_174` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0083d2e68380d612`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_174`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_174", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0083d2e68380d612;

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
        10 => b10(f),
        11 => b11(f),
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
    // node 7: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 6: EntityEq
    f.charge()?;
    let r2: bool = f.get(Reg(3)) == Value::Entity(None);
    f.set(Reg(2), Value::Bool(r2));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r2 { Some(BlockId(2)) } else { Some(BlockId(3)) })
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 8: call "fx.count"
    f.charge()?;
    f.host_call(1, &[], Some(Reg(4))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    // node 7: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 10: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(3));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
    let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(5), Value::Entity(r5));
    // node 9: call "fx.note"
    f.charge()?;
    f.host_call(2, &[Value::Entity(r5), Value::Vec3(Vec3::new(0.125, 0.125, 0.5))], None).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 11.
fn b4(f: &mut F<'_>) -> Step {
    // node 11: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 12.
fn b5(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 17: get "p.float"
    f.charge()?;
    f.host_get(6, Reg(11)).map_err(|e| rt::at_node(17, e))?;
    // node 15: FloatMin
    f.charge()?;
    let r8: f64 = rt::float_min(r9, f.float(Reg(11)));
    f.set(Reg(8), Value::Float(r8));
    // node 14: Gt
    f.charge()?;
    let r7: bool = 0.001 > r8;
    f.set(Reg(7), Value::Bool(r7));
    // node 13: BoolNot
    f.charge()?;
    let r6: bool = !r7;
    f.set(Reg(6), Value::Bool(r6));
    // node 12: set "p.bool"
    f.charge()?;
    f.host_set(5, Value::Bool(r6)).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 18.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(8)))
}

/// Block 7, from node 18.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(8)))
}

/// Block 8, from node 19.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(9)), Some(BlockId(10)), Some(BlockId(11))]))
}

/// Block 9, from node 20.
fn b9(f: &mut F<'_>) -> Step {
    // node 21: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(13)).map_err(|e| rt::at_node(21, e))?;
    // node 24: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(16)).map_err(|e| rt::at_node(24, e))?;
    // node 23: EntityValid
    f.charge()?;
    let r15: bool = matches!(f.get(Reg(16)), Value::Entity(Some(_)));
    f.set(Reg(15), Value::Bool(r15));
    // node 27: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 26: Ne
    f.charge()?;
    let r18: bool = r19 != 100.0;
    f.set(Reg(18), Value::Bool(r18));
    // node 29: time
    f.charge()?;
    let r22: f64 = f.game_seconds();
    f.set(Reg(22), Value::Float(r22));
    let r23: i64 = f.tick();
    f.set(Reg(23), Value::Int(r23));
    // node 28: Le
    f.charge()?;
    let r21: bool = r22 <= 1234.5678;
    f.set(Reg(21), Value::Bool(r21));
    // node 25: BoolOr
    f.charge()?;
    let r17: bool = r18 || r21;
    f.set(Reg(17), Value::Bool(r17));
    // node 22: BoolOr
    f.charge()?;
    let r14: bool = r15 || r17;
    f.set(Reg(14), Value::Bool(r14));
    // node 20: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(13));
    let a1 = r14;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(20, rt::arg_failed("probe::tag", "e", e)))?;
    let r12: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(12), Value::Entity(r12));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 30.
fn b10(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 30: Int to Float
    f.charge()?;
    let r38: f64 = rt::widen(r10);
    f.set(Reg(38), Value::Float(r38));
    // node 30: set "p.float"
    f.charge()?;
    f.host_set(6, Value::Float(r38)).map_err(|e| rt::at_node(30, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}

/// Block 11, from node 31.
fn b11(f: &mut F<'_>) -> Step {
    // node 34: time
    f.charge()?;
    let r27: f64 = f.game_seconds();
    f.set(Reg(27), Value::Float(r27));
    let r28: i64 = f.tick();
    f.set(Reg(28), Value::Int(r28));
    // node 35: time
    f.charge()?;
    let r29: f64 = f.game_seconds();
    f.set(Reg(29), Value::Float(r29));
    let r30: i64 = f.tick();
    f.set(Reg(30), Value::Int(r30));
    // node 33: IntRem
    f.charge()?;
    let r26: i64 = rt::int_rem(r28, r30);
    f.set(Reg(26), Value::Int(r26));
    // node 36: get "p.int"
    f.charge()?;
    f.host_get(10, Reg(31)).map_err(|e| rt::at_node(36, e))?;
    // node 32: call "probe::ratio", directly
    f.charge()?;
    let a0 = r26;
    let a1 = f.int(Reg(31));
    f.direct_call();
    let r25: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(32, rt::failed("probe::ratio", e)))?;
    f.set(Reg(25), Value::Float(r25));
    // node 31: call "fx.mix"
    f.charge()?;
    f.host_call(8, &[Value::Int(0), Value::Float(r25)], Some(Reg(24))).map_err(|e| rt::at_node(31, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
