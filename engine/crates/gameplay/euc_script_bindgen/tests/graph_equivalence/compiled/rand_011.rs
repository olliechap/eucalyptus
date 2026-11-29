//! Graph `rand_011` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd3899d0f3427ee17`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_011`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_011", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd3899d0f3427ee17;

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
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, None)
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 9: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(3)).map_err(|e| rt::at_node(9, e))?;
    // node 8: EntityValid
    f.charge()?;
    let r2: bool = matches!(f.get(Reg(3)), Value::Entity(Some(_)));
    f.set(Reg(2), Value::Bool(r2));
    // node 7: set "p.bool"
    f.charge()?;
    f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), Some(BlockId(6)), Some(BlockId(7))]))
}

/// Block 5, from node 11.
fn b5(f: &mut F<'_>) -> Step {
    // node 13: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(6)).map_err(|e| rt::at_node(13, e))?;
    // node 14: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(14, e))?;
    // node 12: IntSub
    f.charge()?;
    let r5: i64 = i64::wrapping_sub(f.int(Reg(6)), f.int(Reg(7)));
    f.set(Reg(5), Value::Int(r5));
    // node 11: call "fx.fail"
    f.charge()?;
    f.host_call(2, &[Value::Int(r5)], Some(Reg(4))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 15.
fn b6(f: &mut F<'_>) -> Step {
    // node 17: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(17, e))?;
    // node 18: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(18, e))?;
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(9));
    let a1 = f.entity(Reg(10));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r8: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(8), Value::Entity(r8));
    // node 21: get "p.transform"
    f.charge()?;
    f.host_get(7, Reg(15)).map_err(|e| rt::at_node(21, e))?;
    // node 23: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(17)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Int to Float
    f.charge()?;
    let r21: f64 = f.float(Reg(17));
    f.set(Reg(21), Value::Float(r21));
    // node 22: Make Vec2
    f.charge()?;
    let r16: Vec2 = Vec2::new(r21 as f32, 0.0);
    f.set(Reg(16), Value::Vec2(r16));
    // node 24: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(18)).map_err(|e| rt::at_node(24, e))?;
    // node 20: Int to Float
    f.charge()?;
    let r23: f64 = f.float(Reg(17));
    f.set(Reg(23), Value::Float(r23));
    // node 20: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(15));
    let a1 = r16;
    let a2 = f.vec4(Reg(18));
    let a3 = r23;
    f.direct_call();
    let r14: Transform = crate::probe::api::place(a0, a1, a2, a3);
    f.set(Reg(14), Value::Transform(r14));
    // node 19: Break Transform
    f.charge()?;
    let r11: Vec3 = r14.translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = r14.rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = r14.scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 15: call "fx.note"
    f.charge()?;
    f.host_call(4, &[Value::Entity(r8), Value::Vec3(r11)], None).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 25.
fn b7(f: &mut F<'_>) -> Step {
    // node 26: get "p.transform"
    f.charge()?;
    f.host_get(7, Reg(19)).map_err(|e| rt::at_node(26, e))?;
    // node 25: set "p.transform"
    f.charge()?;
    f.host_set(7, f.get(Reg(19))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 27.
fn b8(f: &mut F<'_>) -> Step {
    // node 28: get "p.transform"
    f.charge()?;
    f.host_get(7, Reg(20)).map_err(|e| rt::at_node(28, e))?;
    // node 27: set "p.transform"
    f.charge()?;
    f.host_set(7, f.get(Reg(20))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
