//! Graph `rand_005` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbcc3d1f70e91bb0f`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_005`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_005", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbcc3d1f70e91bb0f;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(-3.25, 2.0, 0.125, 0.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(0)])
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(_f: &mut F<'_>, block: BlockId) -> Step {
    Err(rt::missing_block(block))
}
