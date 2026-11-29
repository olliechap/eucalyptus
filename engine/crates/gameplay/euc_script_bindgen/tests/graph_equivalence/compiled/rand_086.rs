//! Graph `rand_086` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x93c57bbc38e84c18`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_086`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_086", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x93c57bbc38e84c18;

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
    f.end_block(BlockId(0));
    f.charge()?;
    f.delay(0, f.int(Reg(1)), Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(6)).map_err(|e| rt::at_node(9, e))?;
    // node 8: Vec2Sub
    f.charge()?;
    let r5: Vec2 = f.vec2(Reg(6)) - Vec2::new(-1.0, 0.0);
    f.set(Reg(5), Value::Vec2(r5));
    // node 7: Vec2Length
    f.charge()?;
    let r4: f64 = f64::from(r5.length());
    f.set(Reg(4), Value::Float(r4));
    // node 6: Make Vec2
    f.charge()?;
    let r3: Vec2 = Vec2::new(r4 as f32, f.float(Reg(0)) as f32);
    f.set(Reg(3), Value::Vec2(r3));
    // node 5: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Vec2(r3)).map_err(|e| rt::at_node(5, e))?;
    // node 5: Copy
    f.charge()?;
    let r2: Vec2 = r3;
    f.set(Reg(2), Value::Vec2(r2));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = f.entity(Reg(10));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = r9;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(7), Value::Entity(r7));
    // node 10: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r7)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 15.
fn b3(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 13: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(8));
    let a1 = f.entity(Reg(10));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 15: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r9)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 16.
fn b4(f: &mut F<'_>) -> Step {
    // node 20: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(17)).map_err(|e| rt::at_node(20, e))?;
    // node 19: Break Quat
    f.charge()?;
    let r13: f64 = f64::from(f.quat(Reg(17)).x);
    f.set(Reg(13), Value::Float(r13));
    let r14: f64 = f64::from(f.quat(Reg(17)).y);
    f.set(Reg(14), Value::Float(r14));
    let r15: f64 = f64::from(f.quat(Reg(17)).z);
    f.set(Reg(15), Value::Float(r15));
    let r16: f64 = f64::from(f.quat(Reg(17)).w);
    f.set(Reg(16), Value::Float(r16));
    // node 18: call "probe::scaled", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r15;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r12: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(12), Value::Float(r12));
    // node 21: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    f.set(Reg(18), Value::Float(r18));
    let r19: i64 = f.tick();
    f.set(Reg(19), Value::Int(r19));
    // node 22: time
    f.charge()?;
    let r20: f64 = f.game_seconds();
    f.set(Reg(20), Value::Float(r20));
    let r21: i64 = f.tick();
    f.set(Reg(21), Value::Int(r21));
    // node 17: Make Vec4
    f.charge()?;
    let r11: Vec4 = Vec4::new(r12 as f32, r12 as f32, r18 as f32, r20 as f32);
    f.set(Reg(11), Value::Vec4(r11));
    // node 16: set "p.vec4"
    f.charge()?;
    f.host_set(2, Value::Vec4(r11)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
