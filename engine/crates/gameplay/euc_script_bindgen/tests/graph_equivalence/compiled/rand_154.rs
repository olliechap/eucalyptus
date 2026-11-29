//! Graph `rand_154` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x703f8af31324906c`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_154`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_154", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x703f8af31324906c;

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

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(6)).map_err(|e| rt::at_node(8, e))?;
    // node 7: TransformInverse
    f.charge()?;
    let r5: Transform = f.transform(Reg(6)).inverse();
    f.set(Reg(5), Value::Transform(r5));
    // node 6: TransformInverse
    f.charge()?;
    let r4: Transform = r5.inverse();
    f.set(Reg(4), Value::Transform(r4));
    // node 9: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 12: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 11: FloatMul
    f.charge()?;
    let r9: f64 = rt::float_mul(f.float(Reg(10)), 0.0);
    f.set(Reg(9), Value::Float(r9));
    // node 13: Break Quat
    f.charge()?;
    let r11: f64 = f64::from(Quat::IDENTITY.x);
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = f64::from(Quat::IDENTITY.y);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(Quat::IDENTITY.z);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(Quat::IDENTITY.w);
    f.set(Reg(14), Value::Float(r14));
    // node 15: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(18)).map_err(|e| rt::at_node(15, e))?;
    // node 14: BreakVec3
    f.charge()?;
    let r15: f64 = f64::from(f.vec3(Reg(18)).x);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(f.vec3(Reg(18)).y);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(f.vec3(Reg(18)).z);
    f.set(Reg(17), Value::Float(r17));
    // node 16: Break Vec4
    f.charge()?;
    let r19: f64 = f64::from(Vec4::ZERO.x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(Vec4::ZERO.y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(Vec4::ZERO.z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(Vec4::ZERO.w);
    f.set(Reg(22), Value::Float(r22));
    // node 10: Make Vec4
    f.charge()?;
    let r8: Vec4 = Vec4::new(r9 as f32, r13 as f32, r17 as f32, r19 as f32);
    f.set(Reg(8), Value::Vec4(r8));
    // node 5: call "probe::place", directly
    f.charge()?;
    let a0 = r4;
    let a1 = f.vec2(Reg(7));
    let a2 = r8;
    let a3 = 0.0;
    f.direct_call();
    let r3: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(3), Value::Transform(r3));
    // node 4: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Transform(r3)).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    let r2: Transform = r3;
    f.set(Reg(2), Value::Transform(r2));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 17.
fn b1(f: &mut F<'_>) -> Step {
    // node 20: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(25)).map_err(|e| rt::at_node(20, e))?;
    // node 21: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(26)).map_err(|e| rt::at_node(21, e))?;
    // node 19: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(25));
    let a1 = f.entity(Reg(26));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::pick", "b", e)))?;
    let r24: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(24), Value::Entity(r24));
    // node 18: EntityValid
    f.charge()?;
    let r23: bool = matches!(Value::Entity(r24), Value::Entity(Some(_)));
    f.set(Reg(23), Value::Bool(r23));
    // node 17: set "p.bool"
    f.charge()?;
    f.host_set(4, Value::Bool(r23)).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 22.
fn b2(f: &mut F<'_>) -> Step {
    // node 21: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(26)).map_err(|e| rt::at_node(21, e))?;
    // node 25: get "p.vec2"
    f.charge()?;
    f.host_get(1, Reg(30)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Vec2Length
    f.charge()?;
    let r29: f64 = f64::from(f.vec2(Reg(30)).length());
    f.set(Reg(29), Value::Float(r29));
    // node 16: Break Vec4
    f.charge()?;
    let r19: f64 = f64::from(Vec4::ZERO.x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(Vec4::ZERO.y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(Vec4::ZERO.z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(Vec4::ZERO.w);
    f.set(Reg(22), Value::Float(r22));
    // node 26: FloatSub
    f.charge()?;
    let r31: f64 = rt::float_sub(1e-7, r22);
    f.set(Reg(31), Value::Float(r31));
    // node 23: Ne
    f.charge()?;
    let r28: bool = r29 != r31;
    f.set(Reg(28), Value::Bool(r28));
    // node 22: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(26));
    let a1 = r28;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(22, rt::arg_failed("probe::tag", "e", e)))?;
    let r27: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(27), Value::Entity(r27));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 27.
fn b3(f: &mut F<'_>) -> Step {
    // node 16: Break Vec4
    f.charge()?;
    let r19: f64 = f64::from(Vec4::ZERO.x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(Vec4::ZERO.y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(Vec4::ZERO.z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(Vec4::ZERO.w);
    f.set(Reg(22), Value::Float(r22));
    // node 27: call "fx.wrong"
    f.charge()?;
    f.host_call(8, &[Value::Float(r20)], Some(Reg(32))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 28.
fn b4(f: &mut F<'_>) -> Step {
    // node 28: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
