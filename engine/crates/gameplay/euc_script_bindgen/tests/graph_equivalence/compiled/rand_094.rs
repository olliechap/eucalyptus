//! Graph `rand_094` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4385c3dccc9efeb5`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_094`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_094", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4385c3dccc9efeb5;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(4)).map_err(|e| rt::at_node(6, e))?;
    // node 8: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(8, e))?;
    // node 7: EntityValid
    f.charge()?;
    let r5: bool = matches!(f.get(Reg(6)), Value::Entity(Some(_)));
    f.set(Reg(5), Value::Bool(r5));
    // node 5: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(4));
    let a1 = r5;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
    let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(3), Value::Entity(r3));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 9.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 10: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 11.
fn b3(f: &mut F<'_>) -> Step {
    // node 15: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(14)).map_err(|e| rt::at_node(15, e))?;
    // node 14: Break Transform
    f.charge()?;
    let r11: Vec3 = f.transform(Reg(14)).translation;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: Quat = f.transform(Reg(14)).rotation;
    f.set(Reg(12), Value::Quat(r12));
    let r13: Vec3 = f.transform(Reg(14)).scale;
    f.set(Reg(13), Value::Vec3(r13));
    // node 17: get "p.bool"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(17, e))?;
    // node 18: get "p.vec3"
    f.charge()?;
    f.host_get(6, Reg(17)).map_err(|e| rt::at_node(18, e))?;
    // node 16: call "fx.pick"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(16)), Value::Vec3(Vec3::ZERO), f.get(Reg(17))], Some(Reg(15))).map_err(|e| rt::at_node(16, e))?;
    // node 13: Make Transform
    f.charge()?;
    let r10: Transform = Transform { translation: r11, rotation: r12, scale: f.vec3(Reg(15)) };
    f.set(Reg(10), Value::Transform(r10));
    // node 12: Break Transform
    f.charge()?;
    let r7: Vec3 = r10.translation;
    f.set(Reg(7), Value::Vec3(r7));
    let r8: Quat = r10.rotation;
    f.set(Reg(8), Value::Quat(r8));
    let r9: Vec3 = r10.scale;
    f.set(Reg(9), Value::Vec3(r9));
    // node 11: call "fx.note"
    f.charge()?;
    f.host_call(2, &[Value::Entity(None), Value::Vec3(r7)], None).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 19.
fn b4(f: &mut F<'_>) -> Step {
    // node 19: emit "e2"
    f.charge()?;
    f.emit(2).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 20.
fn b5(f: &mut F<'_>) -> Step {
    // node 20: emit "e1"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 21.
fn b6(f: &mut F<'_>) -> Step {
    // node 23: FloatRound
    f.charge()?;
    let r20: i64 = rt::round_to_int(0.001);
    f.set(Reg(20), Value::Int(r20));
    // node 25: IntDiv
    f.charge()?;
    let r22: i64 = rt::int_div(r20, 0);
    f.set(Reg(22), Value::Int(r22));
    // node 24: IntSub
    f.charge()?;
    let r21: i64 = i64::wrapping_sub(r20, r22);
    f.set(Reg(21), Value::Int(r21));
    // node 22: IntRem
    f.charge()?;
    let r19: i64 = rt::int_rem(r20, r21);
    f.set(Reg(19), Value::Int(r19));
    // node 21: call "probe::bump", directly
    f.charge()?;
    let a0 = r19;
    let a1 = 1;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "tag", e)))?;
    let r18: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(18), Value::Int(r18));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}
