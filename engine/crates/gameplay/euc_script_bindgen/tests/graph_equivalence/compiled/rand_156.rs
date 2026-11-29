//! Graph `rand_156` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd9443aab30d6b972`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_156`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_156", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd9443aab30d6b972;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(6, e))?;
    // node 10: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(1));
    f.set(Reg(23), Value::Float(r23));
    // node 9: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(11)), Value::Float(r23)], Some(Reg(10))).map_err(|e| rt::at_node(9, e))?;
    // node 8: Break Quat
    f.charge()?;
    let r6: f64 = f64::from(f.quat(Reg(10)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.quat(Reg(10)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.quat(Reg(10)).z);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.quat(Reg(10)).w);
    f.set(Reg(9), Value::Float(r9));
    // node 11: FloatNeg
    f.charge()?;
    let r12: f64 = -2.25;
    f.set(Reg(12), Value::Float(r12));
    // node 7: Ne
    f.charge()?;
    let r5: bool = r6 != r12;
    f.set(Reg(5), Value::Bool(r5));
    // node 5: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(4));
    let a1 = r5;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
    let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(3), Value::Entity(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1(f: &mut F<'_>) -> Step {
    // node 15: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(15, e))?;
    // node 17: get "p.float"
    f.charge()?;
    f.host_get(7, Reg(18)).map_err(|e| rt::at_node(17, e))?;
    // node 18: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    f.set(Reg(19), Value::Float(r19));
    let r20: i64 = f.tick();
    f.set(Reg(20), Value::Int(r20));
    // node 16: Ge
    f.charge()?;
    let r17: bool = f.float(Reg(18)) >= r19;
    f.set(Reg(17), Value::Bool(r17));
    // node 14: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(16));
    let a1 = r17;
    f.direct_call();
    let r15: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(15), Value::Int(r15));
    // node 13: IntAdd
    f.charge()?;
    let r14: i64 = i64::wrapping_add(r15, 0);
    f.set(Reg(14), Value::Int(r14));
    // node 12: call "fx.fail"
    f.charge()?;
    f.host_call(4, &[Value::Int(r14)], Some(Reg(13))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    // node 19: call "probe::twice"
    f.charge()?;
    f.host_call(8, &[], Some(Reg(21))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 20.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(6)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(6)))
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(6)))
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(6)))
}

/// Block 7, from node 21.
fn b7(f: &mut F<'_>) -> Step {
    // node 10: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(11)).map_err(|e| rt::at_node(10, e))?;
    // node 9: Int to Float
    f.charge()?;
    let r26: f64 = f.float(Reg(1));
    f.set(Reg(26), Value::Float(r26));
    // node 9: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(11)), Value::Float(r26)], Some(Reg(10))).map_err(|e| rt::at_node(9, e))?;
    // node 8: Break Quat
    f.charge()?;
    let r6: f64 = f64::from(f.quat(Reg(10)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.quat(Reg(10)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.quat(Reg(10)).z);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.quat(Reg(10)).w);
    f.set(Reg(9), Value::Float(r9));
    // node 21: set "p.float"
    f.charge()?;
    f.host_set(7, Value::Float(r6)).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 22.
fn b8(f: &mut F<'_>) -> Step {
    // node 23: get "p.transform"
    f.charge()?;
    f.host_get(9, Reg(22)).map_err(|e| rt::at_node(23, e))?;
    // node 22: set "p.transform"
    f.charge()?;
    f.host_set(9, f.get(Reg(22))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
