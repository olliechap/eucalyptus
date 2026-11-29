//! Graph `rand_186` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2272fdb0deee740a`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_186`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_186", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2272fdb0deee740a;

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
        12 => b12(f),
        13 => b13(f),
        14 => b14(f),
        15 => b15(f),
        16 => b16(f),
        17 => b17(f),
        18 => b18(f),
        19 => b19(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3))]))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    // node 6: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(2))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 11: time
    f.charge()?;
    let r6: f64 = f.game_seconds();
    f.set(Reg(6), Value::Float(r6));
    let r7: i64 = f.tick();
    f.set(Reg(7), Value::Int(r7));
    // node 10: FloatSub
    f.charge()?;
    let r5: f64 = rt::float_sub(0.0, r6);
    f.set(Reg(5), Value::Float(r5));
    // node 9: FloatAbs
    f.charge()?;
    let r4: f64 = f64::abs(r5);
    f.set(Reg(4), Value::Float(r4));
    // node 8: FloatRound
    f.charge()?;
    let r3: i64 = rt::round_to_int(r4);
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, r3, None)
}

/// Block 4, from node 12.
fn b4(f: &mut F<'_>) -> Step {
    // node 12: set "p.int"
    f.charge()?;
    f.host_set(1, f.get(Reg(1))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 13.
fn b5(f: &mut F<'_>) -> Step {
    // node 13: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(8))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 14.
fn b6(f: &mut F<'_>) -> Step {
    // node 15: EntityValid
    f.charge()?;
    let r10: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
    f.set(Reg(10), Value::Bool(r10));
    // node 14: call "probe::tag", directly
    f.charge()?;
    let a0 = None;
    let a1 = r10;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::tag", "e", e)))?;
    let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(9), Value::Entity(r9));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 16.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(13)))
}

/// Block 8, from node 16.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(13)))
}

/// Block 9, from node 16.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(13)))
}

/// Block 10, from node 16.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(13)))
}

/// Block 11, from node 17.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(2, GateAction::Enter, Some(BlockId(15)))
}

/// Block 12, from node 17.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(2, GateAction::Open, Some(BlockId(15)))
}

/// Block 13, from node 17.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(2, GateAction::Close, Some(BlockId(15)))
}

/// Block 14, from node 17.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(2, GateAction::Toggle, Some(BlockId(15)))
}

/// Block 15, from node 18.
fn b15(f: &mut F<'_>) -> Step {
    // node 21: get "p.transform"
    f.charge()?;
    f.host_get(5, Reg(15)).map_err(|e| rt::at_node(21, e))?;
    // node 20: Break Transform
    f.charge()?;
    let r12: Vec3 = f.transform(Reg(15)).translation;
    f.set(Reg(12), Value::Vec3(r12));
    let r13: Quat = f.transform(Reg(15)).rotation;
    f.set(Reg(13), Value::Quat(r13));
    let r14: Vec3 = f.transform(Reg(15)).scale;
    f.set(Reg(14), Value::Vec3(r14));
    // node 19: call "probe::turn", directly
    f.charge()?;
    let a0 = Quat::IDENTITY;
    let a1 = r14;
    f.direct_call();
    let r11: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(11), Value::Vec3(r11));
    // node 18: call "fx.note"
    f.charge()?;
    f.host_call(3, &[Value::Entity(None), Value::Vec3(r11)], None).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(None)
}

/// Block 16, from node 22.
fn b16(f: &mut F<'_>) -> Step {
    // node 22: call "fx.count"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(16))).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(Some(BlockId(17)))
}

/// Block 17, from node 23.
fn b17(f: &mut F<'_>) -> Step {
    // node 24: FloatRound
    f.charge()?;
    let r17: i64 = rt::round_to_int(f.float(Reg(0)));
    f.set(Reg(17), Value::Int(r17));
    f.end_block(BlockId(17));
    f.charge()?;
    f.delay(3, r17, Some(BlockId(18)))
}

/// Block 18, from node 25.
fn b18(f: &mut F<'_>) -> Step {
    // node 25: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(18))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(Some(BlockId(19)))
}

/// Block 19, from node 26.
fn b19(f: &mut F<'_>) -> Step {
    // node 26: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(19));
    f.charge()?;
    Ok(None)
}
