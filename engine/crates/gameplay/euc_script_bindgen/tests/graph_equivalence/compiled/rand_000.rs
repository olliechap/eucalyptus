//! Graph `rand_000` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4e62f5629622402c`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_000`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_000", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4e62f5629622402c;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 10: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(5)).map_err(|e| rt::at_node(10, e))?;
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 13: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 11: FloatLerp
    f.charge()?;
    let r6: f64 = rt::float_lerp(f.float(Reg(7)), r8, -3.75);
    f.set(Reg(6), Value::Float(r6));
    // node 9: call "fx.spin"
    f.charge()?;
    f.host_call(2, &[f.get(Reg(5)), Value::Float(r6)], Some(Reg(4))).map_err(|e| rt::at_node(9, e))?;
    // node 8: call "probe::turn", directly
    f.charge()?;
    let a0 = f.quat(Reg(4));
    let a1 = Vec3::ZERO;
    f.direct_call();
    let r3: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(3), Value::Vec3(r3));
    // node 7: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 14.
fn b1(f: &mut F<'_>) -> Step {
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 14: set "p.quat"
    f.charge()?;
    f.host_set(3, f.get(Reg(10))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 16.
fn b2(f: &mut F<'_>) -> Step {
    // node 18: get "p.vec2"
    f.charge()?;
    f.host_get(5, Reg(13)).map_err(|e| rt::at_node(18, e))?;
    // node 17: Vec2Add
    f.charge()?;
    let r12: Vec2 = f.vec2(Reg(13)) + f.vec2(Reg(13));
    f.set(Reg(12), Value::Vec2(r12));
    // node 16: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec2(r12)).map_err(|e| rt::at_node(16, e))?;
    // node 16: Copy
    f.charge()?;
    let r11: Vec2 = r12;
    f.set(Reg(11), Value::Vec2(r11));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    // node 20: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(15)).map_err(|e| rt::at_node(20, e))?;
    // node 19: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(15))).map_err(|e| rt::at_node(19, e))?;
    // node 19: Copy
    f.charge()?;
    f.set(Reg(14), f.get(Reg(15)));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 4, from node 21.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(6)))
}

/// Block 5, from node 21.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(6)))
}

/// Block 6, from node 22.
fn b6(f: &mut F<'_>) -> Step {
    // node 23: get "p.int"
    f.charge()?;
    f.host_get(6, Reg(16)).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    f.delay(1, f.int(Reg(16)), None)
}
