//! Graph `rand_157` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x030fa720f4166e6e`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_157`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_157", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x030fa720f4166e6e;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::new(-1.0, 10.0, -3.25, 10.0)),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::new(-1.0, 10.0, -3.25, 10.0)),
            Value::Bool(false),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(10.0, 0.0, 1.0, 1.0)))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(-1.0, 0.5)))
        .variable("v2", PinType::Int, Value::Int(2))
        .variable("v3", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .gate(6, false)
        .host_items(&["p.vec4", "fx.mix"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .block(3)
        .block(6)
        .block(6)
        .block(6)
        .block(6)
        .block(7)
        .block(11)
        .block(12)
        .block(13)
        .block(14)
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                // node 5: get "p.vec4"
                f.charge()?;
                let r4: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec4(r4));
                }
                if !ALL { f.charge_n(2)?; }
                // node 4: Vec4Add
                if ALL { f.charge()?; }
                let r3: Vec4 = Vec4::new(-1.0, 10.0, -3.25, 10.0) + r4;
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                // node 3: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec4(r3)).map_err(|e| rt::at_node(3, e))?;
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 3: Copy
                if ALL { f.charge()?; }
                let r2: Vec4 = r3;
                if ALL {
                    f.set(Reg(2), Value::Vec4(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 6.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 6.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_n(4)?; }
                // Block 5, from node 7.
                // node 10: variable "v1"
                if ALL { f.charge()?; }
                let r8: Vec2 = f.var_as(1, rt::vec2_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(8), Value::Vec2(r8));
                }
                // node 9: Vec2Add
                if ALL { f.charge()?; }
                let r7: Vec2 = Vec2::ZERO + r8;
                if ALL {
                    f.set(Reg(7), Value::Vec2(r7));
                }
                // node 8: Vec2Sub
                if ALL { f.charge()?; }
                let r6: Vec2 = Vec2::ZERO - r7;
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                // node 7: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Vec2(r6)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(5)), (2, BlockId(6))])?; }
                // node 7: Copy
                if ALL { f.charge()?; }
                let r5: Vec2 = r6;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 11.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(7)), Some(BlockId(9))]) { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 12.
                // node 5: get "p.vec4"
                f.charge()?;
                let r4: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec4(r4));
                }
                if !ALL { f.charge_n(2)?; }
                // node 4: Vec4Add
                if ALL { f.charge()?; }
                let r3: Vec4 = Vec4::new(-1.0, 10.0, -3.25, 10.0) + r4;
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                // node 12: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec4(r3)).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(7)), (2, BlockId(8))])?; }
                // node 12: Copy
                if ALL { f.charge()?; }
                let r9: Vec4 = r3;
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 13.
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                if false { return Ok(None) } else { return Ok(None) }
            }
            9 => {
                if !ALL { f.charge_n(3)?; }
                // Block 9, from node 14.
                // node 15: variable "v2"
                if ALL { f.charge()?; }
                let r11: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 14: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r17: f64 = f1_f;
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 14: call "fx.mix"
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_of(&f.host_call_value(1, &[Value::Int(r11), Value::Float(r17)], PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
