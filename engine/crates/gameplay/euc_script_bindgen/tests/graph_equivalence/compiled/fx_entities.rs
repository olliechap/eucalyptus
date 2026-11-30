//! Graph `fx_entities` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd01033781f192a2b`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_entities`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_entities", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd01033781f192a2b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
        ])
        .variable("last", PinType::Entity, Value::Entity(None))
        .host_items(&["fx.note", "probe::tag", "p.entity"])
        .entry(1, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(0)), &[Reg(0)])
        .entry(11, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(5)), &[Reg(7)])
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(16)
        .block(17)
        .block(18)
        .block(19)
        .block(20)
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        4 => b4::<ALL>(f),
        5 => b5::<ALL>(f),
        6 => b6::<ALL>(f),
        7 => b7::<ALL>(f),
        8 => b8::<ALL>(f),
        9 => b9::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: set variable "last"
    f.charge()?;
    f.store_var(0, f.get(Reg(0))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(5), f.get(Reg(0)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 4: EntityValid
    f.charge()?;
    let r3: bool = matches!(f.get(Reg(0)), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(3), Value::Bool(r3));
    }
    // node 2: variable "last"
    f.charge()?;
    f.load_var(0, Reg(1)).map_err(|e| rt::at_node(2, e))?;
    // node 3: EntityEq
    f.charge()?;
    let r2: bool = f.get(Reg(0)) == f.get(Reg(1));
    if ALL {
        f.set(Reg(2), Value::Bool(r2));
    }
    // node 5: BoolAnd
    f.charge()?;
    let r4: bool = r3 && r2;
    if ALL {
        f.set(Reg(4), Value::Bool(r4));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r4 { Some(BlockId(2)) } else { Some(BlockId(3)) })
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(0)), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 9.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let a1 = false;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::tag", "e", e)))?;
    let r6: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(6), Value::Entity(r6));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 10.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: set "p.entity"
    f.charge()?;
    f.host_set(2, f.get(Reg(6))).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}

/// Block 5, from node 16.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: set variable "last"
    f.charge()?;
    f.store_var(0, f.get(Reg(7))).map_err(|e| rt::at_node(16, e))?;
    // node 16: Copy
    f.charge()?;
    f.set(Reg(12), f.get(Reg(7)));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 17.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: EntityValid
    f.charge()?;
    let r10: bool = matches!(f.get(Reg(7)), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(10), Value::Bool(r10));
    }
    // node 12: variable "last"
    f.charge()?;
    f.load_var(0, Reg(8)).map_err(|e| rt::at_node(12, e))?;
    // node 13: EntityEq
    f.charge()?;
    let r9: bool = f.get(Reg(7)) == f.get(Reg(8));
    if ALL {
        f.set(Reg(9), Value::Bool(r9));
    }
    // node 15: BoolAnd
    f.charge()?;
    let r11: bool = r10 && r9;
    if ALL {
        f.set(Reg(11), Value::Bool(r11));
    }
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(if r11 { Some(BlockId(7)) } else { Some(BlockId(8)) })
}

/// Block 7, from node 18.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: call "fx.note"
    f.charge()?;
    f.host_call(0, &[f.get(Reg(7)), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 19.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(7));
    let a1 = false;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::tag", "e", e)))?;
    let r13: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(13), Value::Entity(r13));
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 20.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: set "p.entity"
    f.charge()?;
    f.host_set(2, f.get(Reg(13))).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}
