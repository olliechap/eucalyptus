//! Graph `rand_031` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa13560ab05813dc2`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_031`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_031", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa13560ab05813dc2;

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
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(6, e))?;
    // node 5: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(4));
    let a1 = true;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
    let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(3), Value::Entity(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 7: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 8: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(8, e))?;
    // node 8: Copy
    f.charge()?;
    let r5: Quat = Quat::IDENTITY;
    f.set(Reg(5), Value::Quat(r5));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    // node 10: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 9: set "p.quat"
    f.charge()?;
    f.host_set(2, f.get(Reg(6))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 11.
fn b4(f: &mut F<'_>) -> Step {
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 16: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    f.set(Reg(11), Value::Float(r11));
    let r12: i64 = f.tick();
    f.set(Reg(12), Value::Int(r12));
    // node 17: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    // node 15: IntAdd
    f.charge()?;
    let r10: i64 = i64::wrapping_add(r12, f.int(Reg(13)));
    f.set(Reg(10), Value::Int(r10));
    // node 14: IntMul
    f.charge()?;
    let r9: i64 = i64::wrapping_mul(r10, f.int(Reg(8)));
    f.set(Reg(9), Value::Int(r9));
    // node 12: IntMin
    f.charge()?;
    let r7: i64 = i64::min(f.int(Reg(8)), r9);
    f.set(Reg(7), Value::Int(r7));
    f.end_block(BlockId(4));
    f.charge()?;
    f.delay(0, r7, Some(BlockId(5)))
}

/// Block 5, from node 18.
fn b5(f: &mut F<'_>) -> Step {
    // node 18: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(18, e))?;
    // node 18: Copy
    f.charge()?;
    let r14: Quat = Quat::IDENTITY;
    f.set(Reg(14), Value::Quat(r14));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 19.
fn b6(f: &mut F<'_>) -> Step {
    // node 23: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(23)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Break Vec4
    f.charge()?;
    let r19: f64 = f64::from(f.vec4(Reg(23)).x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(f.vec4(Reg(23)).y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(f.vec4(Reg(23)).z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(f.vec4(Reg(23)).w);
    f.set(Reg(22), Value::Float(r22));
    // node 17: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    // node 21: Int to Float
    f.charge()?;
    let r33: f64 = f.float(Reg(13));
    f.set(Reg(33), Value::Float(r33));
    // node 25: get "p.vec2"
    f.charge()?;
    f.host_get(6, Reg(26)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Break Vec2
    f.charge()?;
    let r24: f64 = f64::from(f.vec2(Reg(26)).x);
    f.set(Reg(24), Value::Float(r24));
    let r25: f64 = f64::from(f.vec2(Reg(26)).y);
    f.set(Reg(25), Value::Float(r25));
    // node 21: MakeVec3
    f.charge()?;
    let r18: Vec3 = Vec3::new(r21 as f32, r33 as f32, r25 as f32);
    f.set(Reg(18), Value::Vec3(r18));
    // node 20: BreakVec3
    f.charge()?;
    let r15: f64 = f64::from(r18.x);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(r18.y);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(r18.z);
    f.set(Reg(17), Value::Float(r17));
    // node 19: set "p.float"
    f.charge()?;
    f.host_set(4, Value::Float(r17)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 7, from node 26.
fn b7(f: &mut F<'_>) -> Step {
    // node 26: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 27.
fn b8(f: &mut F<'_>) -> Step {
    // node 29: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(29)).map_err(|e| rt::at_node(29, e))?;
    // node 28: QuatFromEuler
    f.charge()?;
    let r28: Quat = rt::quat_from_euler(f.vec3(Reg(29)));
    f.set(Reg(28), Value::Quat(r28));
    // node 27: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Quat(r28)).map_err(|e| rt::at_node(27, e))?;
    // node 27: Copy
    f.charge()?;
    let r27: Quat = r28;
    f.set(Reg(27), Value::Quat(r27));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
