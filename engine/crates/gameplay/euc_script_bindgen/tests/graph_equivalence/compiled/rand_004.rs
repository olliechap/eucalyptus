//! Graph `rand_004` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbe8b51d89ae5ad3b`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_004`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_004", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbe8b51d89ae5ad3b;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 9: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 10: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(5));
    let a1 = f.entity(Reg(6));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(4), Value::Entity(r4));
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(2));
    let a1 = r4;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(3), Value::Entity(r3));
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(2, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 15: get "p.quat"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(15, e))?;
    // node 13: Make Transform
    f.charge()?;
    let r11: Transform = Transform { translation: f.vec3(Reg(12)), rotation: f.quat(Reg(13)), scale: f.vec3(Reg(12)) };
    f.set(Reg(11), Value::Transform(r11));
    // node 12: TransformMul
    f.charge()?;
    let r10: Transform = Transform { translation: Vec3::new(0.0, -3.25, 0.125), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 2.0, 0.5) }.mul_transform(&r11);
    f.set(Reg(10), Value::Transform(r10));
    // node 11: Break Transform
    f.charge()?;
    let r7: Vec3 = r10.translation;
    f.set(Reg(7), Value::Vec3(r7));
    let r8: Quat = r10.rotation;
    f.set(Reg(8), Value::Quat(r8));
    let r9: Vec3 = r10.scale;
    f.set(Reg(9), Value::Vec3(r9));
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(r7)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 16.
fn b1(f: &mut F<'_>) -> Step {
    // node 18: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(15)).map_err(|e| rt::at_node(18, e))?;
    // node 17: IntDiv
    f.charge()?;
    let r14: i64 = rt::int_div(f.int(Reg(1)), f.int(Reg(15)));
    f.set(Reg(14), Value::Int(r14));
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(0, r14, None)
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    // node 19: call "fx.count"
    f.charge()?;
    f.host_call(5, &[], Some(Reg(16))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 20.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(8)))
}

/// Block 4, from node 20.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(8)))
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(8)))
}

/// Block 6, from node 20.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(8)))
}

/// Block 7, from node 21.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(2, false, Some(BlockId(9)))
}

/// Block 8, from node 21.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(2, true, Some(BlockId(9)))
}

/// Block 9, from node 22.
fn b9(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.delay(3, 0, None)
}

/// Block 10, from node 23.
fn b10(f: &mut F<'_>) -> Step {
    // node 24: get "p.int"
    f.charge()?;
    f.host_get(4, Reg(17)).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    f.delay(4, f.int(Reg(17)), Some(BlockId(11)))
}

/// Block 11, from node 25.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(12)), Some(BlockId(13))]))
}

/// Block 12, from node 26.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 13, from node 27.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(5, GateAction::Enter, None)
}

/// Block 14, from node 27.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(5, GateAction::Open, None)
}

/// Block 15, from node 27.
fn b15(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(15));
    f.charge()?;
    f.gate(5, GateAction::Close, None)
}

/// Block 16, from node 27.
fn b16(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    f.gate(5, GateAction::Toggle, None)
}
