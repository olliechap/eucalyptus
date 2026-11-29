//! Graph `rand_079` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x562e413b0b0c07f8`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_079`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_079", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x562e413b0b0c07f8;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(0, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 9: Int to Float
    f.charge()?;
    let r19: f64 = f.float(Reg(1));
    f.set(Reg(19), Value::Float(r19));
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(0, Reg(12)).map_err(|e| rt::at_node(12, e))?;
    // node 9: Make Vec4
    f.charge()?;
    let r8: Vec4 = Vec4::new(f.float(Reg(9)) as f32, r10 as f32, r19 as f32, f.float(Reg(12)) as f32);
    f.set(Reg(8), Value::Vec4(r8));
    // node 8: Break Vec4
    f.charge()?;
    let r4: f64 = f64::from(r8.x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r8.y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r8.z);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(r8.w);
    f.set(Reg(7), Value::Float(r7));
    // node 7: Eq
    f.charge()?;
    let r3: bool = f.float(Reg(0)) == r5;
    f.set(Reg(3), Value::Bool(r3));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r3 { Some(BlockId(2)) } else { None })
}

/// Block 2, from node 13.
fn b2(f: &mut F<'_>) -> Step {
    // node 11: time
    f.charge()?;
    let r10: f64 = f.game_seconds();
    f.set(Reg(10), Value::Float(r10));
    let r11: i64 = f.tick();
    f.set(Reg(11), Value::Int(r11));
    // node 17: get "p.quat"
    f.charge()?;
    f.host_get(1, Reg(18)).map_err(|e| rt::at_node(17, e))?;
    // node 16: QuatToEuler
    f.charge()?;
    let r17: Vec3 = rt::quat_to_euler(f.quat(Reg(18)));
    f.set(Reg(17), Value::Vec3(r17));
    // node 15: BreakVec3
    f.charge()?;
    let r14: f64 = f64::from(r17.x);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(r17.y);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(r17.z);
    f.set(Reg(16), Value::Float(r16));
    // node 14: Le
    f.charge()?;
    let r13: bool = r10 <= r16;
    f.set(Reg(13), Value::Bool(r13));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r13 { None } else { None })
}
