//! Graph `rand_112` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x55e3d322b3f14092`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_112`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_112", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x55e3d322b3f14092;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(-1),
            Value::Float(1234.5678),
            Value::Float(-0.0),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Float, Value::Float(-0.0))
        .gate(19, true)
        .host_items(&["fx.fail", "p.int", "probe::id", "p.bool", "probe::poke", "p.float", "p.entity"])
        .events(&["e1", "e2", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(7)), &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(9)
        .block(10)
        .block(11)
        .block(19)
        .block(19)
        .block(19)
        .block(19)
        .block(20)
        .block(21)
        .block(30)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(5, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(0)
            }
            1 => {
                if !ALL { f.charge_n(3)?; }
                // Block 1, from node 6.
                // node 8: IntMin
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r4: i64 = i64::min(f1_i, 0);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 7: IntSub
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_sub(r4, f1_i);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 6: call "fx.fail"
                if ALL { f.charge()?; }
                let r2: i64 = rt::int_of(&f.host_call_value(0, &[Value::Int(r3)], PinType::Int).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 9.
                // node 9: emit "e2"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 10.
                // node 10: emit "e0"
                if ALL { f.charge()?; }
                f.emit(2).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 11.
                // node 15: variable "v0"
                if ALL { f.charge()?; }
                let r8: f64 = f.var_as(0, rt::float_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 14: Lt
                if ALL { f.charge()?; }
                let r7: bool = r8 < 1234.5678;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                // node 13: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = -1;
                let a1 = r7;
                f.direct_call();
                let r6: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 18: get "p.bool"
                f.charge()?;
                let r11: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                if !ALL { f.charge_n(3)?; }
                // node 17: BoolNot
                if ALL { f.charge()?; }
                let r10: bool = !r11;
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                // node 16: BoolNot
                if ALL { f.charge()?; }
                let r9: bool = !r10;
                if ALL {
                    f.set(Reg(9), Value::Bool(r9));
                }
                // node 12: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r6;
                let a1 = r9;
                f.direct_call();
                let r5: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 11: set "p.int"
                f.charge()?;
                f.host_set(1, Value::Int(r5)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 19.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 19.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 19.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 19.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 20.
                // node 20: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 21.
                // node 25: get "p.float"
                if ALL { f.charge()?; }
                let r15: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 26: get "p.float"
                f.charge()?;
                let r16: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                if !ALL { f.charge_n(3)?; }
                // node 24: FloatMin
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_min(r15, r16);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 23: Gt
                if ALL { f.charge()?; }
                let r13: bool = r14 > -0.0;
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                // node 29: get "p.entity"
                if ALL { f.charge()?; }
                let r19: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                if !ALL { f.charge_end(4, BlockId(10))?; }
                // node 28: EntityEq
                if ALL { f.charge()?; }
                let r18: bool = Value::Entity(r19) == Value::Entity(None);
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 27: BoolNot
                if ALL { f.charge()?; }
                let r17: bool = !r18;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                // node 22: BoolXor
                if ALL { f.charge()?; }
                let r12: bool = r13 ^ r17;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                if r12 { BlockId(11) } else { return Ok(None) }
            }
            11 => {
                // Block 11, from node 30.
                // node 31: get "p.bool"
                f.charge()?;
                let r20: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(20), Value::Bool(r20));
                }
                f.end_block(BlockId(11));
                f.charge()?;
                if r20 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
