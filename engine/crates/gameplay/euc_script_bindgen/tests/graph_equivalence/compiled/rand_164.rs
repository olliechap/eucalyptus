//! Graph `rand_164` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x765db25e58474484`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_164`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_164", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x765db25e58474484;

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

/// Block 0, from node 7.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(2)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 8: call "fx.fail"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(1))], Some(Reg(4))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 9.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 4, from node 10.
fn b4(f: &mut F<'_>) -> Step {
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(3, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = f.entity(Reg(7));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(6), Value::Entity(r6));
    // node 13: Gt
    f.charge()?;
    let r8: bool = 0.0 > 0.0;
    f.set(Reg(8), Value::Bool(r8));
    // node 10: call "probe::tag", directly
    f.charge()?;
    let a0 = r6;
    let a1 = r8;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(10, rt::arg_failed("probe::tag", "e", e)))?;
    let r5: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(5), Value::Entity(r5));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 14.
fn b5(f: &mut F<'_>) -> Step {
    // node 15: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(9)).map_err(|e| rt::at_node(15, e))?;
    // node 14: set "p.quat"
    f.charge()?;
    f.host_set(4, f.get(Reg(9))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 16.
fn b6(f: &mut F<'_>) -> Step {
    // node 16: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 17.
fn b7(f: &mut F<'_>) -> Step {
    // node 17: call "probe::twice"
    f.charge()?;
    f.host_call(5, &[], Some(Reg(10))).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 18.
fn b8(f: &mut F<'_>) -> Step {
    // node 20: get "p.vec3"
    f.charge()?;
    f.host_get(7, Reg(12)).map_err(|e| rt::at_node(20, e))?;
    // node 19: Vec3Dot
    f.charge()?;
    let r11: f64 = f64::from(f.vec3(Reg(12)).dot(Vec3::new(-1.0, 2.0, 0.0)));
    f.set(Reg(11), Value::Float(r11));
    // node 18: set "p.float"
    f.charge()?;
    f.host_set(6, Value::Float(r11)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
