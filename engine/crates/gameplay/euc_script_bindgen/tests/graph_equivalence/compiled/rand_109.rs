//! Graph `rand_109` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x56e875ba02d077d4`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_109`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_109", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x56e875ba02d077d4;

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

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 3: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(0))).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: Int to Float
    f.charge()?;
    let r14: f64 = f.float(Reg(0));
    f.set(Reg(14), Value::Float(r14));
    // node 8: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(8, e))?;
    // node 9: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 7: Make Vec4
    f.charge()?;
    let r6: Vec4 = Vec4::new(r14 as f32, f.float(Reg(7)) as f32, f.float(Reg(8)) as f32, f.float(Reg(9)) as f32);
    f.set(Reg(6), Value::Vec4(r6));
    // node 6: Break Vec4
    f.charge()?;
    let r2: f64 = f64::from(r6.x);
    f.set(Reg(2), Value::Float(r2));
    let r3: f64 = f64::from(r6.y);
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = f64::from(r6.z);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r6.w);
    f.set(Reg(5), Value::Float(r5));
    // node 5: Lt
    f.charge()?;
    let r1: bool = r4 < 0.001;
    f.set(Reg(1), Value::Bool(r1));
    // node 4: set "p.bool"
    f.charge()?;
    f.host_set(1, Value::Bool(r1)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    // node 11: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(10))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 12.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(5)))
}

/// Block 4, from node 12.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(5)))
}

/// Block 5, from node 13.
fn b5(f: &mut F<'_>) -> Step {
    // node 8: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(8, e))?;
    // node 14: FloatFloor
    f.charge()?;
    let r11: i64 = rt::floor_to_int(f.float(Reg(7)));
    f.set(Reg(11), Value::Int(r11));
    // node 13: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(r11)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 15.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(8)))
}

/// Block 7, from node 15.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(8)))
}

/// Block 8, from node 16.
fn b8(f: &mut F<'_>) -> Step {
    // node 18: FloatFloor
    f.charge()?;
    let r13: i64 = rt::floor_to_int(-42.125);
    f.set(Reg(13), Value::Int(r13));
    // node 8: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(8, e))?;
    // node 14: FloatFloor
    f.charge()?;
    let r11: i64 = rt::floor_to_int(f.float(Reg(7)));
    f.set(Reg(11), Value::Int(r11));
    // node 17: IntMul
    f.charge()?;
    let r12: i64 = i64::wrapping_mul(r13, r11);
    f.set(Reg(12), Value::Int(r12));
    // node 16: set "p.int"
    f.charge()?;
    f.host_set(3, Value::Int(r12)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
