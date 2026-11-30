//! Graph `rand_002` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x087261ccfef6b853`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_002`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_002", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x087261ccfef6b853;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(1),
            Value::Int(1),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(1.0, -3.25, 0.125, 0.5)))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .variable("v3", PinType::Int, Value::Int(0))
        .delay(8)
        .host_items(&["p.bool", "probe::bump", "probe::poke", "p.transform", "probe::place", "p.vec4", "p.vec2", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .delay_block(8, 0, Some(BlockId(2)))
        .block(9)
        .block(14)
        .block(15)
        .block(16)
        .block(18)
        .block(19)
        .block(20)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(4))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(3), f.get(Reg(4)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.delay(0, f.int(Reg(1)), Some(BlockId(2)))
}

/// Block 2, from node 9.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: get "p.bool"
    f.charge()?;
    f.host_get(0, Reg(8)).map_err(|e| rt::at_node(13, e))?;
    // node 12: BoolXor
    f.charge()?;
    let r7: bool = f.boolean(Reg(8)) ^ f.boolean(Reg(8));
    if ALL {
        f.set(Reg(7), Value::Bool(r7));
    }
    // node 11: BoolNot
    f.charge()?;
    let r6: bool = !r7;
    if ALL {
        f.set(Reg(6), Value::Bool(r6));
    }
    // node 10: BoolAnd
    f.charge()?;
    let r5: bool = r6 && f.boolean(Reg(8));
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r5 { None } else { None })
}

/// Block 3, from node 14.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), Some(BlockId(7)), None]))
}

/// Block 4, from node 15.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), Some(BlockId(6))]))
}

/// Block 5, from node 16.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(f.int(Reg(1)), 1);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 16: call "probe::bump", directly
    f.charge()?;
    let a0 = f.int(Reg(1));
    let a1 = r10;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "tag", e)))?;
    let r9: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 18.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}

/// Block 7, from node 19.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 20.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: get "p.transform"
    f.charge()?;
    f.host_get(3, Reg(14)).map_err(|e| rt::at_node(24, e))?;
    // node 25: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(15)).map_err(|e| rt::at_node(25, e))?;
    // node 26: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(26, e))?;
    // node 17: IntMul
    f.charge()?;
    let r10: i64 = i64::wrapping_mul(f.int(Reg(1)), 1);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 23: Int to Float
    f.charge()?;
    let r24: f64 = rt::widen(r10);
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    // node 23: call "probe::place", directly
    f.charge()?;
    let a0 = f.transform(Reg(14));
    let a1 = f.vec2(Reg(15));
    let a2 = f.vec4(Reg(16));
    let a3 = r24;
    f.direct_call();
    let r13: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(13), Value::Transform(r13));
    }
    // node 27: get "p.vec2"
    f.charge()?;
    f.host_get(6, Reg(17)).map_err(|e| rt::at_node(27, e))?;
    // node 29: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(19)).map_err(|e| rt::at_node(29, e))?;
    // node 30: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(20)).map_err(|e| rt::at_node(30, e))?;
    // node 28: Vec4Sub
    f.charge()?;
    let r18: Vec4 = f.vec4(Reg(19)) - f.vec4(Reg(20));
    if ALL {
        f.set(Reg(18), Value::Vec4(r18));
    }
    // node 31: get "p.float"
    f.charge()?;
    f.host_get(7, Reg(21)).map_err(|e| rt::at_node(31, e))?;
    // node 22: call "probe::place", directly
    f.charge()?;
    let a0 = r13;
    let a1 = f.vec2(Reg(17));
    let a2 = r18;
    let a3 = f.float(Reg(21));
    f.direct_call();
    let r12: Transform = crate::probe::api::place(a0, a1, a2, a3);
    if ALL {
        f.set(Reg(12), Value::Transform(r12));
    }
    // node 21: TransformInverse
    f.charge()?;
    let r11: Transform = r12.inverse();
    if ALL {
        f.set(Reg(11), Value::Transform(r11));
    }
    // node 20: set "p.transform"
    f.charge()?;
    f.host_set(3, Value::Transform(r11)).map_err(|e| rt::at_node(20, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
