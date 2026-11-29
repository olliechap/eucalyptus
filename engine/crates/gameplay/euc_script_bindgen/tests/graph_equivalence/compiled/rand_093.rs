//! Graph `rand_093` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x77211ab9caf3f520`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_093`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_093", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x77211ab9caf3f520;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(6, e))?;
    // node 4: EntityEq
    f.charge()?;
    let r2: bool = f.get(Reg(3)) == f.get(Reg(4));
    f.set(Reg(2), Value::Bool(r2));
    // node 3: call "probe::tag", directly
    f.charge()?;
    let a0 = None;
    let a1 = r2;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(3, rt::arg_failed("probe::tag", "e", e)))?;
    let r1: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(1), Value::Entity(r1));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 10: BreakVec3
    f.charge()?;
    let r7: f64 = f64::from(f.vec3(Reg(10)).x);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec3(Reg(10)).y);
    f.set(Reg(8), Value::Float(r8));
    let r9: f64 = f64::from(f.vec3(Reg(10)).z);
    f.set(Reg(9), Value::Float(r9));
    // node 9: Make Vec2
    f.charge()?;
    let r6: Vec2 = Vec2::new(r9 as f32, r9 as f32);
    f.set(Reg(6), Value::Vec2(r6));
    // node 14: get "p.quat"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Break Quat
    f.charge()?;
    let r12: f64 = f64::from(f.quat(Reg(16)).x);
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = f64::from(f.quat(Reg(16)).y);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(f.quat(Reg(16)).z);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(f.quat(Reg(16)).w);
    f.set(Reg(15), Value::Float(r15));
    // node 12: Make Vec2
    f.charge()?;
    let r11: Vec2 = Vec2::new(r8 as f32, r12 as f32);
    f.set(Reg(11), Value::Vec2(r11));
    // node 8: Vec2Dot
    f.charge()?;
    let r5: f64 = f64::from(r6.dot(r11));
    f.set(Reg(5), Value::Float(r5));
    // node 7: set "p.float"
    f.charge()?;
    f.host_set(2, Value::Float(r5)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 15.
fn b2(f: &mut F<'_>) -> Step {
    // node 16: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(17)).map_err(|e| rt::at_node(16, e))?;
    // node 15: set "p.transform"
    f.charge()?;
    f.host_set(5, f.get(Reg(17))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 17.
fn b3(f: &mut F<'_>) -> Step {
    // node 18: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::pick", "b", e)))?;
    let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(19), Value::Entity(r19));
    // node 5: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(5, e))?;
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(6, e))?;
    // node 4: EntityEq
    f.charge()?;
    let r2: bool = f.get(Reg(3)) == f.get(Reg(4));
    f.set(Reg(2), Value::Bool(r2));
    // node 17: call "probe::tag", directly
    f.charge()?;
    let a0 = r19;
    let a1 = r2;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::tag", "e", e)))?;
    let r18: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(18), Value::Entity(r18));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
