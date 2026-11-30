//! Graph `rand_162` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc193bce6b863cb03`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_162`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_162", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc193bce6b863cb03;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(13),
            Value::Int(-1),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.0, -1.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .gate(6, true)
        .host_items(&["p.entity", "probe::pick", "probe::bump", "probe::id", "p.float", "p.bool", "p.vec2", "fx.fail", "p.int"])
        .events(&["e1", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(6)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(6)
        .block(6)
        .block(6)
        .block(7)
        .block(13)
        .block(25)
        .block(27)
        .block(28)
        .block(30)
        .block(37)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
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
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(4))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 4, from node 6.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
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
            5 => {
                // Block 5, from node 7.
                // node 10: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 11: get "p.entity"
                f.charge()?;
                let r4: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 9: call "probe::pick", directly
                f.charge()?;
                let a0 = r3;
                let a1 = r4;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
                let r2: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(2), Value::Entity(r2));
                }
                // node 12: get "p.entity"
                f.charge()?;
                let r5: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                // node 8: call "probe::pick", directly
                f.charge()?;
                let a0 = r2;
                let a1 = r5;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
                let r1: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(1), Value::Entity(r1));
                }
                // node 7: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r1)).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 13.
                // node 17: get "p.float"
                f.charge()?;
                let r10: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: FloatRound
                if ALL { f.charge()?; }
                let r9: i64 = rt::round_to_int(r10);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 19: get "p.float"
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_n(3)?; }
                // node 20: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 18: Lt
                if ALL { f.charge()?; }
                let r11: bool = r12 < r13;
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                // node 15: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r9;
                let a1 = r11;
                f.direct_call();
                let r8: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(6)?; }
                // node 14: IntRem
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_rem(r8, 0);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 23: time
                if ALL { f.charge()?; }
                let r17: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: i64 = f.tick();
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 24: IntMul
                if ALL { f.charge()?; }
                let r19: i64 = i64::wrapping_mul(13, -1);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 22: IntRem
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_rem(r18, r19);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 21: IntDiv
                if ALL { f.charge()?; }
                let r15: i64 = rt::int_div(r8, r16);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 13: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r7;
                let a1 = r15;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "tag", e)))?;
                let r6: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 25.
                // node 19: get "p.float"
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_n(4)?; }
                // node 20: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 18: Lt
                if ALL { f.charge()?; }
                let r11: bool = r12 < r13;
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                // node 26: BoolNot
                if ALL { f.charge()?; }
                let r20: bool = !r11;
                if ALL {
                    f.set(Reg(20), Value::Bool(r20));
                }
                // node 25: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Bool(r20)).map_err(|e| rt::at_node(25, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 27.
                // node 27: emit "e2"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(27, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 28.
                // node 29: get "p.vec2"
                if ALL { f.charge()?; }
                let r22: Vec2 = rt::vec2_of(&f.host_value(6, PinType::Vec2).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec2(r22));
                }
                // node 28: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Vec2(r22)).map_err(|e| rt::at_node(28, e))?;
                if !ALL { f.charge_end(2, BlockId(9))?; }
                // node 28: Copy
                if ALL { f.charge()?; }
                let r21: Vec2 = r22;
                if ALL {
                    f.set(Reg(21), Value::Vec2(r21));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            10 => {
                // Block 10, from node 30.
                // node 32: get "p.int"
                f.charge()?;
                let r25: i64 = rt::int_of(&f.host_value(8, PinType::Int).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                if !ALL { f.charge_n(6)?; }
                // node 35: time
                if ALL { f.charge()?; }
                let r28: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                let r29: i64 = f.tick();
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                // node 36: time
                if ALL { f.charge()?; }
                let r30: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                let r31: i64 = f.tick();
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 34: IntMin
                if ALL { f.charge()?; }
                let r27: i64 = i64::min(r29, r31);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                // node 33: IntMul
                if ALL { f.charge()?; }
                let r26: i64 = i64::wrapping_mul(0, r27);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 31: IntSub
                if ALL { f.charge()?; }
                let r24: i64 = i64::wrapping_sub(r25, r26);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 30: call "fx.fail"
                if ALL { f.charge()?; }
                let r23: i64 = rt::int_of(&f.host_call_value(7, &[Value::Int(r24)], PinType::Int).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(10))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 37.
                // node 29: get "p.vec2"
                if ALL { f.charge()?; }
                let r22: Vec2 = rt::vec2_of(&f.host_value(6, PinType::Vec2).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec2(r22));
                }
                // node 39: get "p.float"
                f.charge()?;
                let r34: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(39, e))?);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                if !ALL { f.charge_n(2)?; }
                // node 38: Vec2Scale
                if ALL { f.charge()?; }
                let r33: Vec2 = r22 * r34 as f32;
                if ALL {
                    f.set(Reg(33), Value::Vec2(r33));
                }
                // node 37: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec2(r33)).map_err(|e| rt::at_node(37, e))?;
                if !ALL { f.charge_end(2, BlockId(11))?; }
                // node 37: Copy
                if ALL { f.charge()?; }
                let r32: Vec2 = r33;
                if ALL {
                    f.set(Reg(32), Value::Vec2(r32));
                }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
