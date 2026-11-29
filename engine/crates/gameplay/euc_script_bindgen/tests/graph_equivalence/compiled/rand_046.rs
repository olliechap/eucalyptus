//! Graph `rand_046` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd38863bd5d046526`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_046`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_046", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd38863bd5d046526;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 8: set "p.entity"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: call "fx.wrong"
    f.charge()?;
    f.host_call(1, &[f.get(Reg(0))], Some(Reg(3))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(11, e))?;
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(4, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 16: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(11)).map_err(|e| rt::at_node(16, e))?;
    // node 14: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(10));
    let a1 = f.vec3(Reg(11));
    f.direct_call();
    let r9: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(9), Value::Vec3(r9));
    // node 18: get "p.int"
    f.charge()?;
    f.host_get(7, Reg(13)).map_err(|e| rt::at_node(18, e))?;
    // node 17: call "probe::ratio", directly
    f.charge()?;
    let a0 = f.int(Reg(13));
    let a1 = f.int(Reg(13));
    f.direct_call();
    let r12: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(17, rt::failed("probe::ratio", e)))?;
    f.set(Reg(12), Value::Float(r12));
    // node 13: wind
    f.charge()?;
    let wind = f.wind(r9, r12 as f32);
    let r6: Vec3 = wind.0;
    f.set(Reg(6), Value::Vec3(r6));
    let r7: f64 = wind.1;
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = wind.2;
    f.set(Reg(8), Value::Float(r8));
    // node 12: Vec3Scale
    f.charge()?;
    let r5: Vec3 = Vec3::new(1.0, -1.0, 10.0) * r8 as f32;
    f.set(Reg(5), Value::Vec3(r5));
    // node 10: call "fx.note"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(4)), Value::Vec3(r5)], None).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 19.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(6))]))
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    // node 21: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(14)).map_err(|e| rt::at_node(21, e))?;
    // node 20: set "p.bool"
    f.charge()?;
    f.host_set(8, f.get(Reg(14))).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 22.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(12)))
}

/// Block 8, from node 22.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(12)))
}

/// Block 9, from node 22.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(12)))
}

/// Block 10, from node 22.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(12)))
}

/// Block 11, from node 23.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 12, from node 23.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.do_once(1, true, None)
}
