//! Graph `rand_148` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7ce043c2bce74b4b`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_148`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_148", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7ce043c2bce74b4b;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 8: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(4)).map_err(|e| rt::at_node(8, e))?;
    // node 9: get "p.entity"
    f.charge()?;
    f.host_get(2, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 7: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(4));
    let a1 = f.entity(Reg(5));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
    let r3: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(3), Value::Entity(r3));
    // node 6: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(r3), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 10.
fn b1(f: &mut F<'_>) -> Step {
    // node 14: get "p.vec2"
    f.charge()?;
    f.host_get(4, Reg(10)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Vec2Sub
    f.charge()?;
    let r9: Vec2 = f.vec2(Reg(10)) - f.vec2(Reg(10));
    f.set(Reg(9), Value::Vec2(r9));
    // node 12: Break Vec2
    f.charge()?;
    let r7: f64 = f64::from(r9.x);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(r9.y);
    f.set(Reg(8), Value::Float(r8));
    // node 17: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    // node 16: Vec4Scale
    f.charge()?;
    let r12: Vec4 = f.vec4(Reg(13)) * r8 as f32;
    f.set(Reg(12), Value::Vec4(r12));
    // node 15: Vec4Dot
    f.charge()?;
    let r11: f64 = f64::from(Vec4::new(0.0, 0.5, 0.125, 2.0).dot(r12));
    f.set(Reg(11), Value::Float(r11));
    // node 18: FloatMul
    f.charge()?;
    let r14: f64 = rt::float_mul(f.float(Reg(0)), 0.0);
    f.set(Reg(14), Value::Float(r14));
    // node 11: Make Vec4
    f.charge()?;
    let r6: Vec4 = Vec4::new(r8 as f32, r11 as f32, 100.0, r14 as f32);
    f.set(Reg(6), Value::Vec4(r6));
    // node 10: set "p.vec4"
    f.charge()?;
    f.host_set(3, Value::Vec4(r6)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 19.
fn b2(f: &mut F<'_>) -> Step {
    // node 18: FloatMul
    f.charge()?;
    let r14: f64 = rt::float_mul(f.float(Reg(0)), 0.0);
    f.set(Reg(14), Value::Float(r14));
    // node 19: set "p.float"
    f.charge()?;
    f.host_set(5, Value::Float(r14)).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 20.
fn b3(f: &mut F<'_>) -> Step {
    // node 21: Vec4Length
    f.charge()?;
    let r16: f64 = f64::from(Vec4::new(2.0, -3.25, 0.0, -1.0).length());
    f.set(Reg(16), Value::Float(r16));
    // node 20: call "fx.mix"
    f.charge()?;
    f.host_call(6, &[Value::Int(0), Value::Float(r16)], Some(Reg(15))).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 4, from node 22.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(8)))
}

/// Block 5, from node 22.
fn b5(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(8)))
}

/// Block 6, from node 22.
fn b6(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(8)))
}

/// Block 7, from node 22.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(8)))
}

/// Block 8, from node 23.
fn b8(f: &mut F<'_>) -> Step {
    // node 23: call "probe::twice"
    f.charge()?;
    f.host_call(7, &[], Some(Reg(17))).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 24.
fn b9(f: &mut F<'_>) -> Step {
    // node 24: call "probe::twice"
    f.charge()?;
    f.host_call(7, &[], Some(Reg(18))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
