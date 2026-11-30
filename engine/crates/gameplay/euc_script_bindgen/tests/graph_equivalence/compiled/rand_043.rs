//! Graph `rand_043` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa53ee007cf7740fd`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_043`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_043", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa53ee007cf7740fd;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(300),
        ])
        .variable("v0", PinType::Float, Value::Float(0.5))
        .variable("v1", PinType::Float, Value::Float(1.0))
        .gate(9, false)
        .delay(10)
        .host_items(&["p.int", "probe::bump"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(4)
        .block(6)
        .block(9)
        .block(9)
        .block(9)
        .block(9)
        .delay_block(10, 1, None)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 4.
                // node 5: time
                if ALL { f.charge()?; }
                let r2: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                let r3: i64 = f.tick();
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 4: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Int(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 8: FloatAbs
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r6: f64 = f64::abs(f0_f);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 7: FloatFloor
                if ALL { f.charge()?; }
                let r5: i64 = rt::floor_to_int(r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 6: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = 300;
                let a1 = r5;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "tag", e)))?;
                let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(3))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 9.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 9.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 9.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 10.
                // node 12: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 15: get "p.int"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_end(7, BlockId(6))?; }
                // node 5: time
                if ALL { f.charge()?; }
                let r2: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                let r3: i64 = f.tick();
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 14: IntDiv
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_div(r12, r3);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 17: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 16: FloatFloor
                if ALL { f.charge()?; }
                let r13: i64 = rt::floor_to_int(r14);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 13: IntDiv
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_div(r11, r13);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 11: IntDiv
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_div(r9, r10);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.delay(1, r7, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
