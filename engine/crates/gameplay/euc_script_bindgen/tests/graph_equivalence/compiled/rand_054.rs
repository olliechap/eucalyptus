//! Graph `rand_054` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x10f4f6fbfe354d49`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_054`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_054", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x10f4f6fbfe354d49;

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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 5: call "probe::twice"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(4))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(3)))
}

/// Block 2, from node 6.
fn b2(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(3)))
}

/// Block 3, from node 7.
fn b3(f: &mut F<'_>) -> Step {
    // node 8: QuatToEuler
    f.charge()?;
    let r5: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
    f.set(Reg(5), Value::Vec3(r5));
    // node 7: call "fx.note"
    f.charge()?;
    f.host_call(1, &[Value::Entity(None), Value::Vec3(r5)], None).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 9.
fn b4(f: &mut F<'_>) -> Step {
    // node 8: QuatToEuler
    f.charge()?;
    let r5: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
    f.set(Reg(5), Value::Vec3(r5));
    // node 9: set "p.vec3"
    f.charge()?;
    f.host_set(2, Value::Vec3(r5)).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 10.
fn b5(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(3, Reg(6)).map_err(|e| rt::at_node(11, e))?;
    // node 10: set "p.vec4"
    f.charge()?;
    f.host_set(3, f.get(Reg(6))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 12.
fn b6(f: &mut F<'_>) -> Step {
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Le
    f.charge()?;
    let r7: bool = -3.75 <= f.float(Reg(8));
    f.set(Reg(7), Value::Bool(r7));
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(if r7 { None } else { None })
}

/// Block 7, from node 15.
fn b7(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(1, false, Some(BlockId(9)))
}

/// Block 8, from node 15.
fn b8(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(1, true, Some(BlockId(9)))
}

/// Block 9, from node 16.
fn b9(f: &mut F<'_>) -> Step {
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(14, e))?;
    // node 16: call "fx.wrong"
    f.charge()?;
    f.host_call(5, &[f.get(Reg(8))], Some(Reg(9))).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 17.
fn b10(f: &mut F<'_>) -> Step {
    // node 14: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(14, e))?;
    // node 13: Le
    f.charge()?;
    let r7: bool = -3.75 <= f.float(Reg(8));
    f.set(Reg(7), Value::Bool(r7));
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(if r7 { None } else { None })
}

/// Block 11, from node 18.
fn b11(f: &mut F<'_>) -> Step {
    // node 19: get "p.entity"
    f.charge()?;
    f.host_get(7, Reg(11)).map_err(|e| rt::at_node(19, e))?;
    // node 20: get "p.bool"
    f.charge()?;
    f.host_get(8, Reg(12)).map_err(|e| rt::at_node(20, e))?;
    // node 18: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(11));
    let a1 = f.boolean(Reg(12));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::tag", "e", e)))?;
    let r10: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(10), Value::Entity(r10));
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
