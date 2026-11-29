//! Graph `rand_137` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x59e92070480f3972`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_137`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_137", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x59e92070480f3972;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: time
    f.charge()?;
    let r8: f64 = f.game_seconds();
    f.set(Reg(8), Value::Float(r8));
    let r9: i64 = f.tick();
    f.set(Reg(9), Value::Int(r9));
    // node 9: Make Vec2
    f.charge()?;
    let r6: Vec2 = Vec2::new(f.float(Reg(7)) as f32, r8 as f32);
    f.set(Reg(6), Value::Vec2(r6));
    // node 13: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 12: Vec2Scale
    f.charge()?;
    let r10: Vec2 = f.vec2(Reg(11)) * f.float(Reg(12)) as f32;
    f.set(Reg(10), Value::Vec2(r10));
    // node 8: Vec2Dot
    f.charge()?;
    let r5: f64 = f64::from(r6.dot(r10));
    f.set(Reg(5), Value::Float(r5));
    // node 7: Ge
    f.charge()?;
    let r4: bool = r5 >= f.float(Reg(12));
    f.set(Reg(4), Value::Bool(r4));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r4 { Some(BlockId(2)) } else { Some(BlockId(4)) })
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 3, from node 15.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, true, None)
}

/// Block 4, from node 16.
fn b4(f: &mut F<'_>) -> Step {
    // node 17: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(if f.boolean(Reg(13)) { None } else { None })
}

/// Block 5, from node 18.
fn b5(f: &mut F<'_>) -> Step {
    // node 18: call "probe::twice"
    f.charge()?;
    f.host_call(4, &[], Some(Reg(14))).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 19.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(8)))
}

/// Block 7, from node 19.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(8)))
}

/// Block 8, from node 20.
fn b8(f: &mut F<'_>) -> Step {
    // node 22: get "p.transform"
    f.charge()?;
    f.host_get(6, Reg(18)).map_err(|e| rt::at_node(22, e))?;
    // node 21: Break Transform
    f.charge()?;
    let r15: Vec3 = f.transform(Reg(18)).translation;
    f.set(Reg(15), Value::Vec3(r15));
    let r16: Quat = f.transform(Reg(18)).rotation;
    f.set(Reg(16), Value::Quat(r16));
    let r17: Vec3 = f.transform(Reg(18)).scale;
    f.set(Reg(17), Value::Vec3(r17));
    // node 20: set "p.vec3"
    f.charge()?;
    f.host_set(5, Value::Vec3(r17)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 23.
fn b9(f: &mut F<'_>) -> Step {
    // node 13: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 12: Vec2Scale
    f.charge()?;
    let r10: Vec2 = f.vec2(Reg(11)) * f.float(Reg(12)) as f32;
    f.set(Reg(10), Value::Vec2(r10));
    // node 26: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(21)).map_err(|e| rt::at_node(26, e))?;
    // node 27: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(22)).map_err(|e| rt::at_node(27, e))?;
    // node 25: Vec2Add
    f.charge()?;
    let r20: Vec2 = f.vec2(Reg(21)) + f.vec2(Reg(22));
    f.set(Reg(20), Value::Vec2(r20));
    // node 24: Vec2Sub
    f.charge()?;
    let r19: Vec2 = r10 - r20;
    f.set(Reg(19), Value::Vec2(r19));
    // node 23: set "p.vec2"
    f.charge()?;
    f.host_set(2, Value::Vec2(r19)).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
