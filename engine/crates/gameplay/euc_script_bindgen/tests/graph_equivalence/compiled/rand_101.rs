//! Graph `rand_101` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2b71fb1824b1cb8e`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_101`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_101", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2b71fb1824b1cb8e;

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
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::new(10.0, -3.25)),
            Value::Vec2(Vec2::ZERO),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .gate(7, true)
        .gate(18, false)
        .host_items(&["p.quat", "probe::poke", "fx.fail", "p.float", "p.vec4", "p.entity", "probe::scaled"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(10)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(14)), &[])
        .block(5)
        .block(6)
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .block(9)
        .block(12)
        .block(15)
        .block(18)
        .block(18)
        .block(18)
        .block(18)
        .block(19)
        .block(24)
        .block(25)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: set "p.quat"
                f.charge()?;
                f.host_set(0, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(5, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 6.
                // node 6: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(5))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 5, from node 7.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 7.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 7.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 8.
                // node 8: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(4, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 9.
                // node 11: FloatRound
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r5: i64 = rt::round_to_int(f0_f);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: IntRem
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_rem(r5, r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 9: call "fx.fail"
                if ALL { f.charge()?; }
                let r3: i64 = rt::int_of(&f.host_call_value(2, &[Value::Int(r4)], PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 12.
                // node 14: get "p.vec4"
                if ALL { f.charge()?; }
                let r10: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: Break Vec4
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r10.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r10.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r10.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r10.w);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 12: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Float(r6)).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 15.
                // node 17: get "p.entity"
                if ALL { f.charge()?; }
                let r12: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                if !ALL { f.charge_end(2, BlockId(9))?; }
                // node 16: EntityValid
                if ALL { f.charge()?; }
                let r11: bool = matches!(Value::Entity(r12), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                if r11 { return Ok(None) } else { return Ok(None) }
            }
            10 => {
                // Block 10, from node 18.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 18.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 18.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 18.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                if !ALL { f.charge_n(2)?; }
                // Block 14, from node 19.
                // node 21: Break Vec2
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(Vec2::new(10.0, -3.25).x);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(Vec2::new(10.0, -3.25).y);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 23: get "p.vec4"
                if ALL { f.charge()?; }
                let r20: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec4(r20));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: Break Vec4
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r20.x);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r20.y);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = f64::from(r20.z);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: f64 = f64::from(r20.w);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 20: FloatDiv
                if ALL { f.charge()?; }
                let r13: f64 = rt::float_div(r14, r18);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 19: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Float(r13)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(14))])?; }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                // Block 15, from node 24.
                // node 17: get "p.entity"
                if ALL { f.charge()?; }
                let r12: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                if !ALL { f.charge_end(2, BlockId(15))?; }
                // node 16: EntityValid
                if ALL { f.charge()?; }
                let r11: bool = matches!(Value::Entity(r12), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                f.end_block(BlockId(15));
                if ALL { f.charge()?; }
                if r11 { BlockId(16) } else { return Ok(None) }
            }
            16 => {
                // Block 16, from node 25.
                // node 29: get "p.vec4"
                f.charge()?;
                let r24: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(24), Value::Vec4(r24));
                }
                // node 30: get "p.vec4"
                f.charge()?;
                let r25: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(25), Value::Vec4(r25));
                }
                if !ALL { f.charge_n(6)?; }
                // node 28: Vec4Dot
                if ALL { f.charge()?; }
                let r23: f64 = f64::from(r24.dot(r25));
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 31: Vec2Length
                if ALL { f.charge()?; }
                let r26: f64 = f64::from(Vec2::ZERO.length());
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 27: FloatSub
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_sub(r23, r26);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 34: time
                if ALL { f.charge()?; }
                let r29: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                let r30: i64 = f.tick();
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 33: FloatFloor
                if ALL { f.charge()?; }
                let r28: i64 = rt::floor_to_int(r29);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                // node 35: get "p.float"
                if ALL { f.charge()?; }
                let r31: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                // node 32: call "probe::scaled", directly
                f.charge()?;
                let a0 = r28;
                let a1 = r31;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(32, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r27: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                if !ALL { f.charge_end(2, BlockId(16))?; }
                // node 26: Ge
                if ALL { f.charge()?; }
                let r21: bool = r22 >= r27;
                if ALL {
                    f.set(Reg(21), Value::Bool(r21));
                }
                f.end_block(BlockId(16));
                if ALL { f.charge()?; }
                if r21 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
