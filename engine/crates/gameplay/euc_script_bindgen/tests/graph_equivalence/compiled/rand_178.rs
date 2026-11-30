//! Graph `rand_178` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x3fe3f41a9c868ab6`, back end version 3.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_178`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_178", FINGERPRINT, 3, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x3fe3f41a9c868ab6;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Float, Value::Float(2.25))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(0.125, -3.25, 0.0, -3.25)))
        .delay(3)
        .delay(4)
        .host_items(&["probe::poke"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .delay_block(3, 0, Some(BlockId(1)))
        .delay_block(4, 1, Some(BlockId(2)))
        .block(5)
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        let next = match block.0 {
            0 => b0::<ALL>(f)?,
            1 => b1::<ALL>(f)?,
            2 => b2::<ALL>(f)?,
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
    f.end_block(BlockId(0));
    f.charge()?;
    let f1_i = f.int(Reg(1));
    f.delay(0, f1_i, Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    let f1_i = f.int(Reg(1));
    f.delay(1, f1_i, Some(BlockId(2)))
}

/// Block 2, from node 5.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}
