//! Graph `rand_107` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdf43f38e8f65d15e`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_107`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_107", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdf43f38e8f65d15e;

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

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: get "p.transform"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(9, e))?;
    // node 10: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(11)).map_err(|e| rt::at_node(12, e))?;
    // node 8: Int to Float
    f.charge()?;
    let r19: f64 = f.float(Reg(11));
    f.set(Reg(19), Value::Float(r19));
    // node 8: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(8));
    let a1 = f.vec2(Reg(9));
    let a2 = f.vec4(Reg(10));
    let a3 = r19;
    f.direct_call();
    let r7: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(7), Value::Transform(r7));
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(13)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(0, Reg(14)).map_err(|e| rt::at_node(15, e))?;
    // node 13: Make Transform
    f.charge()?;
    let r12: Transform = Transform { translation: f.vec3(Reg(13)), rotation: f.quat(Reg(14)), scale: f.vec3(Reg(13)) };
    f.set(Reg(12), Value::Transform(r12));
    // node 7: TransformMul
    f.charge()?;
    let r6: Transform = r7.mul_transform(&r12);
    f.set(Reg(6), Value::Transform(r6));
    // node 6: Break Transform
    f.charge()?;
    let r3: Vec3 = r6.translation;
    f.set(Reg(3), Value::Vec3(r3));
    let r4: Quat = r6.rotation;
    f.set(Reg(4), Value::Quat(r4));
    let r5: Vec3 = r6.scale;
    f.set(Reg(5), Value::Vec3(r5));
    // node 5: set "p.quat"
    f.charge()?;
    f.host_set(0, Value::Quat(r4)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 16.
fn b1(f: &mut F<'_>) -> Step {
    // node 17: FloatRound
    f.charge()?;
    let r16: i64 = rt::round_to_int(0.5);
    f.set(Reg(16), Value::Int(r16));
    // node 16: call "probe::bump", directly
    f.charge()?;
    let a0 = r16;
    let a1 = 5000000000;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "tag", e)))?;
    let r15: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(15), Value::Int(r15));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 18.
fn b2(f: &mut F<'_>) -> Step {
    // node 18: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 19.
fn b3(f: &mut F<'_>) -> Step {
    // node 19: set "p.int"
    f.charge()?;
    f.host_set(4, Value::Int(65536)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    // node 17: FloatRound
    f.charge()?;
    let r16: i64 = rt::round_to_int(0.5);
    f.set(Reg(16), Value::Int(r16));
    // node 21: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(18)).map_err(|e| rt::at_node(21, e))?;
    // node 20: Int to Float
    f.charge()?;
    let r24: f64 = f.float(Reg(18));
    f.set(Reg(24), Value::Float(r24));
    // node 20: call "fx.mix"
    f.charge()?;
    f.host_call(7, &[Value::Int(r16), Value::Float(r24)], Some(Reg(17))).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
