//! Graph `rand_115` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc11a651eb1ac958e`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_115`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_115", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc11a651eb1ac958e;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(0.125, 2.0, -3.25)),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(10.0, -1.0, 2.0)))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .do_once(14, true)
        .host_items(&["p.vec2", "p.vec3", "probe::turn", "p.quat", "probe::poke"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(5)), &[])
        .block(5)
        .block(7)
        .block(13)
        .block(14)
        .block(14)
        .block(15)
        .block(16)
        .block(20)
        .block(21)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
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
    // node 6: get "p.vec2"
    f.charge()?;
    let r2: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(6, e))?);
    if ALL {
        f.set(Reg(2), Value::Vec2(r2));
    }
    // node 5: set "p.vec2"
    f.charge()?;
    f.host_set(0, Value::Vec2(r2)).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: get "p.quat"
    f.charge()?;
    let r8: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(8), Value::Quat(r8));
    }
    // node 12: get "p.vec3"
    f.charge()?;
    let r9: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 10: call "probe::turn", directly
    f.charge()?;
    let a0 = r8;
    let a1 = r9;
    f.direct_call();
    let r7: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    if !ALL { f.charge_n(4)?; }
    // node 9: Vec3Add
    if ALL { f.charge()?; }
    let r6: Vec3 = r7 + Vec3::ZERO;
    if ALL {
        f.set(Reg(6), Value::Vec3(r6));
    }
    // node 8: Int to Float
    if ALL { f.charge()?; }
    let f1_f = f.float(Reg(1));
    let r15: f64 = f1_f;
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    // node 8: wind
    if ALL { f.charge()?; }
    let wind = f.wind(r6, r15 as f32);
    let r3: Vec3 = wind.0;
    if ALL {
        f.set(Reg(3), Value::Vec3(r3));
    }
    let r4: f64 = wind.1;
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    let r5: f64 = wind.2;
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 7: set "p.vec3"
    if ALL { f.charge()?; }
    f.host_set(1, Value::Vec3(r3)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 13.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 14.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(0)))
}

/// Block 4, from node 14.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(0)))
}

/// Block 5, from node 15.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 15: emit "e2"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 16.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    if !ALL { f.charge_n(3)?; }
    // node 19: variable "v0"
    if ALL { f.charge()?; }
    let r13: Vec3 = rt::vec3_of(&f.var(0).map_err(|e| rt::at_node(19, e))?);
    if ALL {
        f.set(Reg(13), Value::Vec3(r13));
    }
    // node 18: Vec3Add
    if ALL { f.charge()?; }
    let r12: Vec3 = r13 + Vec3::new(0.125, 2.0, -3.25);
    if ALL {
        f.set(Reg(12), Value::Vec3(r12));
    }
    // node 11: get "p.quat"
    if ALL { f.charge()?; }
    let r8: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(11, e))?);
    if ALL {
        f.set(Reg(8), Value::Quat(r8));
    }
    // node 12: get "p.vec3"
    f.charge()?;
    let r9: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 10: call "probe::turn", directly
    f.charge()?;
    let a0 = r8;
    let a1 = r9;
    f.direct_call();
    let r7: Vec3 = crate::probe::api::turn(a0, a1);
    if ALL {
        f.set(Reg(7), Value::Vec3(r7));
    }
    if !ALL { f.charge_n(5)?; }
    // node 9: Vec3Add
    if ALL { f.charge()?; }
    let r6: Vec3 = r7 + Vec3::ZERO;
    if ALL {
        f.set(Reg(6), Value::Vec3(r6));
    }
    // node 8: Int to Float
    if ALL { f.charge()?; }
    let f1_f = f.float(Reg(1));
    let r18: f64 = f1_f;
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 8: wind
    if ALL { f.charge()?; }
    let wind = f.wind(r6, r18 as f32);
    let r3: Vec3 = wind.0;
    if ALL {
        f.set(Reg(3), Value::Vec3(r3));
    }
    let r4: f64 = wind.1;
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    let r5: f64 = wind.2;
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 17: Vec3Scale
    if ALL { f.charge()?; }
    let r11: Vec3 = r12 * r5 as f32;
    if ALL {
        f.set(Reg(11), Value::Vec3(r11));
    }
    // node 16: set variable "v0"
    if ALL { f.charge()?; }
    f.store_var(0, Value::Vec3(r11)).map_err(|e| rt::at_node(16, e))?;
    if !ALL { f.charge_end(2, BlockId(6))?; }
    // node 16: Copy
    if ALL { f.charge()?; }
    let r10: Vec3 = r11;
    if ALL {
        f.set(Reg(10), Value::Vec3(r10));
    }
    f.end_block(BlockId(6));
    if ALL { f.charge()?; }
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 20.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 20: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 21.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(f.sequence(&[None, None, None]))
}
