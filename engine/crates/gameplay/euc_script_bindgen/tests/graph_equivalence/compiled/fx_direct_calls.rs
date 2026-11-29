//! Graph `fx_direct_calls` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb93a9435081502fb`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_direct_calls`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_direct_calls", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb93a9435081502fb;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 4: variable "t"
    f.charge()?;
    f.load_var(0, Reg(4)).map_err(|e| rt::at_node(4, e))?;
    // node 3: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(4));
    let a1 = Vec2::new(0.5, -0.25);
    let a2 = Vec4::new(0.0, 0.0, 1.0, 0.0);
    let a3 = f.float(Reg(0));
    f.direct_call();
    let r3: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(3), Value::Transform(r3));
    // node 5: set variable "t"
    f.charge()?;
    f.store_var(0, Value::Transform(r3)).map_err(|e| rt::at_node(5, e))?;
    // node 5: Copy
    f.charge()?;
    let r5: Transform = r3;
    f.set(Reg(5), Value::Transform(r5));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 2: call "probe::turn", directly
    f.charge()?;
    let a0 = Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 };
    let a1 = Vec3::new(1.0, 2.0, 3.0);
    f.direct_call();
    let r2: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(2), Value::Vec3(r2));
    // node 6: set variable "v"
    f.charge()?;
    f.store_var(1, Value::Vec3(r2)).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    let r6: Vec3 = r2;
    f.set(Reg(6), Value::Vec3(r6));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    // node 9: call "probe::scaled", directly
    f.charge()?;
    let a0 = 4;
    let a1 = f.float(Reg(0));
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r9: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(9), Value::Float(r9));
    // node 10: call "probe::weigh", directly
    f.charge()?;
    let a0 = r9;
    let a1 = 2;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::weigh", "y", e)))?;
    let r10: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    f.set(Reg(10), Value::Float(r10));
    // node 11: set variable "x"
    f.charge()?;
    f.store_var(2, Value::Float(r10)).map_err(|e| rt::at_node(11, e))?;
    // node 11: Copy
    f.charge()?;
    let r11: f64 = r10;
    f.set(Reg(11), Value::Float(r11));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 12.
fn b3(f: &mut F<'_>) -> Step {
    // node 7: variable "n"
    f.charge()?;
    f.load_var(3, Reg(7)).map_err(|e| rt::at_node(7, e))?;
    // node 8: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(7));
    let a1 = false;
    f.direct_call();
    let r8: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(8), Value::Int(r8));
    // node 12: set variable "n"
    f.charge()?;
    f.store_var(3, Value::Int(r8)).map_err(|e| rt::at_node(12, e))?;
    // node 12: Copy
    f.charge()?;
    let r12: i64 = r8;
    f.set(Reg(12), Value::Int(r12));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
