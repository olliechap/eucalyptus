//! Graph `rand_151` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x60190ea9761ca78a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_151`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_151", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x60190ea9761ca78a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::new(-3.25, 0.125)),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v1", PinType::Float, Value::Float(0.5))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .gate(4, false)
        .delay(5)
        .do_once(14, true)
        .host_items(&["probe::scaled", "p.int", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(6)), &[])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(4)
        .block(4)
        .block(4)
        .block(4)
        .delay_block(5, 1, Some(BlockId(5)))
        .block(12)
        .block(13)
        .block(14)
        .block(14)
        .block(15)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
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
                // node 9: get "p.int"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: time
                if ALL { f.charge()?; }
                let r4: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: i64 = f.tick();
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 8: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let a0 = r3;
                let a1 = r4;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r2: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                if !ALL { f.charge_end(4, BlockId(4))?; }
                // node 7: FloatFloor
                if ALL { f.charge()?; }
                let r1: i64 = rt::floor_to_int(r2);
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r6: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: i64 = f.tick();
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 6: IntDiv
                if ALL { f.charge()?; }
                let r0: i64 = rt::int_div(r1, r7);
                if ALL {
                    f.set(Reg(0), Value::Int(r0));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(1, r0, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 12.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 13.
                // node 9: get "p.int"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: Int to Float
                if ALL { f.charge()?; }
                let r9: f64 = rt::widen(r3);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 13: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Float(r9)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(6)), (2, BlockId(7))])?; }
                // node 13: Copy
                if ALL { f.charge()?; }
                let r8: f64 = r9;
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 14.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.do_once(2, false, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 14.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.do_once(2, true, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 15.
                // node 15: set "p.vec2"
                f.charge()?;
                f.host_set(2, Value::Vec2(Vec2::new(-3.25, 0.125))).map_err(|e| rt::at_node(15, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
