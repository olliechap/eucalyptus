//! Graph `rand_095` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfcad638c331e48bd`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_095`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_095", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfcad638c331e48bd;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(1234.5678),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(2))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .gate(22, false)
        .host_items(&["p.vec2", "p.int", "fx.count"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(11)
        .block(22)
        .block(22)
        .block(22)
        .block(22)
        .block(23)
        .block(24)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 8: get "p.vec2"
                f.charge()?;
                let r4: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                // node 10: get "p.vec2"
                f.charge()?;
                let r6: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: Vec2Add
                if ALL { f.charge()?; }
                let r5: Vec2 = r6 + r6;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 7: Vec2Sub
                if ALL { f.charge()?; }
                let r3: Vec2 = r4 - r5;
                if ALL {
                    f.set(Reg(3), Value::Vec2(r3));
                }
                // node 6: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec2(r3)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 11.
                // node 14: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r27: f64 = f1_f;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 14: FloatSub
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r9: f64 = rt::float_sub(f0_f, r27);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 16: get "p.int"
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let r28: f64 = rt::widen(r11);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 17: variable "v0"
                if ALL { f.charge()?; }
                let r12: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(17, e))?;
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let r29: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 18: get "p.int"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let r30: f64 = rt::widen(r13);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 15: FloatClamp
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_clamp(r28, r29, r30);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 13: Le
                if ALL { f.charge()?; }
                let r8: bool = r9 <= r10;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 21: get "p.int"
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_end(5, BlockId(1))?; }
                // node 20: Int to Float
                if ALL { f.charge()?; }
                let r32: f64 = rt::widen(r16);
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                // node 20: FloatMin
                if ALL { f.charge()?; }
                let r15: f64 = rt::float_min(1234.5678, r32);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 19: Ne
                if ALL { f.charge()?; }
                let r14: bool = r15 != 0.0;
                if ALL {
                    f.set(Reg(14), Value::Bool(r14));
                }
                // node 12: BoolXor
                if ALL { f.charge()?; }
                let r7: bool = r8 ^ r14;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r7 { BlockId(2) } else { BlockId(7) }
            }
            2 => {
                // Block 2, from node 22.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 22.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 22.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 22.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 23.
                // node 23: call "fx.count"
                f.charge()?;
                let r17: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(23, e))?);
                f.set(Reg(17), Value::Int(r17));
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                if !ALL { f.charge_n(5)?; }
                // Block 7, from node 24.
                // node 27: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r34: f64 = f1_f;
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 27: Int to Float
                if ALL { f.charge()?; }
                let f17_f = f.float(Reg(17));
                let r35: f64 = f17_f;
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                // node 27: Make Vec2
                if ALL { f.charge()?; }
                let r21: Vec2 = Vec2::new(r34 as f32, r35 as f32);
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                // node 26: Break Vec2
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r21.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r21.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 30: get "p.vec2"
                if ALL { f.charge()?; }
                let r25: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(25), Value::Vec2(r25));
                }
                // node 31: get "p.vec2"
                f.charge()?;
                let r26: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(26), Value::Vec2(r26));
                }
                if !ALL { f.charge_end(4, BlockId(7))?; }
                // node 29: Vec2Add
                if ALL { f.charge()?; }
                let r24: Vec2 = r25 + r26;
                if ALL {
                    f.set(Reg(24), Value::Vec2(r24));
                }
                // node 28: Break Vec2
                if ALL { f.charge()?; }
                let r22: f64 = f64::from(r24.x);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r24.y);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 25: Le
                if ALL { f.charge()?; }
                let r18: bool = r20 <= r23;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                if r18 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
