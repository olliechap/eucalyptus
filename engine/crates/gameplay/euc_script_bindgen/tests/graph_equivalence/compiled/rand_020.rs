//! Graph `rand_020` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1e4643ade7d4ea70`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_020`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_020", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1e4643ade7d4ea70;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Vec2(Vec2::new(10.0, 2.0)),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 1.0, 10.0, 10.0)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .do_once(8, false)
        .gate(11, false)
        .host_items(&["p.vec4", "fx.mix", "p.int", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(0)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(1)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(6)), &[])
        .block(6)
        .block(8)
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(11)
        .block(11)
        .block(11)
        .block(12)
        .block(13)
        .block(24)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 7: get "p.vec4"
                f.charge()?;
                let r4: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec4(r4));
                }
                // node 6: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Vec4(r4)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let r3: Vec4 = r4;
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            1 => {
                // Block 1, from node 8.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                f.charge()?;
                if false { BlockId(4) } else { return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 11.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 11.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 11.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 11.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 12.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(10)), Some(BlockId(11))]) { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 13.
                // node 17: get "p.int"
                f.charge()?;
                let r9: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(7)?; }
                // node 16: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r8: i64 = i64::wrapping_mul(r9, f1_i);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 15: IntMin
                if ALL { f.charge()?; }
                let r7: i64 = i64::min(f1_i, r8);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 20: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 19: FloatNeg
                if ALL { f.charge()?; }
                let r11: f64 = -r12;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 18: FloatRound
                if ALL { f.charge()?; }
                let r10: i64 = rt::round_to_int(r11);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 14: IntRem
                if ALL { f.charge()?; }
                let r6: i64 = rt::int_rem(r7, r10);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 23: get "p.vec2"
                if ALL { f.charge()?; }
                let r17: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: Vec2Add
                if ALL { f.charge()?; }
                let r16: Vec2 = Vec2::new(10.0, 2.0) + r17;
                if ALL {
                    f.set(Reg(16), Value::Vec2(r16));
                }
                // node 21: Break Vec2
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(r16.x);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r16.y);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 13: call "fx.mix"
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_of(&f.host_call_value(1, &[Value::Int(r6), Value::Float(r14)], PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            11 => {
                if !ALL { f.charge_n(2)?; }
                // Block 11, from node 24.
                // node 25: variable "v1"
                if ALL { f.charge()?; }
                let r18: Vec4 = f.var_as(1, rt::vec4_of).map_err(|e| rt::at_node(25, e))?;
                if ALL {
                    f.set(Reg(18), Value::Vec4(r18));
                }
                // node 24: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec4(r18)).map_err(|e| rt::at_node(24, e))?;
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
