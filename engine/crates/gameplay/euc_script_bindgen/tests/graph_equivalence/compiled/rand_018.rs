//! Graph `rand_018` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd9e57336c46f2158`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_018`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_018", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd9e57336c46f2158;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .gate(4, false)
        .do_once(14, true)
        .delay(15)
        .do_once(30, false)
        .host_items(&["p.quat", "fx.spin", "p.vec4", "p.int", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(1)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(7)), &[Reg(2)])
        .block(4)
        .block(4)
        .block(4)
        .block(4)
        .block(5)
        .block(14)
        .block(14)
        .delay_block(15, 2, Some(BlockId(8)))
        .block(26)
        .block(28)
        .block(30)
        .block(30)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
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
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 5.
                // node 7: variable "v0"
                if ALL { f.charge()?; }
                let r4: Quat = f.var_as(0, rt::quat_of).map_err(|e| rt::at_node(7, e))?;
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 10: get "p.vec4"
                if ALL { f.charge()?; }
                let r7: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec4(r7));
                }
                // node 11: get "p.vec4"
                f.charge()?;
                let r8: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 9: Vec4Sub
                if ALL { f.charge()?; }
                let r6: Vec4 = r7 - r8;
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let r30: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                // node 12: Vec4Scale
                if ALL { f.charge()?; }
                let r9: Vec4 = Vec4::ZERO * r30 as f32;
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                // node 8: Vec4Dot
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r6.dot(r9));
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 6: call "fx.spin"
                if ALL { f.charge()?; }
                let r3: Quat = rt::quat_of(&f.host_call_value(1, &[Value::Quat(r4), Value::Float(r5)], PinType::Quat).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                // node 5: set "p.quat"
                f.charge()?;
                f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 14.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.do_once(1, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 14.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.do_once(1, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                if !ALL { f.charge_n(2)?; }
                // Block 7, from node 15.
                // node 19: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_n(3)?; }
                // node 18: IntMin
                if ALL { f.charge()?; }
                let r13: i64 = i64::min(r15, r10);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 17: IntMax
                if ALL { f.charge()?; }
                let r12: i64 = i64::max(r13, r13);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 22: get "p.int"
                if ALL { f.charge()?; }
                let r18: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_n(3)?; }
                // node 23: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 21: IntSub
                if ALL { f.charge()?; }
                let r17: i64 = i64::wrapping_sub(r18, r20);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 25: get "p.int"
                if ALL { f.charge()?; }
                let r22: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                if !ALL { f.charge_end(5, BlockId(7))?; }
                // node 24: Int to Float
                if ALL { f.charge()?; }
                let r31: f64 = rt::widen(r22);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                // node 24: FloatRound
                if ALL { f.charge()?; }
                let r21: i64 = rt::round_to_int(r31);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 20: IntMul
                if ALL { f.charge()?; }
                let r16: i64 = i64::wrapping_mul(r17, r21);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 16: IntMin
                if ALL { f.charge()?; }
                let r11: i64 = i64::min(r12, r16);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.delay(2, r11, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                if !ALL { f.charge_n(2)?; }
                // Block 8, from node 26.
                // node 27: EntityValid
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                let r23: bool = matches!(f2_v, Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(23), Value::Bool(r23));
                }
                // node 26: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Bool(r23)).map_err(|e| rt::at_node(26, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 28.
                // node 11: get "p.vec4"
                if ALL { f.charge()?; }
                let r8: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 29: Break Vec4
                if ALL { f.charge()?; }
                let r25: f64 = f64::from(r8.x);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: f64 = f64::from(r8.y);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = f64::from(r8.z);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                let r28: f64 = f64::from(r8.w);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 28: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Float(r28)).map_err(|e| rt::at_node(28, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(9)), (2, BlockId(11))])?; }
                // node 28: Copy
                if ALL { f.charge()?; }
                let r24: f64 = r28;
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 11, from node 30.
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                match f.do_once(3, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 30.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.do_once(3, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
