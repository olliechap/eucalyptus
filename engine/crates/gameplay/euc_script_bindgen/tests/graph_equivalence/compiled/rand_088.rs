//! Graph `rand_088` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc04dda66a7d1305d`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_088`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_088", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc04dda66a7d1305d;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(8, e))?;
    // node 9: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(9)).map_err(|e| rt::at_node(9, e))?;
    // node 7: Vec3Sub
    f.charge()?;
    let r7: Vec3 = f.vec3(Reg(8)) - f.vec3(Reg(9));
    f.set(Reg(7), Value::Vec3(r7));
    // node 6: BreakVec3
    f.charge()?;
    let r4: f64 = f64::from(r7.x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r7.y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r7.z);
    f.set(Reg(6), Value::Float(r6));
    // node 5: MakeVec3
    f.charge()?;
    let r3: Vec3 = Vec3::new(f.float(Reg(0)) as f32, r6 as f32, 1234.5677);
    f.set(Reg(3), Value::Vec3(r3));
    // node 4: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec3(r3)).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    let r2: Vec3 = r3;
    f.set(Reg(2), Value::Vec3(r2));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3))]))
}

/// Block 2, from node 11.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(12, e))?;
    // node 13: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 11: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(11));
    let a1 = f.boolean(Reg(12));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::tag", "e", e)))?;
    let r10: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(10), Value::Entity(r10));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 3, from node 14.
fn b3(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(8, e))?;
    // node 9: get "p.vec3"
    f.charge()?;
    f.host_get(0, Reg(9)).map_err(|e| rt::at_node(9, e))?;
    // node 7: Vec3Sub
    f.charge()?;
    let r7: Vec3 = f.vec3(Reg(8)) - f.vec3(Reg(9));
    f.set(Reg(7), Value::Vec3(r7));
    // node 6: BreakVec3
    f.charge()?;
    let r4: f64 = f64::from(r7.x);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r7.y);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r7.z);
    f.set(Reg(6), Value::Float(r6));
    // node 18: time
    f.charge()?;
    let r17: f64 = f.game_seconds();
    f.set(Reg(17), Value::Float(r17));
    let r18: i64 = f.tick();
    f.set(Reg(18), Value::Int(r18));
    // node 19: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(19)).map_err(|e| rt::at_node(19, e))?;
    // node 17: call "probe::id", directly
    f.charge()?;
    let a0 = r18;
    let a1 = f.boolean(Reg(19));
    f.direct_call();
    let r16: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(16), Value::Int(r16));
    // node 16: Int to Float
    f.charge()?;
    let r28: f64 = rt::widen(r16);
    f.set(Reg(28), Value::Float(r28));
    // node 16: FloatDiv
    f.charge()?;
    let r15: f64 = rt::float_div(r28, 0.1);
    f.set(Reg(15), Value::Float(r15));
    // node 15: MakeVec3
    f.charge()?;
    let r14: Vec3 = Vec3::new(0.5, r5 as f32, r15 as f32);
    f.set(Reg(14), Value::Vec3(r14));
    // node 14: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec3(r14)).map_err(|e| rt::at_node(14, e))?;
    // node 14: Copy
    f.charge()?;
    let r13: Vec3 = r14;
    f.set(Reg(13), Value::Vec3(r13));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(12, e))?;
    // node 20: call "fx.note"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(11)), Value::Vec3(Vec3::new(1.0, 2.0, 0.125))], None).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 21.
fn b5(f: &mut F<'_>) -> Step {
    // node 18: time
    f.charge()?;
    let r17: f64 = f.game_seconds();
    f.set(Reg(17), Value::Float(r17));
    let r18: i64 = f.tick();
    f.set(Reg(18), Value::Int(r18));
    // node 19: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(19)).map_err(|e| rt::at_node(19, e))?;
    // node 17: call "probe::id", directly
    f.charge()?;
    let a0 = r18;
    let a1 = f.boolean(Reg(19));
    f.direct_call();
    let r16: i64 = crate::probe::api::id(a0, a1);
    f.set(Reg(16), Value::Int(r16));
    // node 22: Break Vec2
    f.charge()?;
    let r21: f64 = f64::from(Vec2::ZERO.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(Vec2::ZERO.y);
    f.set(Reg(22), Value::Float(r22));
    // node 21: call "fx.mix"
    f.charge()?;
    f.host_call(5, &[Value::Int(r16), Value::Float(r22)], Some(Reg(20))).map_err(|e| rt::at_node(21, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 23.
fn b6(f: &mut F<'_>) -> Step {
    // node 22: Break Vec2
    f.charge()?;
    let r21: f64 = f64::from(Vec2::ZERO.x);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(Vec2::ZERO.y);
    f.set(Reg(22), Value::Float(r22));
    // node 24: FloatRound
    f.charge()?;
    let r24: i64 = rt::round_to_int(r21);
    f.set(Reg(24), Value::Int(r24));
    // node 23: call "fx.fail"
    f.charge()?;
    f.host_call(6, &[Value::Int(r24)], Some(Reg(23))).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 25.
fn b7(f: &mut F<'_>) -> Step {
    // node 26: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(25)).map_err(|e| rt::at_node(26, e))?;
    // node 25: set "p.entity"
    f.charge()?;
    f.host_set(2, f.get(Reg(25))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
