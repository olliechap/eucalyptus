//! Graph `rand_064` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x85283e689451322c`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_064`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_064", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x85283e689451322c;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: IntMax
    f.charge()?;
    let r5: i64 = i64::max(65536, 0);
    f.set(Reg(5), Value::Int(r5));
    // node 10: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = f.entity(Reg(9));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(7), Value::Entity(r7));
    // node 8: EntityValid
    f.charge()?;
    let r6: bool = matches!(Value::Entity(r7), Value::Entity(Some(_)));
    f.set(Reg(6), Value::Bool(r6));
    // node 6: call "probe::id", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r6;
    f.direct_call();
    let r4: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, r4, Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1(f: &mut F<'_>) -> Step {
    // node 12: call "probe::twice"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(10))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), Some(BlockId(3))]))
}

/// Block 3, from node 14.
fn b3(f: &mut F<'_>) -> Step {
    // node 15: FloatRound
    f.charge()?;
    let r11: i64 = rt::round_to_int(0.0);
    f.set(Reg(11), Value::Int(r11));
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(1, r11, Some(BlockId(6)))
}

/// Block 4, from node 16.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(2, GateAction::Enter, None)
}

/// Block 5, from node 16.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(2, GateAction::Open, None)
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(2, GateAction::Close, None)
}

/// Block 7, from node 16.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(2, GateAction::Toggle, None)
}

/// Block 8, from node 17.
fn b8(f: &mut F<'_>) -> Step {
    // node 17: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 18.
fn b9(f: &mut F<'_>) -> Step {
    // node 22: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(17)).map_err(|e| rt::at_node(22, e))?;
    // node 21: Break Transform
    f.charge()?;
    let r14: Vec3 = f.transform(Reg(17)).translation;
    f.set(Reg(14), Value::Vec3(r14));
    let r15: Quat = f.transform(Reg(17)).rotation;
    f.set(Reg(15), Value::Quat(r15));
    let r16: Vec3 = f.transform(Reg(17)).scale;
    f.set(Reg(16), Value::Vec3(r16));
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(18)).map_err(|e| rt::at_node(23, e))?;
    // node 20: Vec3Dot
    f.charge()?;
    let r13: f64 = f64::from(r14.dot(f.vec3(Reg(18))));
    f.set(Reg(13), Value::Float(r13));
    // node 24: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(19)).map_err(|e| rt::at_node(24, e))?;
    // node 19: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(19));
    f.set(Reg(23), Value::Float(r23));
    // node 19: Le
    f.charge()?;
    let r12: bool = r13 <= r23;
    f.set(Reg(12), Value::Bool(r12));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(if r12 { None } else { None })
}
