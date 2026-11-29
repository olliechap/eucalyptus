//! Graph `rand_016` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4994b13001a86635`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_016`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_016", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4994b13001a86635;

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

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    // node 10: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 9: IntMul
    f.charge()?;
    let r6: i64 = i64::wrapping_mul(r8, f.int(Reg(9)));
    f.set(Reg(6), Value::Int(r6));
    // node 8: IntDiv
    f.charge()?;
    let r5: i64 = rt::int_div(2147483648, r6);
    f.set(Reg(5), Value::Int(r5));
    // node 14: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    f.set(Reg(12), Value::Float(r12));
    let r13: i64 = f.tick();
    f.set(Reg(13), Value::Int(r13));
    // node 16: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    f.set(Reg(15), Value::Float(r15));
    let r16: i64 = f.tick();
    f.set(Reg(16), Value::Int(r16));
    // node 17: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(17)).map_err(|e| rt::at_node(17, e))?;
    // node 15: IntSub
    f.charge()?;
    let r14: i64 = i64::wrapping_sub(r16, f.int(Reg(17)));
    f.set(Reg(14), Value::Int(r14));
    // node 13: IntDiv
    f.charge()?;
    let r11: i64 = rt::int_div(r13, r14);
    f.set(Reg(11), Value::Int(r11));
    // node 18: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    f.set(Reg(18), Value::Float(r18));
    let r19: i64 = f.tick();
    f.set(Reg(19), Value::Int(r19));
    // node 12: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(r11, r19);
    f.set(Reg(10), Value::Int(r10));
    // node 7: call "probe::bump", directly
    f.charge()?;
    let a0 = r5;
    let a1 = r10;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
    let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(4), Value::Int(r4));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 19.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(3)))
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(3)))
}

/// Block 3, from node 20.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    f.set(Reg(15), Value::Float(r15));
    let r16: i64 = f.tick();
    f.set(Reg(16), Value::Int(r16));
    // node 17: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(17)).map_err(|e| rt::at_node(17, e))?;
    // node 15: IntSub
    f.charge()?;
    let r14: i64 = i64::wrapping_sub(r16, f.int(Reg(17)));
    f.set(Reg(14), Value::Int(r14));
    // node 21: Int to Float
    f.charge()?;
    let r33: f64 = rt::widen(r14);
    f.set(Reg(33), Value::Float(r33));
    // node 10: time
    f.charge()?;
    let r7: f64 = f.game_seconds();
    f.set(Reg(7), Value::Float(r7));
    let r8: i64 = f.tick();
    f.set(Reg(8), Value::Int(r8));
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 9: IntMul
    f.charge()?;
    let r6: i64 = i64::wrapping_mul(r8, f.int(Reg(9)));
    f.set(Reg(6), Value::Int(r6));
    // node 21: Int to Float
    f.charge()?;
    let r34: f64 = rt::widen(r6);
    f.set(Reg(34), Value::Float(r34));
    // node 23: Break Quat
    f.charge()?;
    let r22: f64 = f64::from(Quat::IDENTITY.x);
    f.set(Reg(22), Value::Float(r22));
    let r23: f64 = f64::from(Quat::IDENTITY.y);
    f.set(Reg(23), Value::Float(r23));
    let r24: f64 = f64::from(Quat::IDENTITY.z);
    f.set(Reg(24), Value::Float(r24));
    let r25: f64 = f64::from(Quat::IDENTITY.w);
    f.set(Reg(25), Value::Float(r25));
    // node 22: FloatAbs
    f.charge()?;
    let r21: f64 = f64::abs(r23);
    f.set(Reg(21), Value::Float(r21));
    // node 21: Make Vec4
    f.charge()?;
    let r20: Vec4 = Vec4::new(r33 as f32, r34 as f32, r21 as f32, r23 as f32);
    f.set(Reg(20), Value::Vec4(r20));
    // node 20: set "p.vec4"
    f.charge()?;
    f.host_set(2, Value::Vec4(r20)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 24.
fn b4(f: &mut F<'_>) -> Step {
    // node 28: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(29)).map_err(|e| rt::at_node(28, e))?;
    // node 27: Vec4Scale
    f.charge()?;
    let r28: Vec4 = f.vec4(Reg(29)) * 0.5;
    f.set(Reg(28), Value::Vec4(r28));
    // node 29: get "p.float"
    f.charge()?;
    f.host_get(3, Reg(30)).map_err(|e| rt::at_node(29, e))?;
    // node 26: Vec4Scale
    f.charge()?;
    let r27: Vec4 = r28 * f.float(Reg(30)) as f32;
    f.set(Reg(27), Value::Vec4(r27));
    // node 30: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(31)).map_err(|e| rt::at_node(30, e))?;
    // node 25: Vec4Sub
    f.charge()?;
    let r26: Vec4 = r27 - f.vec4(Reg(31));
    f.set(Reg(26), Value::Vec4(r26));
    // node 24: set "p.vec4"
    f.charge()?;
    f.host_set(2, Value::Vec4(r26)).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
