//! Graph `rand_140` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x9e7161bbfde422bd`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_140`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_140", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x9e7161bbfde422bd;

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
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.001),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Int, Value::Int(0))
        .variable("v2", PinType::Int, Value::Int(i64::MIN))
        .gate(14, false)
        .delay(15)
        .host_items(&["fx.count", "fx.fail", "probe::poke", "p.int", "p.entity", "probe::id", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(5)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .block(5)
        .block(6)
        .block(9)
        .block(10)
        .block(11)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .delay_block(15, 1, None)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: call "fx.count"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(5, e))?);
                f.set(Reg(3), Value::Int(r3));
                if !ALL { f.charge_over(4, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 8: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 7: IntSub
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_sub(r7, r3);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 6: call "fx.fail"
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_of(&f.host_call_value(1, &[Value::Int(r5)], PinType::Int).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 9.
                // node 9: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 10.
                // node 10: set "p.int"
                f.charge()?;
                let f3_v = f.get(Reg(3));
                f.host_set(3, f3_v).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                BlockId(4)
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 11.
                // node 12: variable "v0"
                if ALL { f.charge()?; }
                let r8: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 11: set "p.entity"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Entity(r8)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                BlockId(4)
            }
            5 => {
                // Block 5, from node 13.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(6)), None, Some(BlockId(10))]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 14.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 14.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 14.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 14.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                if !ALL { f.charge_n(5)?; }
                // Block 10, from node 15.
                // node 18: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 20: variable "v1"
                if ALL { f.charge()?; }
                let r14: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(20, e))?;
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 19: IntRem
                if ALL { f.charge()?; }
                let f3_i = f.int(Reg(3));
                let r13: i64 = rt::int_rem(f3_i, r14);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 17: IntMin
                if ALL { f.charge()?; }
                let r10: i64 = i64::min(r12, r13);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 23: get "p.float"
                if ALL { f.charge()?; }
                let r17: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 24: get "p.int"
                f.charge()?;
                let r18: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: Int to Float
                if ALL { f.charge()?; }
                let r20: f64 = rt::widen(r18);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 22: FloatDiv
                if ALL { f.charge()?; }
                let r16: f64 = rt::float_div(r17, r20);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 21: Lt
                if ALL { f.charge()?; }
                let r15: bool = 0.001 < r16;
                if ALL {
                    f.set(Reg(15), Value::Bool(r15));
                }
                // node 16: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r10;
                let a1 = r15;
                f.direct_call();
                let r9: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                match f.delay(1, r9, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
