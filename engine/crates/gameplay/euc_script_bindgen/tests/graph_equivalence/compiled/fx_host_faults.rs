//! Graph `fx_host_faults` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x23db9107dc84e6ae`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_host_faults`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_host_faults", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x23db9107dc84e6ae;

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

/// Block 0, from node 2.
fn b0(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(1)), Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(4)), Some(BlockId(5)), Some(BlockId(6)), Some(BlockId(7)), Some(BlockId(8))]))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 3: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(2)).map_err(|e| rt::at_node(3, e))?;
    // node 6: call "probe::ratio", directly
    f.charge()?;
    let a0 = 9;
    let a1 = f.int(Reg(2));
    f.direct_call();
    let r5: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(6, rt::failed("probe::ratio", e)))?;
    f.set(Reg(5), Value::Float(r5));
    // node 7: set "p.float"
    f.charge()?;
    f.host_set(0, Value::Float(r5)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 4: get "p.entity"
    f.charge()?;
    f.host_get(4, Reg(3)).map_err(|e| rt::at_node(4, e))?;
    // node 8: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = true;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
    let r6: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(6), Value::Entity(r6));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 10.
fn b3(f: &mut F<'_>) -> Step {
    // node 3: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(2)).map_err(|e| rt::at_node(3, e))?;
    // node 9: call "probe::scaled", directly
    f.charge()?;
    let a0 = f.int(Reg(2));
    let a1 = 1.5;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r7: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    f.set(Reg(7), Value::Float(r7));
    // node 10: set "p.float"
    f.charge()?;
    f.host_set(0, Value::Float(r7)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 11.
fn b4(f: &mut F<'_>) -> Step {
    // node 3: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(2)).map_err(|e| rt::at_node(3, e))?;
    // node 11: call "probe::bump", directly
    f.charge()?;
    let a0 = f.int(Reg(2));
    let a1 = f.int(Reg(2));
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::bump", "tag", e)))?;
    let r8: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(8), Value::Int(r8));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 12.
fn b5(f: &mut F<'_>) -> Step {
    // node 3: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(2)).map_err(|e| rt::at_node(3, e))?;
    // node 12: call "fx.fail"
    f.charge()?;
    f.host_call(7, &[f.get(Reg(2))], Some(Reg(9))).map_err(|e| rt::at_node(12, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 13.
fn b6(f: &mut F<'_>) -> Step {
    // node 5: get "p.float"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(5, e))?;
    // node 13: call "fx.wrong"
    f.charge()?;
    f.host_call(8, &[f.get(Reg(4))], Some(Reg(10))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 14.
fn b7(f: &mut F<'_>) -> Step {
    // node 14: call "probe::twice"
    f.charge()?;
    f.host_call(9, &[], Some(Reg(11))).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 16.
fn b8(f: &mut F<'_>) -> Step {
    // node 4: get "p.entity"
    f.charge()?;
    f.host_get(4, Reg(3)).map_err(|e| rt::at_node(4, e))?;
    // node 15: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = f.entity(Reg(3));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::pick", "b", e)))?;
    let r12: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(12), Value::Entity(r12));
    // node 16: set "p.entity"
    f.charge()?;
    f.host_set(4, Value::Entity(r12)).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
