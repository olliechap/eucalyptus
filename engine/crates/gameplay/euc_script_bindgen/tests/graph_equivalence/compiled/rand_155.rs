//! Graph `rand_155` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x9eaf992d289d57c3`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_155`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_155", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x9eaf992d289d57c3;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 4.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 5.
fn b2(f: &mut F<'_>) -> Step {
    // node 5: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 6.
fn b3(f: &mut F<'_>) -> Step {
    // node 6: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 7.
fn b4(f: &mut F<'_>) -> Step {
    // node 10: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(3)).map_err(|e| rt::at_node(10, e))?;
    // node 12: time
    f.charge()?;
    let r5: f64 = f.game_seconds();
    f.set(Reg(5), Value::Float(r5));
    let r6: i64 = f.tick();
    f.set(Reg(6), Value::Int(r6));
    // node 13: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 14: time
    f.charge()?;
    let r9: f64 = f.game_seconds();
    f.set(Reg(9), Value::Float(r9));
    let r10: i64 = f.tick();
    f.set(Reg(10), Value::Int(r10));
    // node 11: FloatClamp
    f.charge()?;
    let r4: f64 = rt::float_clamp(r5, r7, r9);
    f.set(Reg(4), Value::Float(r4));
    // node 9: Vec3Scale
    f.charge()?;
    let r2: Vec3 = f.vec3(Reg(3)) * r4 as f32;
    f.set(Reg(2), Value::Vec3(r2));
    // node 16: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(14)).map_err(|e| rt::at_node(16, e))?;
    // node 15: Break Transform
    f.charge()?;
    let r11: Vec3 = f.transform(Reg(14)).translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = f.transform(Reg(14)).rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = f.transform(Reg(14)).scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 8: call "fx.pick"
    f.charge()?;
    f.host_call(2, &[Value::Bool(true), Value::Vec3(r2), Value::Vec3(r13)], Some(Reg(1))).map_err(|e| rt::at_node(8, e))?;
    // node 7: call "fx.note"
    f.charge()?;
    f.host_call(1, &[Value::Entity(None), f.get(Reg(1))], None).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 17.
fn b5(f: &mut F<'_>) -> Step {
    // node 21: get "p.float"
    f.charge()?;
    f.host_get(6, Reg(18)).map_err(|e| rt::at_node(21, e))?;
    // node 22: get "p.float"
    f.charge()?;
    f.host_get(6, Reg(19)).map_err(|e| rt::at_node(22, e))?;
    // node 23: time
    f.charge()?;
    let r20: f64 = f.game_seconds();
    f.set(Reg(20), Value::Float(r20));
    let r21: i64 = f.tick();
    f.set(Reg(21), Value::Int(r21));
    // node 24: time
    f.charge()?;
    let r22: f64 = f.game_seconds();
    f.set(Reg(22), Value::Float(r22));
    let r23: i64 = f.tick();
    f.set(Reg(23), Value::Int(r23));
    // node 20: Make Vec4
    f.charge()?;
    let r17: Vec4 = Vec4::new(f.float(Reg(18)) as f32, f.float(Reg(19)) as f32, r20 as f32, r22 as f32);
    f.set(Reg(17), Value::Vec4(r17));
    // node 19: Vec4Sub
    f.charge()?;
    let r16: Vec4 = r17 - r17;
    f.set(Reg(16), Value::Vec4(r16));
    // node 18: Vec4Scale
    f.charge()?;
    let r15: Vec4 = r16 * -3.75;
    f.set(Reg(15), Value::Vec4(r15));
    // node 17: set "p.vec4"
    f.charge()?;
    f.host_set(5, Value::Vec4(r15)).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
