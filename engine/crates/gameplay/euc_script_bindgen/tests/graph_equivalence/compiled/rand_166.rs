//! Graph `rand_166` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x134b4fa0368f512f`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_166`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_166", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x134b4fa0368f512f;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 })).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 8: Int to Float
    f.charge()?;
    let r19: f64 = f.float(Reg(1));
    f.set(Reg(19), Value::Float(r19));
    // node 8: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(7)), r19 as f32);
    let r4: Vec3 = wind.0;
    f.set(Reg(4), Value::Vec3(r4));
    let r5: f64 = wind.1;
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = wind.2;
    f.set(Reg(6), Value::Float(r6));
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Vec3Add
    f.charge()?;
    let r8: Vec3 = f.vec3(Reg(9)) + Vec3::new(-1.0, -1.0, 0.5);
    f.set(Reg(8), Value::Vec3(r8));
    // node 7: Vec3Sub
    f.charge()?;
    let r3: Vec3 = r4 - r8;
    f.set(Reg(3), Value::Vec3(r3));
    // node 6: Int to Float
    f.charge()?;
    let r21: f64 = f.float(Reg(1));
    f.set(Reg(21), Value::Float(r21));
    // node 6: Vec3Scale
    f.charge()?;
    let r2: Vec3 = r3 * r21 as f32;
    f.set(Reg(2), Value::Vec3(r2));
    // node 5: call "fx.note"
    f.charge()?;
    f.host_call(1, &[Value::Entity(None), Value::Vec3(r2)], None).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: call "fx.fail"
    f.charge()?;
    f.host_call(3, &[Value::Int(-1)], Some(Reg(10))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 13.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: FloatRound
    f.charge()?;
    let r13: i64 = rt::round_to_int(0.0);
    f.set(Reg(13), Value::Int(r13));
    // node 15: IntMax
    f.charge()?;
    let r12: i64 = i64::max(0, r13);
    f.set(Reg(12), Value::Int(r12));
    // node 14: IntRem
    f.charge()?;
    let r11: i64 = rt::int_rem(f.int(Reg(1)), r12);
    f.set(Reg(11), Value::Int(r11));
    f.end_block(BlockId(3));
    f.charge()?;
    f.delay(0, r11, Some(BlockId(4)))
}

/// Block 4, from node 17.
fn b4(f: &mut F<'_>) -> Step {
    // node 16: FloatRound
    f.charge()?;
    let r13: i64 = rt::round_to_int(0.0);
    f.set(Reg(13), Value::Int(r13));
    // node 20: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(20, e))?;
    // node 19: IntSub
    f.charge()?;
    let r15: i64 = i64::wrapping_sub(r13, f.int(Reg(16)));
    f.set(Reg(15), Value::Int(r15));
    // node 18: IntMax
    f.charge()?;
    let r14: i64 = i64::max(5000000000, r15);
    f.set(Reg(14), Value::Int(r14));
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(1, r14, None)
}
