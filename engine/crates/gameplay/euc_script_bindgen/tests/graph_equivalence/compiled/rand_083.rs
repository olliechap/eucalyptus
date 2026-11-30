//! Graph `rand_083` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb8aea1262a7a492a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_083`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_083", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb8aea1262a7a492a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(-3.75),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Int(-1),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .gate(6, false)
        .do_once(11, false)
        .host_items(&["fx.wrong", "fx.fail", "probe::id", "p.int", "p.bool"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(6)
        .block(6)
        .block(6)
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(11)
        .block(12)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(0)), Some(BlockId(1)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                if !ALL { f.charge_n(2)?; }
                // Block 1, from node 4.
                // node 5: Ge
                if ALL { f.charge()?; }
                let r3: bool = -3.75 >= 0.0;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                // node 4: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Bool(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // node 4: Copy
                if ALL { f.charge()?; }
                let r2: bool = r3;
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            2 => {
                // Block 2, from node 6.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 6.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 6.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 6.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 7.
                // node 7: set variable "v2"
                f.charge()?;
                f.store_var(2, Value::Bool(false)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(6)), (2, BlockId(7))])?; }
                // node 7: Copy
                if ALL { f.charge()?; }
                let r4: bool = false;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 8.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(8)), Some(BlockId(10))]) { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 9.
                // node 9: call "fx.wrong"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                let r5: f64 = rt::float_of(&f.host_call_value(0, &[f0_v], PinType::Float).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 10.
                // node 10: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            10 => {
                // Block 10, from node 11.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 11.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(12)))? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 12.
                // node 16: get "p.int"
                f.charge()?;
                let r10: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 15: IntAdd
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_add(r10, -1);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 14: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r9;
                let a1 = false;
                f.direct_call();
                let r8: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 18: get "p.int"
                f.charge()?;
                let r12: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 20: get "p.bool"
                f.charge()?;
                let r14: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(14), Value::Bool(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: BoolNot
                if ALL { f.charge()?; }
                let r13: bool = !r14;
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                // node 17: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r13;
                f.direct_call();
                let r11: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: IntRem
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_rem(r8, r11);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 12: call "fx.fail"
                if ALL { f.charge()?; }
                let r6: i64 = rt::int_of(&f.host_call_value(1, &[Value::Int(r7)], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                f.end_block(BlockId(12));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
