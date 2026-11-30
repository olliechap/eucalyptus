//! Graph `rand_076` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x98ae204954d1af55`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_076`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_076", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x98ae204954d1af55;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Float(7.0),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .delay(3)
        .delay(11)
        .host_items(&["probe::ratio", "p.int", "fx.mix", "p.bool"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .delay_block(3, 0, Some(BlockId(1)))
        .delay_block(11, 1, Some(BlockId(2)))
        .block(12)
        .block(13)
        .block(20)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(4)?; }
                // Block 0, from node 3.
                // node 7: time
                if ALL { f.charge()?; }
                let r3: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: i64 = f.tick();
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: FloatFloor
                if ALL { f.charge()?; }
                let r2: i64 = rt::floor_to_int(r3);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 9: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 10: get "p.int"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: IntRem
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_rem(r7, r8);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 5: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r2;
                let a1 = r5;
                f.direct_call();
                let r1: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(5, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(1), Value::Float(r1));
                }
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 4: FloatRound
                if ALL { f.charge()?; }
                let r0: i64 = rt::round_to_int(r1);
                if ALL {
                    f.set(Reg(0), Value::Int(r0));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r0, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                if !ALL { f.charge_end(3, BlockId(1))?; }
                // Block 1, from node 11.
                // node 7: time
                if ALL { f.charge()?; }
                let r3: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: i64 = f.tick();
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: FloatFloor
                if ALL { f.charge()?; }
                let r2: i64 = rt::floor_to_int(r3);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.delay(1, r2, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 12.
                // node 12: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(12, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(4)?; }
                // Block 3, from node 13.
                // node 7: time
                if ALL { f.charge()?; }
                let r3: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: i64 = f.tick();
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: FloatFloor
                if ALL { f.charge()?; }
                let r2: i64 = rt::floor_to_int(r3);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 9: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 10: get "p.int"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: IntRem
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_rem(r7, r8);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 5: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r2;
                let a1 = r5;
                f.direct_call();
                let r1: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(5, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(1), Value::Float(r1));
                }
                if !ALL { f.charge_n(8)?; }
                // node 4: FloatRound
                if ALL { f.charge()?; }
                let r0: i64 = rt::round_to_int(r1);
                if ALL {
                    f.set(Reg(0), Value::Int(r0));
                }
                // node 16: IntSub
                if ALL { f.charge()?; }
                let r12: i64 = i64::wrapping_sub(r2, r0);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 15: IntRem
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_rem(0, r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 19: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 18: FloatFloor
                if ALL { f.charge()?; }
                let r14: i64 = rt::floor_to_int(r15);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 17: IntRem
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_rem(r7, r14);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 14: IntAdd
                if ALL { f.charge()?; }
                let r10: i64 = i64::wrapping_add(r11, r13);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 13: call "fx.mix"
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r10), Value::Float(7.0)], PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_over(5, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 20.
                // node 24: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 25: time
                if ALL { f.charge()?; }
                let r22: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: i64 = f.tick();
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 23: Lt
                if ALL { f.charge()?; }
                let r19: bool = r20 < r22;
                if ALL {
                    f.set(Reg(19), Value::Bool(r19));
                }
                // node 26: get "p.bool"
                if ALL { f.charge()?; }
                let r24: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(24), Value::Bool(r24));
                }
                if !ALL { f.charge_end(3, BlockId(4))?; }
                // node 22: BoolAnd
                if ALL { f.charge()?; }
                let r18: bool = r19 && r24;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 21: BoolXor
                if ALL { f.charge()?; }
                let r17: bool = false ^ r18;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                if r17 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
