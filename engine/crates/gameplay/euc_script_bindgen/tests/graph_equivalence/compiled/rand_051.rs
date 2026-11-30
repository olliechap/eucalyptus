//! Graph `rand_051` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbada4153e6cec3bc`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_051`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_051", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbada4153e6cec3bc;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(2147483648),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 0.125, 1.0, -3.25)))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(10.0, -1.0)))
        .do_once(10, true)
        .host_items(&["probe::twice", "fx.fail", "fx.mix", "probe::weigh", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(5)
        .block(10)
        .block(10)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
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
            _ => return Err(rt::missing_block(block)),
        };
        match next {
            Some(next) => block = next,
            None => return Ok(None),
        }
    }
}

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 3: call "probe::twice"
    f.charge()?;
    let r2: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(3, e))?);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 4: call "fx.fail"
    f.charge()?;
    let f1_v = f.get(Reg(1));
    let r3: i64 = rt::int_of(&f.host_call_value(1, &[f1_v], PinType::Int).map_err(|e| rt::at_node(4, e))?);
    f.set(Reg(3), Value::Int(r3));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 5.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.float"
    f.charge()?;
    let r8: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(9, e))?);
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 8: call "probe::weigh", directly
    f.charge()?;
    let a0 = r8;
    let f3_i = f.int(Reg(3));
    let a1 = f3_i;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::weigh", "y", e)))?;
    let r7: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    if ALL {
        f.set(Reg(7), Value::Float(r7));
    }
    // node 7: call "probe::weigh", directly
    f.charge()?;
    let a0 = r7;
    let a1 = 2147483648;
    let cx = f.direct_call();
    let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::weigh", "y", e)))?;
    let r6: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    if !ALL { f.charge_n(2)?; }
    // node 6: FloatRound
    if ALL { f.charge()?; }
    let r5: i64 = rt::round_to_int(r6);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 5: call "fx.mix"
    if ALL { f.charge()?; }
    let r4: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r5), Value::Float(0.0)], PinType::Float).map_err(|e| rt::at_node(5, e))?);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 10.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 4, from node 10.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.do_once(0, true, None)
}
