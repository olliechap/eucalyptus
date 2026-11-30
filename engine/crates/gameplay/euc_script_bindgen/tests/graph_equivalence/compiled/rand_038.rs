//! Graph `rand_038` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2a8fb4774618f4d7`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_038`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_038", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2a8fb4774618f4d7;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Vec2(Vec2::new(0.125, 1.0)),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .do_once(4, false)
        .delay(5)
        .host_items(&["probe::id", "p.vec4", "probe::ratio", "p.int", "p.vec2"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(4)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(4)
        .block(4)
        .delay_block(5, 1, Some(BlockId(3)))
        .block(12)
        .block(13)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::EmitEvents)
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
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 4.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                if !ALL { f.charge_n(2)?; }
                // Block 2, from node 5.
                // node 8: FloatRound
                if ALL { f.charge()?; }
                let r3: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 7: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r3;
                let a1 = false;
                f.direct_call();
                let r2: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                if !ALL { f.charge_end(5, BlockId(2))?; }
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
                // node 10: FloatRound
                if ALL { f.charge()?; }
                let r5: i64 = rt::round_to_int(r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 9: IntRem
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_rem(r5, r2);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: IntDiv
                if ALL { f.charge()?; }
                let r1: i64 = rt::int_div(r2, r4);
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.delay(1, r1, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 12.
                // node 12: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(12, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 13.
                // node 8: FloatRound
                if ALL { f.charge()?; }
                let r3: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 7: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r3;
                let a1 = false;
                f.direct_call();
                let r2: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                if !ALL { f.charge_n(5)?; }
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
                // node 10: FloatRound
                if ALL { f.charge()?; }
                let r5: i64 = rt::round_to_int(r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 9: IntRem
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_rem(r5, r2);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 6: IntDiv
                if ALL { f.charge()?; }
                let r1: i64 = rt::int_div(r2, r4);
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                // node 17: get "p.int"
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(3)?; }
                // node 18: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 16: IntMax
                if ALL { f.charge()?; }
                let r10: i64 = i64::max(r11, r13);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 15: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r1;
                let a1 = r10;
                f.direct_call();
                let r9: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(15, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: Break Vec2
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(Vec2::new(0.125, 1.0).x);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(Vec2::new(0.125, 1.0).y);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 22: get "p.vec2"
                if ALL { f.charge()?; }
                let r19: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec2(r19));
                }
                // node 23: get "p.vec2"
                f.charge()?;
                let r20: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec2(r20));
                }
                if !ALL { f.charge_n(5)?; }
                // node 21: Vec2Add
                if ALL { f.charge()?; }
                let r18: Vec2 = r19 + r20;
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                // node 20: Break Vec2
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r18.x);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r18.y);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 24: time
                if ALL { f.charge()?; }
                let r21: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: i64 = f.tick();
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 14: Make Vec4
                if ALL { f.charge()?; }
                let r8: Vec4 = Vec4::new(r9 as f32, r15 as f32, r16 as f32, r21 as f32);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 13: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Vec4(r8)).map_err(|e| rt::at_node(13, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
