//! Graph `rand_115` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc11a651eb1ac958e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_115`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_115", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc11a651eb1ac958e;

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
    // node 6: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(2)).map_err(|e| rt::at_node(6, e))?;
    // node 5: set "p.vec2"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 11: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.vec3"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 10: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(8));
    let a1 = f.vec3(Reg(9));
    f.direct_call();
    let r7: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(7), Value::Vec3(r7));
    // node 9: Vec3Add
    f.charge()?;
    let r6: Vec3 = r7 + Vec3::ZERO;
    f.set(Reg(6), Value::Vec3(r6));
    // node 8: Int to Float
    f.charge()?;
    let r15: f64 = f.float(Reg(1));
    f.set(Reg(15), Value::Float(r15));
    // node 8: wind
    f.charge()?;
    let wind = f.wind(r6, r15 as f32);
    let r3: Vec3 = wind.0;
    f.set(Reg(3), Value::Vec3(r3));
    let r4: f64 = wind.1;
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = wind.2;
    f.set(Reg(5), Value::Float(r5));
    // node 7: set "p.vec3"
    f.charge()?;
    f.host_set(1, Value::Vec3(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2(f: &mut F<'_>) -> Step {
    // node 13: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 14.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(0)))
}

/// Block 4, from node 14.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(0)))
}

/// Block 5, from node 15.
fn b5(f: &mut F<'_>) -> Step {
    // node 15: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    // node 19: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(13)).map_err(|e| rt::at_node(19, e))?;
    // node 18: Vec3Add
    f.charge()?;
    let r12: Vec3 = f.vec3(Reg(13)) + Vec3::new(0.125, 2.0, -3.25);
    f.set(Reg(12), Value::Vec3(r12));
    // node 11: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.vec3"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 10: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(8));
    let a1 = f.vec3(Reg(9));
    f.direct_call();
    let r7: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(7), Value::Vec3(r7));
    // node 9: Vec3Add
    f.charge()?;
    let r6: Vec3 = r7 + Vec3::ZERO;
    f.set(Reg(6), Value::Vec3(r6));
    // node 8: Int to Float
    f.charge()?;
    let r18: f64 = f.float(Reg(1));
    f.set(Reg(18), Value::Float(r18));
    // node 8: wind
    f.charge()?;
    let wind = f.wind(r6, r18 as f32);
    let r3: Vec3 = wind.0;
    f.set(Reg(3), Value::Vec3(r3));
    let r4: f64 = wind.1;
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = wind.2;
    f.set(Reg(5), Value::Float(r5));
    // node 17: Vec3Scale
    f.charge()?;
    let r11: Vec3 = r12 * r5 as f32;
    f.set(Reg(11), Value::Vec3(r11));
    // node 16: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec3(r11)).map_err(|e| rt::at_node(16, e))?;
    // node 16: Copy
    f.charge()?;
    let r10: Vec3 = r11;
    f.set(Reg(10), Value::Vec3(r10));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 20.
fn b7(f: &mut F<'_>) -> Step {
    // node 20: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 21.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}
