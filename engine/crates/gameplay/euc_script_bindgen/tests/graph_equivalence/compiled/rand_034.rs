//! Graph `rand_034` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6c838ce73a6f429b`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_034`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_034", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6c838ce73a6f429b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(1.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(2.0, 0.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .delay(9)
        .host_items(&["p.transform", "fx.wrong", "p.float", "p.vec2", "probe::tag", "probe::pick", "p.entity", "probe::scaled"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(1)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(2)), &[])
        .block(6)
        .block(8)
        .delay_block(9, 0, Some(BlockId(3)))
        .block(11)
        .block(18)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(2)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set "p.transform"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 9.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: FloatRound
    f.charge()?;
    let r3: i64 = rt::round_to_int(1.0);
    if ALL {
        f.set(Reg(3), Value::Int(r3));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    f.delay(0, r3, Some(BlockId(3)))
}

/// Block 3, from node 11.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(15, e))?;
    // node 14: FloatDiv
    f.charge()?;
    let r7: f64 = rt::float_div(0.0, f.float(Reg(8)));
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 16: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(16, e))?;
    // node 13: Make Vec2
    f.charge()?;
    let r6: Vec2 = Vec2::new(r7 as f32, f.float(Reg(9)) as f32);
    if ALL {
        f.set(Reg(6), Value::Vec2(r6));
    }
    // node 17: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(17, e))?;
    // node 12: Vec2Dot
    f.charge()?;
    let r5: f64 = f64::from(r6.dot(f.vec2(Reg(10))));
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 11: call "fx.wrong"
    f.charge()?;
    f.host_call(1, &[Value::Float(r5)], Some(Reg(4))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 18.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: get "p.entity"
    f.charge()?;
    f.host_get(6, Reg(13)).map_err(|e| rt::at_node(20, e))?;
    // node 21: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(14)).map_err(|e| rt::at_node(21, e))?;
    // node 19: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(13));
    let a1 = f.entity(Reg(14));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::pick", "b", e)))?;
    let r12: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(12), Value::Entity(r12));
    }
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(15, e))?;
    // node 14: FloatDiv
    f.charge()?;
    let r7: f64 = rt::float_div(0.0, f.float(Reg(8)));
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 23: call "probe::scaled", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = 0.0;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(23, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r16: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 22: Gt
    f.charge()?;
    let r15: bool = r7 > r16;
    if ALL {
        f.set(Reg(15), Value::Bool(r15));
    }
    // node 18: call "probe::tag", directly
    f.charge()?;
    let a0 = r12;
    let a1 = r15;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::tag", "e", e)))?;
    let r11: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(11), Value::Entity(r11));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(None)
}
