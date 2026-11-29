//! Graph `rand_056` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0ff00939e09efa7d`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_056`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_056", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0ff00939e09efa7d;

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
    // node 7: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(3))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1(f: &mut F<'_>) -> Step {
    // node 8: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    // node 13: get "p.entity"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(13, e))?;
    // node 12: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = f.entity(Reg(7));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 11: EntityValid
    f.charge()?;
    let r5: bool = matches!(Value::Entity(r6), Value::Entity(Some(_)));
    f.set(Reg(5), Value::Bool(r5));
    // node 10: BoolXor
    f.charge()?;
    let r4: bool = r5 ^ true;
    f.set(Reg(4), Value::Bool(r4));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r4 { None } else { None })
}

/// Block 3, from node 14.
fn b3(f: &mut F<'_>) -> Step {
    // node 18: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(13)).map_err(|e| rt::at_node(18, e))?;
    // node 19: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(14)).map_err(|e| rt::at_node(19, e))?;
    // node 17: Int to Float
    f.charge()?;
    let r25: f64 = f.float(Reg(14));
    f.set(Reg(25), Value::Float(r25));
    // node 17: Make Vec2
    f.charge()?;
    let r12: Vec2 = Vec2::new(f.float(Reg(13)) as f32, r25 as f32);
    f.set(Reg(12), Value::Vec2(r12));
    // node 16: Break Vec2
    f.charge()?;
    let r10: f64 = f64::from(r12.x);
    f.set(Reg(10), Value::Float(r10));
    let r11: f64 = f64::from(r12.y);
    f.set(Reg(11), Value::Float(r11));
    // node 15: FloatSub
    f.charge()?;
    let r9: f64 = rt::float_sub(r10, 0.5);
    f.set(Reg(9), Value::Float(r9));
    // node 14: call "fx.wrong"
    f.charge()?;
    f.host_call(4, &[Value::Float(r9)], Some(Reg(8))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    // node 24: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    f.set(Reg(18), Value::Float(r18));
    let r19: i64 = f.tick();
    f.set(Reg(19), Value::Int(r19));
    // node 23: Vec3Scale
    f.charge()?;
    let r17: Vec3 = Vec3::new(-1.0, 0.5, 0.0) * r18 as f32;
    f.set(Reg(17), Value::Vec3(r17));
    // node 22: Vec3Length
    f.charge()?;
    let r16: f64 = f64::from(r17.length());
    f.set(Reg(16), Value::Float(r16));
    // node 25: IntMul
    f.charge()?;
    let r20: i64 = i64::wrapping_mul(r19, 0);
    f.set(Reg(20), Value::Int(r20));
    // node 21: Int to Float
    f.charge()?;
    let r29: f64 = rt::widen(r20);
    f.set(Reg(29), Value::Float(r29));
    // node 26: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(21)).map_err(|e| rt::at_node(26, e))?;
    // node 21: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(21));
    f.set(Reg(30), Value::Float(r30));
    // node 27: time
    f.charge()?;
    let r22: f64 = f.game_seconds();
    f.set(Reg(22), Value::Float(r22));
    let r23: i64 = f.tick();
    f.set(Reg(23), Value::Int(r23));
    // node 21: Make Vec4
    f.charge()?;
    let r15: Vec4 = Vec4::new(r16 as f32, r29 as f32, r30 as f32, r22 as f32);
    f.set(Reg(15), Value::Vec4(r15));
    // node 20: set "p.vec4"
    f.charge()?;
    f.host_set(6, Value::Vec4(r15)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
