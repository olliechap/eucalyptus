//! Graph `rand_188` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcea8af06ea2cf1e4`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_188`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_188", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcea8af06ea2cf1e4;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 7: QuatFromEuler
    f.charge()?;
    let r7: Quat = rt::quat_from_euler(Vec3::new(-1.0, 0.125, -3.25));
    f.set(Reg(7), Value::Quat(r7));
    // node 6: Break Quat
    f.charge()?;
    let r3: f64 = f64::from(r7.x);
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = f64::from(r7.y);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r7.z);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r7.w);
    f.set(Reg(6), Value::Float(r6));
    // node 5: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[Value::Float(r4)], Some(Reg(2))).map_err(|e| rt::at_node(5, e))?;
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
    Ok(None)
}

/// Block 2, from node 9.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(4)))
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(4)))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 10: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec2(Vec2::ZERO)).map_err(|e| rt::at_node(10, e))?;
    // node 10: Copy
    f.charge()?;
    let r8: Vec2 = Vec2::ZERO;
    f.set(Reg(8), Value::Vec2(r8));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 11.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(6)), Some(BlockId(7))]))
}

/// Block 6, from node 12.
fn b6(f: &mut F<'_>) -> Step {
    // node 12: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 13.
fn b7(f: &mut F<'_>) -> Step {
    // node 15: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(15, e))?;
    // node 14: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(10));
    let a1 = f.entity(Reg(10));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(9), Value::Entity(r9));
    // node 13: set "p.entity"
    f.charge()?;
    f.host_set(2, Value::Entity(r9)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 16.
fn b8(f: &mut F<'_>) -> Step {
    // node 16: set "p.vec3"
    f.charge()?;
    f.host_set(4, Value::Vec3(Vec3::new(-1.0, -1.0, 0.125))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 17.
fn b9(f: &mut F<'_>) -> Step {
    // node 7: QuatFromEuler
    f.charge()?;
    let r7: Quat = rt::quat_from_euler(Vec3::new(-1.0, 0.125, -3.25));
    f.set(Reg(7), Value::Quat(r7));
    // node 6: Break Quat
    f.charge()?;
    let r3: f64 = f64::from(r7.x);
    f.set(Reg(3), Value::Float(r3));
    let r4: f64 = f64::from(r7.y);
    f.set(Reg(4), Value::Float(r4));
    let r5: f64 = f64::from(r7.z);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(r7.w);
    f.set(Reg(6), Value::Float(r6));
    // node 18: MakeVec3
    f.charge()?;
    let r11: Vec3 = Vec3::new(-42.125, r6 as f32, f.float(Reg(0)) as f32);
    f.set(Reg(11), Value::Vec3(r11));
    // node 17: set "p.vec3"
    f.charge()?;
    f.host_set(4, Value::Vec3(r11)).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 19.
fn b10(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(12))]))
}

/// Block 11, from node 20.
fn b11(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 12, from node 20.
fn b12(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(12));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 13, from node 20.
fn b13(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 14, from node 20.
fn b14(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(14));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}
