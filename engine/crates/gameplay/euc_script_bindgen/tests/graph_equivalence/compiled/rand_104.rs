//! Graph `rand_104` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5b5e5f4873e6a9f0`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_104`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_104", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5b5e5f4873e6a9f0;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(-1),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(-1),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Float, Value::Float(0.0))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-1.0, 0.125, 0.0, -1.0)))
        .do_once(5, true)
        .do_once(6, true)
        .delay(7)
        .gate(9, false)
        .do_once(10, true)
        .do_once(12, false)
        .host_items(&["p.vec2", "p.vec4"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(14)), &[])
        .block(5)
        .block(5)
        .block(6)
        .block(6)
        .delay_block(7, 2, None)
        .block(9)
        .block(9)
        .block(9)
        .block(9)
        .block(10)
        .block(10)
        .block(11)
        .block(12)
        .block(12)
        .block(13)
        .block(16)
        .block(18)
        .block(19)
        .block(20)
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 6.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                if !ALL { f.charge_end(2, BlockId(4))?; }
                // Block 4, from node 7.
                // node 8: IntAdd
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r3: i64 = i64::wrapping_add(f1_i, -1);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(2, r3, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 9.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(3, GateAction::Enter, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 9.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(3, GateAction::Open, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 9.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(3, GateAction::Close, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 9.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(3, GateAction::Toggle, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 10.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.do_once(4, false, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 10.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.do_once(4, true, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 11.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(12)), None]) { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 12.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(5, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 12.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.do_once(5, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                if !ALL { f.charge_n(4)?; }
                // Block 14, from node 13.
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r10: f64 = f1_f;
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 15: Make Vec2
                if ALL { f.charge()?; }
                let r5: Vec2 = Vec2::new(r10 as f32, 0.0);
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 14: Vec2Add
                if ALL { f.charge()?; }
                let r4: Vec2 = Vec2::ZERO + r5;
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                // node 13: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec2(r4)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(14))])?; }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                // Block 15, from node 16.
                // node 17: get "p.vec4"
                if ALL { f.charge()?; }
                let r6: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                // node 16: set "p.vec4"
                f.charge()?;
                f.host_set(1, Value::Vec4(r6)).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(15)), (1, BlockId(16))])?; }
                f.end_block(BlockId(15));
                if ALL { f.charge()?; }
                // Block 16, from node 18.
                f.end_block(BlockId(16));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(17)), Some(BlockId(18))]) { Some(next) => next, None => return Ok(None) }
            }
            17 => {
                if !ALL { f.charge_n(3)?; }
                // Block 17, from node 19.
                // node 8: IntAdd
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r3: i64 = i64::wrapping_add(f1_i, -1);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 19: Int to Float
                if ALL { f.charge()?; }
                let r13: f64 = rt::widen(r3);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 19: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Float(r13)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_end(2, BlockId(17))?; }
                // node 19: Copy
                if ALL { f.charge()?; }
                let r7: f64 = r13;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                f.end_block(BlockId(17));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            18 => {
                // Block 18, from node 20.
                // node 20: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(18));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
