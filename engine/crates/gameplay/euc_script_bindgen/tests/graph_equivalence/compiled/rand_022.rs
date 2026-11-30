//! Graph `rand_022` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x03fdfd9ebc6f138c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_022`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_022", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x03fdfd9ebc6f138c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.5),
            Value::Float(100.0),
            Value::Vec4(Vec4::new(0.5, 2.0, 1.0, 0.125)),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Vec2(Vec2::new(-3.25, 1.0)),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .gate(4, true)
        .do_once(10, false)
        .host_items(&["probe::poke", "fx.mix", "fx.wrong", "p.float", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(6)), &[Reg(0)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(1)])
        .block(4)
        .block(4)
        .block(4)
        .block(4)
        .block(5)
        .block(6)
        .block(7)
        .block(9)
        .block(10)
        .block(10)
        .block(11)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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
                match f.gate(0, GateAction::Enter, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 4.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 4.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 5.
                // node 5: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 6.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 7.
                // node 8: FloatFloor
                if ALL { f.charge()?; }
                let r3: i64 = rt::floor_to_int(0.5);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 7: call "fx.mix"
                if ALL { f.charge()?; }
                let r2: f64 = rt::float_of(&f.host_call_value(1, &[Value::Int(r3), Value::Float(100.0)], PinType::Float).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 9.
                // node 9: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Vec4(Vec4::new(0.5, 2.0, 1.0, 0.125))).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(7)), (2, BlockId(8))])?; }
                // node 9: Copy
                if ALL { f.charge()?; }
                let r4: Vec4 = Vec4::new(0.5, 2.0, 1.0, 0.125);
                if ALL {
                    f.set(Reg(4), Value::Vec4(r4));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 10.
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                match f.do_once(1, false, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 10.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 11.
                // node 14: get "p.float"
                f.charge()?;
                let r8: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 15: Break Quat
                if ALL { f.charge()?; }
                let r9: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.x);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.y);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.z);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.w);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 13: Make Vec2
                if ALL { f.charge()?; }
                let r7: Vec2 = Vec2::new(r8 as f32, r9 as f32);
                if ALL {
                    f.set(Reg(7), Value::Vec2(r7));
                }
                // node 17: get "p.vec2"
                if ALL { f.charge()?; }
                let r14: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                if !ALL { f.charge_n(3)?; }
                // node 16: Vec2Add
                if ALL { f.charge()?; }
                let r13: Vec2 = r14 + Vec2::new(-3.25, 1.0);
                if ALL {
                    f.set(Reg(13), Value::Vec2(r13));
                }
                // node 12: Vec2Dot
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r7.dot(r13));
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 11: call "fx.wrong"
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_of(&f.host_call_value(2, &[Value::Float(r6)], PinType::Float).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
