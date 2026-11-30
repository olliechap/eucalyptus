//! Graph `rand_018` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd9e57336c46f2158`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_018`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_018", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd9e57336c46f2158;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .gate(4, false)
        .do_once(14, true)
        .delay(15)
        .do_once(30, false)
        .host_items(&["p.quat", "fx.spin", "p.vec4", "p.int", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(1)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(7)), &[Reg(2)])
        .block(4)
        .block(4)
        .block(4)
        .block(4)
        .block(5)
        .block(14)
        .block(14)
        .delay_block(15, 2, Some(BlockId(8)))
        .block(26)
        .block(28)
        .block(30)
        .block(30)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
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

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(4)))
}

/// Block 1, from node 4.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(4)))
}

/// Block 2, from node 4.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(4)))
}

/// Block 3, from node 4.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(4)))
}

/// Block 4, from node 5.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(4)).map_err(|e| rt::at_node(7, e))?;
    // node 10: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 9: Vec4Sub
    f.charge()?;
    let r6: Vec4 = f.vec4(Reg(7)) - f.vec4(Reg(8));
    if ALL {
        f.set(Reg(6), Value::Vec4(r6));
    }
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(10));
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    // node 12: Vec4Scale
    f.charge()?;
    let r9: Vec4 = Vec4::ZERO * r30 as f32;
    if ALL {
        f.set(Reg(9), Value::Vec4(r9));
    }
    // node 8: Vec4Dot
    f.charge()?;
    let r5: f64 = f64::from(r6.dot(r9));
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 6: call "fx.spin"
    f.charge()?;
    f.host_call(1, &[f.get(Reg(4)), Value::Float(r5)], Some(Reg(3))).map_err(|e| rt::at_node(6, e))?;
    // node 5: set "p.quat"
    f.charge()?;
    f.host_set(0, f.get(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 14.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 6, from node 14.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.do_once(1, true, None)
}

/// Block 7, from node 15.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: i64 = f.tick();
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 13: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 18: IntMin
    f.charge()?;
    let r13: i64 = i64::min(r15, f.int(Reg(10)));
    if ALL {
        f.set(Reg(13), Value::Int(r13));
    }
    // node 17: IntMax
    f.charge()?;
    let r12: i64 = i64::max(r13, r13);
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 22: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(18)).map_err(|e| rt::at_node(22, e))?;
    // node 23: time
    f.charge()?;
    let r19: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    let r20: i64 = f.tick();
    if ALL {
        f.set(Reg(20), Value::Int(r20));
    }
    // node 21: IntSub
    f.charge()?;
    let r17: i64 = i64::wrapping_sub(f.int(Reg(18)), r20);
    if ALL {
        f.set(Reg(17), Value::Int(r17));
    }
    // node 25: get "p.int"
    f.charge()?;
    f.host_get(3, Reg(22)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Int to Float
    f.charge()?;
    let r31: f64 = f.float(Reg(22));
    if ALL {
        f.set(Reg(31), Value::Float(r31));
    }
    // node 24: FloatRound
    f.charge()?;
    let r21: i64 = rt::round_to_int(r31);
    if ALL {
        f.set(Reg(21), Value::Int(r21));
    }
    // node 20: IntMul
    f.charge()?;
    let r16: i64 = i64::wrapping_mul(r17, r21);
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 16: IntMin
    f.charge()?;
    let r11: i64 = i64::min(r12, r16);
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    f.end_block(BlockId(7));
    f.charge()?;
    f.delay(2, r11, Some(BlockId(8)))
}

/// Block 8, from node 26.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: EntityValid
    f.charge()?;
    let r23: bool = matches!(f.get(Reg(2)), Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(23), Value::Bool(r23));
    }
    // node 26: set "p.bool"
    f.charge()?;
    f.host_set(4, Value::Bool(r23)).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 28.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 29: Break Vec4
    f.charge()?;
    let r25: f64 = f64::from(f.vec4(Reg(8)).x);
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    let r26: f64 = f64::from(f.vec4(Reg(8)).y);
    if ALL {
        f.set(Reg(26), Value::Float(r26));
    }
    let r27: f64 = f64::from(f.vec4(Reg(8)).z);
    if ALL {
        f.set(Reg(27), Value::Float(r27));
    }
    let r28: f64 = f64::from(f.vec4(Reg(8)).w);
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    // node 28: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Float(r28)).map_err(|e| rt::at_node(28, e))?;
    // node 28: Copy
    f.charge()?;
    let r24: f64 = r28;
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 10, from node 30.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.do_once(3, false, None)
}

/// Block 11, from node 30.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(3, true, None)
}
