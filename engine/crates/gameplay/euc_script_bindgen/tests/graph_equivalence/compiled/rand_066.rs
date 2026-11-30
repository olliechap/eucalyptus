//! Graph `rand_066` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0033e7522f8f0b53`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_066`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_066", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0033e7522f8f0b53;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 10.0, 2.0, 10.0)))
        .gate(17, false)
        .do_once(18, false)
        .host_items(&["probe::twice", "p.bool", "p.vec3", "p.quat"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(4)), &[Reg(2)])
        .block(4)
        .block(5)
        .block(7)
        .block(8)
        .block(13)
        .block(15)
        .block(17)
        .block(17)
        .block(17)
        .block(17)
        .block(18)
        .block(18)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
    Ok(f.sequence(&[Some(BlockId(1)), None]))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_end(3, BlockId(1))?; }
    // node 6: Int to Float
    if ALL { f.charge()?; }
    let f1_f = f.float(Reg(1));
    let r13: f64 = f1_f;
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 6: Gt
    if ALL { f.charge()?; }
    let f0_f = f.float(Reg(0));
    let r3: bool = r13 > f0_f;
    if ALL {
        f.set(Reg(3), Value::Bool(r3));
    }
    f.end_block(BlockId(1));
    if ALL { f.charge()?; }
    Ok(if r3 { None } else { None })
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: call "probe::twice"
    f.charge()?;
    let r4: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(7, e))?);
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(2)?; }
    // node 9: Int to Float
    if ALL { f.charge()?; }
    let f1_f = f.float(Reg(1));
    let r14: f64 = f1_f;
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 12: get "p.vec3"
    if ALL { f.charge()?; }
    let r10: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
    if ALL {
        f.set(Reg(10), Value::Vec3(r10));
    }
    if !ALL { f.charge_n(4)?; }
    // node 11: Vec3Sub
    if ALL { f.charge()?; }
    let r9: Vec3 = r10 - r10;
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 10: BreakVec3
    if ALL { f.charge()?; }
    let r6: f64 = f64::from(r9.x);
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    let r7: f64 = f64::from(r9.y);
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    let r8: f64 = f64::from(r9.z);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 9: Ge
    if ALL { f.charge()?; }
    let r5: bool = r14 >= r7;
    if ALL {
        f.set(Reg(5), Value::Bool(r5));
    }
    // node 8: set "p.bool"
    if ALL { f.charge()?; }
    f.host_set(1, Value::Bool(r5)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(0)))
}

/// Block 4, from node 13.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: get "p.quat"
    f.charge()?;
    let r11: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(14, e))?);
    if ALL {
        f.set(Reg(11), Value::Quat(r11));
    }
    // node 13: set "p.quat"
    f.charge()?;
    f.host_set(3, Value::Quat(r11)).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 15.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_end(2, BlockId(5))?; }
    // node 16: BoolOr
    if ALL { f.charge()?; }
    let r12: bool = false || false;
    if ALL {
        f.set(Reg(12), Value::Bool(r12));
    }
    f.end_block(BlockId(5));
    if ALL { f.charge()?; }
    Ok(if r12 { Some(BlockId(8)) } else { Some(BlockId(10)) })
}

/// Block 6, from node 17.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.gate(0, GateAction::Enter, None)
}

/// Block 7, from node 17.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.gate(0, GateAction::Open, None)
}

/// Block 8, from node 17.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.gate(0, GateAction::Close, None)
}

/// Block 9, from node 17.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(9));
    f.charge()?;
    f.gate(0, GateAction::Toggle, None)
}

/// Block 10, from node 18.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(10));
    f.charge()?;
    f.do_once(1, false, None)
}

/// Block 11, from node 18.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(11));
    f.charge()?;
    f.do_once(1, true, None)
}
