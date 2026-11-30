//! Graph `rand_136` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6f9fe6f9dd55a5a6`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_136`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_136", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6f9fe6f9dd55a5a6;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(100.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .gate(4, false)
        .gate(12, true)
        .delay(14)
        .host_items(&["p.float", "p.vec4", "p.int"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(2)), &[])
        .entry(3, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(10)), &[])
        .block(4)
        .block(4)
        .block(4)
        .block(4)
        .block(5)
        .block(6)
        .block(12)
        .block(12)
        .block(12)
        .block(12)
        .block(13)
        .delay_block(14, 2, Some(BlockId(12)))
        .block(20)
        .block(29)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        let next = match block.0 {
            0 => b0::<ALL>(f)?,
            1 => b1::<ALL>(f)?,
            2 => b2::<ALL>(f)?,
            3 => b3::<ALL>(f)?,
            4 => b4::<ALL>(f)?,
            5 => b5::<ALL>(f)?,
            6 => b6::<ALL>(f)?,
            7 => b7::<ALL>(f)?,
            8 => b8::<ALL>(f)?,
            9 => b9::<ALL>(f)?,
            10 => b10::<ALL>(f)?,
            11 => b11::<ALL>(f)?,
            12 => b12::<ALL>(f)?,
            13 => b13::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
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
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(5)), None, Some(BlockId(9))]))
}

/// Block 5, from node 6.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: get "p.vec4"
    f.charge()?;
    let r1: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(8, e))?);
    if ALL {
        f.set(Reg(1), Value::Vec4(r1));
    }
    // node 11: get "p.float"
    f.charge()?;
    let r4: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    if !ALL { f.charge_n(4)?; }
    // node 10: Vec4Scale
    if ALL { f.charge()?; }
    let r3: Vec4 = r1 * r4 as f32;
    if ALL {
        f.set(Reg(3), Value::Vec4(r3));
    }
    // node 9: Vec4Add
    if ALL { f.charge()?; }
    let r2: Vec4 = r1 + r3;
    if ALL {
        f.set(Reg(2), Value::Vec4(r2));
    }
    // node 7: Vec4Dot
    if ALL { f.charge()?; }
    let r0: f64 = f64::from(r1.dot(r2));
    if ALL {
        f.set(Reg(0), Value::Float(r0));
    }
    // node 6: set "p.float"
    if ALL { f.charge()?; }
    f.host_set(0, Value::Float(r0)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 12.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(1, GateAction::Enter, None)
}

/// Block 7, from node 12.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(1, GateAction::Open, None)
}

/// Block 8, from node 12.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Close, None)
}

/// Block 9, from node 12.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Toggle, None)
}

/// Block 10, from node 13.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 14.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.int"
    f.charge()?;
    let r7: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(17, e))?);
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    if !ALL { f.charge_end(5, BlockId(11))?; }
    // node 18: time
    if ALL { f.charge()?; }
    let r8: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    let r9: i64 = f.tick();
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    // node 16: IntRem
    if ALL { f.charge()?; }
    let r6: i64 = rt::int_rem(r7, r9);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 19: time
    if ALL { f.charge()?; }
    let r10: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: i64 = f.tick();
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    // node 15: IntSub
    if ALL { f.charge()?; }
    let r5: i64 = i64::wrapping_sub(r6, r11);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    f.end_block(BlockId(11));
    if ALL { f.charge()?; }
    f.delay(2, r5, Some(BlockId(12)))
}

/// Block 12, from node 20.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 22: FloatNeg
    if ALL { f.charge()?; }
    let r14: f64 = -100.0;
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 25: get "p.float"
    if ALL { f.charge()?; }
    let r17: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(25, e))?);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 26: get "p.float"
    f.charge()?;
    let r18: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(26, e))?);
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    if !ALL { f.charge_n(3)?; }
    // node 24: Make Vec2
    if ALL { f.charge()?; }
    let r16: Vec2 = Vec2::new(r17 as f32, r18 as f32);
    if ALL {
        f.set(Reg(16), Value::Vec2(r16));
    }
    // node 28: time
    if ALL { f.charge()?; }
    let r20: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: i64 = f.tick();
    if ALL {
        f.set(Reg(21), Value::Int(r21));
    }
    // node 8: get "p.vec4"
    if ALL { f.charge()?; }
    let r1: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(8, e))?);
    if ALL {
        f.set(Reg(1), Value::Vec4(r1));
    }
    // node 11: get "p.float"
    f.charge()?;
    let r4: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    if !ALL { f.charge_n(7)?; }
    // node 10: Vec4Scale
    if ALL { f.charge()?; }
    let r3: Vec4 = r1 * r4 as f32;
    if ALL {
        f.set(Reg(3), Value::Vec4(r3));
    }
    // node 9: Vec4Add
    if ALL { f.charge()?; }
    let r2: Vec4 = r1 + r3;
    if ALL {
        f.set(Reg(2), Value::Vec4(r2));
    }
    // node 7: Vec4Dot
    if ALL { f.charge()?; }
    let r0: f64 = f64::from(r1.dot(r2));
    if ALL {
        f.set(Reg(0), Value::Float(r0));
    }
    // node 27: Make Vec2
    if ALL { f.charge()?; }
    let r19: Vec2 = Vec2::new(r20 as f32, r0 as f32);
    if ALL {
        f.set(Reg(19), Value::Vec2(r19));
    }
    // node 23: Vec2Dot
    if ALL { f.charge()?; }
    let r15: f64 = f64::from(r16.dot(r19));
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    // node 21: Le
    if ALL { f.charge()?; }
    let r13: bool = r14 <= r15;
    if ALL {
        f.set(Reg(13), Value::Bool(r13));
    }
    // node 20: set variable "v0"
    if ALL { f.charge()?; }
    f.store_var(0, Value::Bool(r13)).map_err(|e| rt::at_node(20, e))?;
    if !ALL { f.charge_end(2, BlockId(12))?; }
    // node 20: Copy
    if ALL { f.charge()?; }
    let r12: bool = r13;
    if ALL {
        f.set(Reg(12), Value::Bool(r12));
    }
    f.end_block(BlockId(12));
    if ALL { f.charge()?; }
    Ok(Some(BlockId(13)))
}

/// Block 13, from node 29.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}
