//! Graph `rand_009` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4c819d584348a64c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_009`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_009", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4c819d584348a64c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Entity(None),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(-1.0, 1.0)))
        .gate(5, true)
        .gate(8, false)
        .delay(14)
        .host_items(&["p.entity", "probe::poke", "probe::tag", "p.quat"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(5)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(6)), &[Reg(2)])
        .block(4)
        .block(5)
        .block(5)
        .block(5)
        .block(5)
        .block(6)
        .block(7)
        .block(8)
        .block(8)
        .block(8)
        .block(8)
        .block(9)
        .delay_block(14, 2, None)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[None, Some(BlockId(4))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 5.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 5.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 6.
                // node 6: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(None)).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 7.
                // node 7: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(6)), (1, BlockId(10))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 10, from node 8.
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Toggle, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 8.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 8.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 8.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 9.
                // node 13: get "p.quat"
                f.charge()?;
                let r10: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r10.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r10.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r10.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r10.w);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 11: Ne
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r5: bool = f0_f != r9;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 10: BoolOr
                if ALL { f.charge()?; }
                let r4: bool = r5 || false;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                // node 9: call "probe::tag", directly
                if ALL { f.charge()?; }
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r4;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::tag", "e", e)))?;
                let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(11)), (1, BlockId(12))])?; }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                // Block 12, from node 14.
                f.end_block(BlockId(12));
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                match f.delay(2, f1_i, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
