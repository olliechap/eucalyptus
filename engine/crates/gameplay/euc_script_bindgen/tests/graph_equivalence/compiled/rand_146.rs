//! Graph `rand_146` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x184b3394b702e5b3`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_146`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_146", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x184b3394b702e5b3;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Bool(false),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-3.25, 0.125, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, 1.0, 0.5) }))
        .gate(7, false)
        .gate(14, true)
        .host_items(&["p.int", "p.quat", "p.bool", "fx.count", "p.vec4"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(9)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(15)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(18)), &[])
        .block(5)
        .block(6)
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .block(15)
        .block(17)
        .block(18)
        .block(20)
        .block(22)
        .block(23)
        .block(25)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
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
            14 => b14::<ALL>(f)?,
            15 => b15::<ALL>(f)?,
            16 => b16::<ALL>(f)?,
            17 => b17::<ALL>(f)?,
            18 => b18::<ALL>(f)?,
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(3)), Some(BlockId(6)), Some(BlockId(7))]))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 3, from node 7.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 4, from node 7.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 5, from node 7.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(5));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 6, from node 8.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 12: get "p.quat"
    f.charge()?;
    let r7: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(12, e))?);
    if ALL {
        f.set(Reg(7), Value::Quat(r7));
    }
    if !ALL { f.charge_n(4)?; }
    // node 11: Break Quat
    if ALL { f.charge()?; }
    let r3: f64 = f64::from(r7.x);
    if ALL {
        f.set(Reg(3), Value::Float(r3));
    }
    let r4: f64 = f64::from(r7.y);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    let r5: f64 = f64::from(r7.z);
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    let r6: f64 = f64::from(r7.w);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 10: FloatRound
    if ALL { f.charge()?; }
    let r2: i64 = rt::round_to_int(r5);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    // node 9: IntMin
    if ALL { f.charge()?; }
    let r1: i64 = i64::min(r2, 0);
    if ALL {
        f.set(Reg(1), Value::Int(r1));
    }
    // node 8: set "p.int"
    if ALL { f.charge()?; }
    f.host_set(0, Value::Int(r1)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 13.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 8, from node 14.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(1, GateAction::Enter, Some(BlockId(12)))
}

/// Block 9, from node 14.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(1, GateAction::Open, Some(BlockId(12)))
}

/// Block 10, from node 14.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.gate(1, GateAction::Close, Some(BlockId(12)))
}

/// Block 11, from node 14.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.gate(1, GateAction::Toggle, Some(BlockId(12)))
}

/// Block 12, from node 15.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 16: EntityValid
    if ALL { f.charge()?; }
    let f0_v = f.get(Reg(0));
    let r8: bool = matches!(f0_v, Value::Entity(Some(_)));
    if ALL {
        f.set(Reg(8), Value::Bool(r8));
    }
    // node 15: set "p.bool"
    if ALL { f.charge()?; }
    f.host_set(2, Value::Bool(r8)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(Some(BlockId(13)))
}

/// Block 13, from node 17.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: call "fx.count"
    f.charge()?;
    let r9: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(17, e))?);
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 18.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.vec4"
    f.charge()?;
    let r10: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(19, e))?);
    if ALL {
        f.set(Reg(10), Value::Vec4(r10));
    }
    // node 18: set "p.vec4"
    f.charge()?;
    f.host_set(4, Value::Vec4(r10)).map_err(|e| rt::at_node(18, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(None)
}

/// Block 15, from node 20.
fn b15<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 21: variable "v1"
    if ALL { f.charge()?; }
    let r12: Transform = rt::transform_of(&f.var(1).map_err(|e| rt::at_node(21, e))?);
    if ALL {
        f.set(Reg(12), Value::Transform(r12));
    }
    // node 20: set variable "v1"
    if ALL { f.charge()?; }
    f.store_var(1, Value::Transform(r12)).map_err(|e| rt::at_node(20, e))?;
    if !ALL { f.charge_end(2, BlockId(15))?; }
    // node 20: Copy
    if ALL { f.charge()?; }
    let r11: Transform = r12;
    if ALL {
        f.set(Reg(11), Value::Transform(r11));
    }
    f.end_block(BlockId(15));
    if ALL { f.charge()?; }
    Ok(Some(BlockId(16)))
}

/// Block 16, from node 22.
fn b16<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(17))]))
}

/// Block 17, from node 23.
fn b17<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 24: variable "v1"
    if ALL { f.charge()?; }
    let r14: Transform = rt::transform_of(&f.var(1).map_err(|e| rt::at_node(24, e))?);
    if ALL {
        f.set(Reg(14), Value::Transform(r14));
    }
    // node 23: set variable "v1"
    if ALL { f.charge()?; }
    f.store_var(1, Value::Transform(r14)).map_err(|e| rt::at_node(23, e))?;
    if !ALL { f.charge_end(2, BlockId(17))?; }
    // node 23: Copy
    if ALL { f.charge()?; }
    let r13: Transform = r14;
    if ALL {
        f.set(Reg(13), Value::Transform(r13));
    }
    f.end_block(BlockId(17));
    if ALL { f.charge()?; }
    Ok(None)
}

/// Block 18, from node 25.
fn b18<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: set "p.quat"
    f.charge()?;
    f.host_set(1, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
