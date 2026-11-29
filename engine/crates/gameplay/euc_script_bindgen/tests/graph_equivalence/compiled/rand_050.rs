//! Graph `rand_050` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x681ab9c858655064`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_050`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_050", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x681ab9c858655064;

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
        10 => b10(f),
        11 => b11(f),
        12 => b12(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    // node 6: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(Vec3::new(2.0, 0.125, 2.0))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 7: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 8.
fn b4(f: &mut F<'_>) -> Step {
    // node 8: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 9.
fn b5(f: &mut F<'_>) -> Step {
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(12, e))?;
    // node 11: FloatRound
    f.charge()?;
    let r3: i64 = rt::round_to_int(f.float(Reg(4)));
    f.set(Reg(3), Value::Int(r3));
    // node 13: IntMul
    f.charge()?;
    let r5: i64 = i64::wrapping_mul(r3, i64::MIN);
    f.set(Reg(5), Value::Int(r5));
    // node 10: call "probe::ratio", directly
    f.charge()?;
    let a0 = r3;
    let a1 = r5;
    f.direct_call();
    let r2: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(10, rt::failed("probe::ratio", e)))?;
    f.set(Reg(2), Value::Float(r2));
    // node 9: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r2)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 14.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: call "fx.count"
    f.charge()?;
    f.host_call(3, &[], Some(Reg(6))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 15.
fn b7(f: &mut F<'_>) -> Step {
    // node 16: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(16, e))?;
    // node 15: set "p.vec3"
    f.charge()?;
    f.host_set(0, f.get(Reg(7))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 17.
fn b8(f: &mut F<'_>) -> Step {
    // node 16: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(16, e))?;
    // node 17: set "p.vec3"
    f.charge()?;
    f.host_set(0, f.get(Reg(7))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}

/// Block 9, from node 18.
fn b9(f: &mut F<'_>) -> Step {
    // node 18: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 19.
fn b10(f: &mut F<'_>) -> Step {
    // node 20: get "p.transform"
    f.charge()?;
    f.host_get(5, Reg(8)).map_err(|e| rt::at_node(20, e))?;
    // node 19: set "p.transform"
    f.charge()?;
    f.host_set(5, f.get(Reg(8))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 21.
fn b11(f: &mut F<'_>) -> Step {
    // node 16: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(16, e))?;
    // node 22: QuatFromEuler
    f.charge()?;
    let r9: Quat = rt::quat_from_euler(f.vec3(Reg(7)));
    f.set(Reg(9), Value::Quat(r9));
    // node 21: set "p.quat"
    f.charge()?;
    f.host_set(6, Value::Quat(r9)).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(Some(BlockId(12)))
}

/// Block 12, from node 23.
fn b12(f: &mut F<'_>) -> Step {
    // node 24: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(10)).map_err(|e| rt::at_node(24, e))?;
    // node 16: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(7)).map_err(|e| rt::at_node(16, e))?;
    // node 28: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(19)).map_err(|e| rt::at_node(28, e))?;
    // node 29: get "p.int"
    f.charge()?;
    f.host_get(9, Reg(20)).map_err(|e| rt::at_node(29, e))?;
    // node 27: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(20));
    f.set(Reg(23), Value::Float(r23));
    // node 27: QuatFromAxisAngle
    f.charge()?;
    let r18: Quat = rt::quat_from_axis_angle(f.vec3(Reg(19)), r23 as f32);
    f.set(Reg(18), Value::Quat(r18));
    // node 26: Break Quat
    f.charge()?;
    let r14: f64 = f64::from(r18.x);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(r18.y);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(r18.z);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(r18.w);
    f.set(Reg(17), Value::Float(r17));
    // node 25: wind
    f.charge()?;
    let wind = f.wind(f.vec3(Reg(7)), r16 as f32);
    let r11: Vec3 = wind.0;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: f64 = wind.1;
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = wind.2;
    f.set(Reg(13), Value::Float(r13));
    // node 23: call "fx.note"
    f.charge()?;
    f.host_call(7, &[f.get(Reg(10)), Value::Vec3(r11)], None).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(None)
}
