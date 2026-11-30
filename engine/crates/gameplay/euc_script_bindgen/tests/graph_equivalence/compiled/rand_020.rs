//! Graph `rand_020` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1e4643ade7d4ea70`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_020`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_020", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1e4643ade7d4ea70;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Vec2(Vec2::new(10.0, 2.0)),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 1.0, 10.0, 10.0)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .do_once(8, false)
        .gate(11, false)
        .host_items(&["p.vec4", "fx.mix", "p.int", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(0)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(1)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(6)), &[])
        .block(6)
        .block(8)
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(11)
        .block(11)
        .block(11)
        .block(12)
        .block(13)
        .block(24)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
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
        10 => b10::<ALL>(f),
        11 => b11::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 6: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(4))).map_err(|e| rt::at_node(6, e))?;
    // node 6: Copy
    f.charge()?;
    f.set(Reg(3), f.get(Reg(4)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(3)))
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(3)))
}

/// Block 3, from node 9.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(if false { Some(BlockId(4)) } else { None })
}

/// Block 4, from node 10.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 5, from node 11.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(9)))
}

/// Block 6, from node 11.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(9)))
}

/// Block 7, from node 11.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(9)))
}

/// Block 8, from node 11.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(9)))
}

/// Block 9, from node 12.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(10)), Some(BlockId(11))]))
}

/// Block 10, from node 13.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(17, e))?;
    // node 16: IntMul
    f.charge()?;
    let r8: i64 = i64::wrapping_mul(f.int(Reg(9)), f.int(Reg(1)));
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 15: IntMin
    f.charge()?;
    let r7: i64 = i64::min(f.int(Reg(1)), r8);
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 20: time
    f.charge()?;
    let r12: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: i64 = f.tick();
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 19: FloatNeg
    f.charge()?;
    let r11: f64 = -r12;
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    // node 18: FloatRound
    f.charge()?;
    let r10: i64 = rt::round_to_int(r11);
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 14: IntRem
    f.charge()?;
    let r6: i64 = rt::int_rem(r7, r10);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 23: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(17)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Vec2Add
    f.charge()?;
    let r16: Vec2 = Vec2::new(10.0, 2.0) + f.vec2(Reg(17));
    if ALL {
        f.set(Reg(16), Value::Vec2(r16));
    }
    // node 21: Break Vec2
    f.charge()?;
    let r14: f64 = f64::from(r16.x);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(r16.y);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    // node 13: call "fx.mix"
    f.charge()?;
    f.host_call(1, &[Value::Int(r6), Value::Float(r14)], Some(Reg(5))).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}

/// Block 11, from node 24.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(18)).map_err(|e| rt::at_node(25, e))?;
    // node 24: set "p.vec4"
    f.charge()?;
    f.host_set(0, f.get(Reg(18))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
