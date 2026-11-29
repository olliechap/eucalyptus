//! Graph `rand_116` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc0dabb59f948064a`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_116`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_116", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc0dabb59f948064a;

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
        13 => b13(f),
        14 => b14(f),
        15 => b15(f),
        16 => b16(f),
        17 => b17(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, i64::MIN, Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 11: Vec4Add
    f.charge()?;
    let r9: Vec4 = f.vec4(Reg(10)) + Vec4::ZERO;
    f.set(Reg(9), Value::Vec4(r9));
    // node 10: Break Vec4
    f.charge()?;
    let r5: f64 = f64::from(r9.x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r9.y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(r9.z);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(r9.w);
    f.set(Reg(8), Value::Float(r8));
    // node 9: call "probe::scaled", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r8;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r4: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(4), Value::Float(r4));
    // node 8: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(r4)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 13.
fn b3(f: &mut F<'_>) -> Step {
    // node 13: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 14.
fn b4(f: &mut F<'_>) -> Step {
    // node 14: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 15.
fn b5(f: &mut F<'_>) -> Step {
    // node 15: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    // node 16: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 17.
fn b7(f: &mut F<'_>) -> Step {
    // node 17: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 18.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(10)))
}

/// Block 9, from node 18.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(10)))
}

/// Block 10, from node 19.
fn b10(f: &mut F<'_>) -> Step {
    // node 21: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(21, e))?;
    // node 24: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(15)).map_err(|e| rt::at_node(24, e))?;
    // node 25: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(25, e))?;
    // node 23: Vec3Add
    f.charge()?;
    let r14: Vec3 = f.vec3(Reg(15)) + f.vec3(Reg(16));
    f.set(Reg(14), Value::Vec3(r14));
    // node 12: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 11: Vec4Add
    f.charge()?;
    let r9: Vec4 = f.vec4(Reg(10)) + Vec4::ZERO;
    f.set(Reg(9), Value::Vec4(r9));
    // node 10: Break Vec4
    f.charge()?;
    let r5: f64 = f64::from(r9.x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r9.y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(r9.z);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(r9.w);
    f.set(Reg(8), Value::Float(r8));
    // node 22: Vec3Scale
    f.charge()?;
    let r13: Vec3 = r14 * r8 as f32;
    f.set(Reg(13), Value::Vec3(r13));
    // node 20: QuatRotate
    f.charge()?;
    let r11: Vec3 = f.quat(Reg(12)).rotate(r13);
    f.set(Reg(11), Value::Vec3(r11));
    // node 19: set "p.vec3"
    f.charge()?;
    f.host_set(4, Value::Vec3(r11)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 26.
fn b11(f: &mut F<'_>) -> Step {
    // node 26: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Int(0)).map_err(|e| rt::at_node(26, e))?;
    // node 26: Copy
    f.charge()?;
    let r17: i64 = 0;
    f.set(Reg(17), Value::Int(r17));
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}

/// Block 12, from node 27.
fn b12(f: &mut F<'_>) -> Step {
    // node 27: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(18))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 13, from node 28.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(15)))
}

/// Block 14, from node 28.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(15)))
}

/// Block 15, from node 29.
fn b15(f: &mut F<'_>) -> Step {
    // node 33: get "p.transform"
    f.charge()?;
    f.host_get(6, Reg(24)).map_err(|e| rt::at_node(33, e))?;
    // node 32: TransformInverse
    f.charge()?;
    let r23: Transform = f.transform(Reg(24)).inverse();
    f.set(Reg(23), Value::Transform(r23));
    // node 31: TransformInverse
    f.charge()?;
    let r22: Transform = r23.inverse();
    f.set(Reg(22), Value::Transform(r22));
    // node 30: Break Transform
    f.charge()?;
    let r19: Vec3 = r22.translation;
    f.set(Reg(19), Value::Vec3(r19));
    let r20: Quat = r22.rotation;
    f.set(Reg(20), Value::Quat(r20));
    let r21: Vec3 = r22.scale;
    f.set(Reg(21), Value::Vec3(r21));
    // node 29: set "p.quat"
    f.charge()?;
    f.host_set(5, Value::Quat(r20)).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(Some(BlockId(16)))
}

/// Block 16, from node 34.
fn b16(f: &mut F<'_>) -> Step {
    // node 34: emit "e2"
    f.charge()?;
    f.emit(2).map_err(|e| rt::at_node(34, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(None)
}

/// Block 17, from node 35.
fn b17(f: &mut F<'_>) -> Step {
    // node 36: get "p.int"
    f.charge()?;
    f.host_get(8, Reg(26)).map_err(|e| rt::at_node(36, e))?;
    // node 35: Int to Float
    f.charge()?;
    let r31: f64 = f.float(Reg(26));
    f.set(Reg(31), Value::Float(r31));
    // node 35: call "fx.wrong"
    f.charge()?;
    f.host_call(7, &[Value::Float(r31)], Some(Reg(25))).map_err(|e| rt::at_node(35, e))?;
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(None)
}
