//! Graph `rand_133` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xbae689e897484666`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_133`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_133", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xbae689e897484666;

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
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(true),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.001),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::new(-1.0, 0.125)),
            Value::Int(0),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Int, Value::Int(9223372036854775807))
        .variable("v1", PinType::Int, Value::Int(65536))
        .variable("v2", PinType::Int, Value::Int(0))
        .delay(7)
        .delay(13)
        .delay(28)
        .gate(31, true)
        .delay(34)
        .delay(37)
        .host_items(&["probe::poke", "p.bool", "p.int", "fx.fail", "p.vec2", "fx.wrong", "probe::id"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(10)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(17)), &[])
        .block(5)
        .block(6)
        .delay_block(7, 0, None)
        .block(9)
        .block(10)
        .block(12)
        .delay_block(13, 1, None)
        .block(16)
        .block(18)
        .block(22)
        .delay_block(28, 2, Some(BlockId(11)))
        .block(29)
        .block(31)
        .block(31)
        .block(31)
        .block(31)
        .block(32)
        .delay_block(34, 4, Some(BlockId(18)))
        .delay_block(37, 5, Some(BlockId(19)))
        .block(39)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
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
                // node 5: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 6: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(1)), (2, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 7.
                // node 8: variable "v1"
                if ALL { f.charge()?; }
                let r3: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(8, e))?;
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.delay(0, r3, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(4)), Some(BlockId(7))]) { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 10.
                // node 11: variable "v0"
                if ALL { f.charge()?; }
                let r5: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Int(r5)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(4))])?; }
                // node 10: Copy
                if ALL { f.charge()?; }
                let r4: i64 = r5;
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 12.
                // node 12: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Bool(true)).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 13.
                // node 15: get "p.int"
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_end(2, BlockId(6))?; }
                // node 14: IntDiv
                if ALL { f.charge()?; }
                let r6: i64 = rt::int_div(r7, r4);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.delay(1, r6, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                if !ALL { f.charge_n(2)?; }
                // Block 7, from node 16.
                // node 17: variable "v0"
                if ALL { f.charge()?; }
                let r9: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(17, e))?;
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 16: call "fx.fail"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_call_value(3, &[Value::Int(r9)], PinType::Int).map_err(|e| rt::at_node(16, e))?);
                f.set(Reg(8), Value::Int(r8));
                if !ALL { f.charge_over(7, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 18.
                // node 20: Int to Float
                if ALL { f.charge()?; }
                let r33: f64 = rt::widen(r8);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 21: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r12: i64 = i64::wrapping_mul(f1_i, f1_i);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 20: Int to Float
                if ALL { f.charge()?; }
                let r34: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 20: FloatMax
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_max(r33, r34);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 19: Eq
                if ALL { f.charge()?; }
                let r10: bool = 0.0 == r11;
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                // node 18: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Bool(r10)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(5, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 22.
                // node 24: Int to Float
                if ALL { f.charge()?; }
                let r36: f64 = rt::widen(r8);
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                // node 24: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r37: f64 = f1_f;
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                // node 24: FloatClamp
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_clamp(0.001, r36, r37);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 27: get "p.vec2"
                if ALL { f.charge()?; }
                let r18: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                if !ALL { f.charge_n(4)?; }
                // node 26: Vec2Sub
                if ALL { f.charge()?; }
                let r17: Vec2 = Vec2::new(-1.0, 0.125) - r18;
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                // node 25: Break Vec2
                if ALL { f.charge()?; }
                let r15: f64 = f64::from(r17.x);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r17.y);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 23: Make Vec2
                if ALL { f.charge()?; }
                let r13: Vec2 = Vec2::new(r14 as f32, r16 as f32);
                if ALL {
                    f.set(Reg(13), Value::Vec2(r13));
                }
                // node 22: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec2(r13)).map_err(|e| rt::at_node(22, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            10 => {
                if !ALL { f.charge_end(2, BlockId(10))?; }
                // Block 10, from node 28.
                // node 21: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r12: i64 = i64::wrapping_mul(f1_i, f1_i);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.delay(2, r12, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                if !ALL { f.charge_n(2)?; }
                // Block 11, from node 29.
                // node 30: variable "v2"
                if ALL { f.charge()?; }
                let r19: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(30, e))?;
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 29: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Int(r19)).map_err(|e| rt::at_node(29, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(11)), (1, BlockId(14))])?; }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                // Block 14, from node 31.
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                match f.gate(3, GateAction::Close, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 31.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(3, GateAction::Enter, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 31.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(3, GateAction::Open, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            15 => {
                // Block 15, from node 31.
                f.end_block(BlockId(15));
                f.charge()?;
                match f.gate(3, GateAction::Toggle, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            16 => {
                if !ALL { f.charge_n(2)?; }
                // Block 16, from node 32.
                // node 33: time
                if ALL { f.charge()?; }
                let r21: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: i64 = f.tick();
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 32: call "fx.wrong"
                if ALL { f.charge()?; }
                let r20: f64 = rt::float_of(&f.host_call_value(5, &[Value::Float(r21)], PinType::Float).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                f.end_block(BlockId(16));
                f.charge()?;
                return Ok(None)
            }
            17 => {
                if !ALL { f.charge_end(3, BlockId(17))?; }
                // Block 17, from node 34.
                // node 36: variable "v1"
                if ALL { f.charge()?; }
                let r24: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(36, e))?;
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 35: IntDiv
                if ALL { f.charge()?; }
                let r23: i64 = rt::int_div(r24, 0);
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                f.end_block(BlockId(17));
                if ALL { f.charge()?; }
                match f.delay(4, r23, Some(BlockId(18)))? { Some(next) => next, None => return Ok(None) }
            }
            18 => {
                if !ALL { f.charge_end(2, BlockId(18))?; }
                // Block 18, from node 37.
                // node 38: variable "v2"
                if ALL { f.charge()?; }
                let r25: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(38, e))?;
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                f.end_block(BlockId(18));
                if ALL { f.charge()?; }
                match f.delay(5, r25, Some(BlockId(19)))? { Some(next) => next, None => return Ok(None) }
            }
            19 => {
                if !ALL { f.charge_n(2)?; }
                // Block 19, from node 39.
                // node 42: variable "v2"
                if ALL { f.charge()?; }
                let r29: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(42, e))?;
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                // node 41: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r29;
                let a1 = true;
                f.direct_call();
                let r28: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                if !ALL { f.charge_n(4)?; }
                // node 30: variable "v2"
                if ALL { f.charge()?; }
                let r19: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(30, e))?;
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 43: IntMax
                if ALL { f.charge()?; }
                let f8_i = f.int(Reg(8));
                let r30: i64 = i64::max(r19, f8_i);
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 40: IntMax
                if ALL { f.charge()?; }
                let r27: i64 = i64::max(r28, r30);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                // node 39: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Int(r27)).map_err(|e| rt::at_node(39, e))?;
                if !ALL { f.charge_end(2, BlockId(19))?; }
                // node 39: Copy
                if ALL { f.charge()?; }
                let r26: i64 = r27;
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                f.end_block(BlockId(19));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
