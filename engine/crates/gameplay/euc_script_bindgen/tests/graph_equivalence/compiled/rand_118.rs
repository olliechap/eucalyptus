//! Graph `rand_118` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8036a6efecb5c0a4`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_118`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_118", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8036a6efecb5c0a4;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 3: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Vec3(Vec3::ZERO)).map_err(|e| rt::at_node(3, e))?;
    // node 3: Copy
    f.charge()?;
    let r2: Vec3 = Vec3::ZERO;
    f.set(Reg(2), Value::Vec3(r2));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: IntMul
    f.charge()?;
    let r4: i64 = i64::wrapping_mul(7, 2);
    f.set(Reg(4), Value::Int(r4));
    // node 5: Int to Float
    f.charge()?;
    let r17: f64 = rt::widen(r4);
    f.set(Reg(17), Value::Float(r17));
    // node 9: get "p.vec4"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.vec4"
    f.charge()?;
    f.host_get(1, Reg(11)).map_err(|e| rt::at_node(10, e))?;
    // node 8: Vec4Add
    f.charge()?;
    let r9: Vec4 = f.vec4(Reg(10)) + f.vec4(Reg(11));
    f.set(Reg(9), Value::Vec4(r9));
    // node 7: Break Vec4
    f.charge()?;
    let r5: f64 = f64::from(r9.x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r9.y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(r9.z);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(r9.w);
    f.set(Reg(8), Value::Float(r8));
    // node 11: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 5: Make Quat
    f.charge()?;
    let r3: Quat = rt::quat_make(r17 as f32, 0.0, r6 as f32, r12 as f32);
    f.set(Reg(3), Value::Quat(r3));
    // node 4: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 12.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 3, from node 12.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, true, None)
}
