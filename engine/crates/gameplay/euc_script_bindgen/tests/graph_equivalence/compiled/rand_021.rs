//! Graph `rand_021` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd9ef7f11a56a5895`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_021`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_021", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd9ef7f11a56a5895;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::new(0.5, 10.0)),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(0.5, 0.0, 0.5, 1.0)))
        .delay(16)
        .delay(18)
        .host_items(&["p.vec2", "probe::bump", "p.bool", "probe::poke"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(1)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(8)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(10)
        .block(11)
        .block(12)
        .delay_block(16, 0, Some(BlockId(6)))
        .delay_block(18, 1, Some(BlockId(7)))
        .block(19)
        .block(20)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: set "p.vec2"
                f.charge()?;
                f.host_set(0, Value::Vec2(Vec2::new(0.5, 10.0))).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(1)
            }
            1 => {
                if !ALL { f.charge_n(3)?; }
                // Block 1, from node 7.
                // node 9: FloatRound
                if ALL { f.charge()?; }
                let r5: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 8: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r4: i64 = i64::max(f1_i, r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 7: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = 0;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
                let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                f.set(Reg(3), Value::Int(r3));
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 10: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 11.
                // node 11: set "p.vec2"
                f.charge()?;
                f.host_set(0, Value::Vec2(Vec2::ZERO)).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 12.
                // node 14: get "p.bool"
                if ALL { f.charge()?; }
                let r7: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 15: BoolNot
                if ALL { f.charge()?; }
                let r8: bool = !true;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 13: BoolAnd
                if ALL { f.charge()?; }
                let r6: bool = r7 && r8;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 12: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Bool(r6)).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(4)), (2, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 16.
                // node 17: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.delay(0, r10, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 18.
                f.end_block(BlockId(6));
                f.charge()?;
                let f3_i = f.int(Reg(3));
                match f.delay(1, f3_i, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 19.
                // node 19: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 20.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
