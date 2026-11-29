//! Graph `rand_032` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x29e715d3ccb75eb6`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_032`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_032", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x29e715d3ccb75eb6;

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

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(2)).map_err(|e| rt::at_node(7, e))?;
    // node 8: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(3)).map_err(|e| rt::at_node(8, e))?;
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(2)), f.get(Reg(3))], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 9.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: call "probe::twice"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(4))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    // node 11: call "fx.mix"
    f.charge()?;
    f.host_call(3, &[f.get(Reg(4)), Value::Float(-42.125)], Some(Reg(5))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 12.
fn b4(f: &mut F<'_>) -> Step {
    // node 14: Int to Float
    f.charge()?;
    let r18: f64 = f.float(Reg(4));
    f.set(Reg(18), Value::Float(r18));
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(6, Reg(10)).map_err(|e| rt::at_node(16, e))?;
    // node 15: call "probe::weigh", directly
    f.charge()?;
    let a0 = f.float(Reg(10));
    let a1 = 0;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::weigh", "y", e)))?;
    let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(9), Value::Float(r9));
    // node 18: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 19: get "p.float"
    f.charge()?;
    f.host_get(6, Reg(15)).map_err(|e| rt::at_node(19, e))?;
    // node 17: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(14)), f.float(Reg(15)) as f32);
    let r11: Vec3 = wind.0;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: f64 = wind.1;
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = wind.2;
    f.set(Reg(13), Value::Float(r13));
    // node 14: FloatClamp
    f.charge()?;
    let r8: f64 = rt::float_clamp(r18, r9, r13);
    f.set(Reg(8), Value::Float(r8));
    // node 13: FloatRound
    f.charge()?;
    let r7: i64 = rt::round_to_int(r8);
    f.set(Reg(7), Value::Int(r7));
    // node 12: call "probe::bump", directly
    f.charge()?;
    let a0 = 0;
    let a1 = r7;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::bump", "tag", e)))?;
    let r6: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(6), Value::Int(r6));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    // node 20: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 6, from node 21.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 7, from node 21.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 8, from node 21.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 9, from node 21.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}
