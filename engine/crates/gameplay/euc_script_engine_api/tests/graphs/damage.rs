//! Graph `damage` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `6c1c08d1482f6e4c1574d2504ad0622d`, program fingerprint `0x2832f1cf3424a6e2`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `damage`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<euc_ecs::World> = CompiledGraph::new("damage", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2832f1cf3424a6e2;

type F<'r> = Frame<'r, euc_ecs::World>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x6c1c08d1482f6e4c1574d2504ad0622d, 0, 1)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(42.5),
        ])
        .variable("target", PinType::Entity, Value::Entity(None))
        .variable("attribute", PinType::Int, Value::Int(1))
        .variable("health", PinType::Float, Value::Float(0.0))
        .variable("alive", PinType::Bool, Value::Bool(false))
        .variable("current", PinType::Float, Value::Float(0.0))
        .variable("base", PinType::Float, Value::Float(0.0))
        .variable("revived", PinType::Bool, Value::Bool(false))
        .host_items(&["euc_gameplay::damage::is_alive", "euc_gameplay::damage::revive", "euc_gameplay::damage::health", "euc_gameplay::attributes::current", "euc_gameplay::attributes::base"])
        .events(&["read"])
        .entry(7, EntryEvent::Tick, Some(BlockId(0)), &[Reg(6), Reg(7)])
        .entry(12, EntryEvent::Custom { name: "read".to_string() }, Some(BlockId(4)), &[])
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(13)
        .block(14)
        .block(15)
        .block(16)
        .capability(HostCapability::CallFunction("euc_gameplay::attributes::base".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::attributes::current".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::damage::health".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::damage::is_alive".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::damage::revive".to_string()))
        .capability(HostCapability::EmitEvents)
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 8.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 1: variable "target"
    f.charge()?;
    f.load_var(0, Reg(0)).map_err(|e| rt::at_node(1, e))?;
    // node 3: call "euc_gameplay::damage::is_alive", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(3, rt::arg_failed("euc_gameplay::damage::is_alive", "target", e)))?;
    let r2: bool = euc_gameplay::script_api::damage::is_alive(rt::lend(&*cx), a0);
    if ALL {
        f.set(Reg(2), Value::Bool(r2));
    }
    // node 8: set variable "alive"
    f.charge()?;
    f.store_var(3, Value::Bool(r2)).map_err(|e| rt::at_node(8, e))?;
    // node 8: Copy
    f.charge()?;
    let r8: bool = r2;
    if ALL {
        f.set(Reg(8), Value::Bool(r8));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 9.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 1: variable "target"
    f.charge()?;
    f.load_var(0, Reg(0)).map_err(|e| rt::at_node(1, e))?;
    // node 3: call "euc_gameplay::damage::is_alive", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(3, rt::arg_failed("euc_gameplay::damage::is_alive", "target", e)))?;
    let r2: bool = euc_gameplay::script_api::damage::is_alive(rt::lend(&*cx), a0);
    if ALL {
        f.set(Reg(2), Value::Bool(r2));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r2 { Some(BlockId(7)) } else { Some(BlockId(2)) })
}

/// Block 2, from node 10.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 1: variable "target"
    f.charge()?;
    f.load_var(0, Reg(0)).map_err(|e| rt::at_node(1, e))?;
    // node 10: call "euc_gameplay::damage::revive", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let a1 = 42.5;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(10, rt::arg_failed("euc_gameplay::damage::revive", "target", e)))?;
    let a1 = a1 as f32;
    let r9: bool = euc_gameplay::revive(rt::lend_mut(cx), a0, a1);
    f.set(Reg(9), Value::Bool(r9));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 11.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: set variable "revived"
    f.charge()?;
    f.store_var(6, f.get(Reg(9))).map_err(|e| rt::at_node(11, e))?;
    // node 11: Copy
    f.charge()?;
    f.set(Reg(10), f.get(Reg(9)));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 4, from node 13.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 1: variable "target"
    f.charge()?;
    f.load_var(0, Reg(0)).map_err(|e| rt::at_node(1, e))?;
    // node 4: call "euc_gameplay::damage::health", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(4, rt::arg_failed("euc_gameplay::damage::health", "target", e)))?;
    let r3: f64 = f64::from(euc_gameplay::script_api::damage::health(rt::lend(&*cx), a0).map_err(|e| rt::at_node(4, rt::failed("euc_gameplay::damage::health", e)))?);
    if ALL {
        f.set(Reg(3), Value::Float(r3));
    }
    // node 13: set variable "health"
    f.charge()?;
    f.store_var(2, Value::Float(r3)).map_err(|e| rt::at_node(13, e))?;
    // node 13: Copy
    f.charge()?;
    let r11: f64 = r3;
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 14.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 1: variable "target"
    f.charge()?;
    f.load_var(0, Reg(0)).map_err(|e| rt::at_node(1, e))?;
    // node 2: variable "attribute"
    f.charge()?;
    f.load_var(1, Reg(1)).map_err(|e| rt::at_node(2, e))?;
    // node 5: call "euc_gameplay::attributes::current", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let a1 = f.int(Reg(1));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("euc_gameplay::attributes::current", "entity", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(5, rt::arg_failed("euc_gameplay::attributes::current", "attribute", e)))?;
    let r4: f64 = f64::from(euc_gameplay::script_api::attributes::current(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(5, rt::failed("euc_gameplay::attributes::current", e)))?);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 14: set variable "current"
    f.charge()?;
    f.store_var(4, Value::Float(r4)).map_err(|e| rt::at_node(14, e))?;
    // node 14: Copy
    f.charge()?;
    let r12: f64 = r4;
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 15.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 1: variable "target"
    f.charge()?;
    f.load_var(0, Reg(0)).map_err(|e| rt::at_node(1, e))?;
    // node 2: variable "attribute"
    f.charge()?;
    f.load_var(1, Reg(1)).map_err(|e| rt::at_node(2, e))?;
    // node 6: call "euc_gameplay::attributes::base", directly
    f.charge()?;
    let a0 = f.entity(Reg(0));
    let a1 = f.int(Reg(1));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(6, rt::arg_failed("euc_gameplay::attributes::base", "entity", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(6, rt::arg_failed("euc_gameplay::attributes::base", "attribute", e)))?;
    let r5: f64 = f64::from(euc_gameplay::script_api::attributes::base(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(6, rt::failed("euc_gameplay::attributes::base", e)))?);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 15: set variable "base"
    f.charge()?;
    f.store_var(5, Value::Float(r5)).map_err(|e| rt::at_node(15, e))?;
    // node 15: Copy
    f.charge()?;
    let r13: f64 = r5;
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 16.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: emit "read"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(16, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
