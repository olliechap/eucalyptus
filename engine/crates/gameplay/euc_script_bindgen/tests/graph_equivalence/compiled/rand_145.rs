//! Graph `rand_145` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x589bd59bdde8198b`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_145`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_145", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x589bd59bdde8198b;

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
    // node 5: get "p.vec2"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 4: set "p.vec2"
    f.charge()?;
    f.host_set(0, f.get(Reg(3))).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    // node 6: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Break Vec4
    f.charge()?;
    let r6: f64 = f64::from(f.vec4(Reg(10)).x);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec4(Reg(10)).y);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec4(Reg(10)).z);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.vec4(Reg(10)).w);
    f.set(Reg(9), Value::Float(r9));
    // node 9: Lt
    f.charge()?;
    let r5: bool = 1234.5678 < r6;
    f.set(Reg(5), Value::Bool(r5));
    // node 13: get "p.vec3"
    f.charge()?;
    f.host_get(1, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(1, Reg(13)).map_err(|e| rt::at_node(14, e))?;
    // node 12: Vec3Add
    f.charge()?;
    let r11: Vec3 = f.vec3(Reg(12)) + f.vec3(Reg(13));
    f.set(Reg(11), Value::Vec3(r11));
    // node 8: call "fx.pick"
    f.charge()?;
    f.host_call(2, &[Value::Bool(r5), Value::Vec3(r11), Value::Vec3(Vec3::new(0.125, -1.0, 0.5))], Some(Reg(4))).map_err(|e| rt::at_node(8, e))?;
    // node 7: set "p.vec3"
    f.charge()?;
    f.host_set(1, f.get(Reg(4))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 15.
fn b3(f: &mut F<'_>) -> Step {
    // node 18: get "p.transform"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(18, e))?;
    // node 17: TransformInverse
    f.charge()?;
    let r15: Transform = f.transform(Reg(16)).inverse();
    f.set(Reg(15), Value::Transform(r15));
    // node 19: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(17)).map_err(|e| rt::at_node(19, e))?;
    // node 16: TransformMul
    f.charge()?;
    let r14: Transform = r15.mul_transform(&f.transform(Reg(17)));
    f.set(Reg(14), Value::Transform(r14));
    // node 15: set "p.transform"
    f.charge()?;
    f.host_set(4, Value::Transform(r14)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    // node 22: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(2));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(22, rt::arg_failed("probe::pick", "b", e)))?;
    let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(19), Value::Entity(r19));
    // node 23: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(23, e))?;
    // node 21: call "probe::pick", directly
    f.charge()?;
    let a0 = r19;
    let a1 = f.entity(Reg(20));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
    let r18: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(18), Value::Entity(r18));
    // node 20: set "p.entity"
    f.charge()?;
    f.host_set(5, Value::Entity(r18)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 24.
fn b5(f: &mut F<'_>) -> Step {
    // node 26: time
    f.charge()?;
    let r23: f64 = f.game_seconds();
    f.set(Reg(23), Value::Float(r23));
    let r24: i64 = f.tick();
    f.set(Reg(24), Value::Int(r24));
    // node 25: IntDiv
    f.charge()?;
    let r22: i64 = rt::int_div(r24, 1);
    f.set(Reg(22), Value::Int(r22));
    // node 28: FloatRound
    f.charge()?;
    let r26: i64 = rt::round_to_int(-1.0);
    f.set(Reg(26), Value::Int(r26));
    // node 27: IntSub
    f.charge()?;
    let r25: i64 = i64::wrapping_sub(r22, r26);
    f.set(Reg(25), Value::Int(r25));
    // node 24: call "probe::bump", directly
    f.charge()?;
    let a0 = r22;
    let a1 = r25;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(24, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::bump", "tag", e)))?;
    let r21: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(21), Value::Int(r21));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
