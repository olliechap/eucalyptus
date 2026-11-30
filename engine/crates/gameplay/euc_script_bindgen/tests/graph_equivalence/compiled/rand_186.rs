//! Graph `rand_186` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2272fdb0deee740a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_186`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_186", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2272fdb0deee740a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
        ])
        .variable("v0", PinType::Int, Value::Int(5000000000))
        .delay(7)
        .gate(16, false)
        .gate(17, true)
        .delay(23)
        .host_items(&["probe::twice", "p.int", "probe::tag", "fx.note", "probe::turn", "p.transform", "fx.count"])
        .events(&["e2", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(16)), &[])
        .block(4)
        .block(5)
        .block(6)
        .delay_block(7, 0, None)
        .block(12)
        .block(13)
        .block(14)
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .block(17)
        .block(17)
        .block(17)
        .block(18)
        .block(22)
        .delay_block(23, 3, Some(BlockId(18)))
        .block(25)
        .block(26)
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 4: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                // node 6: call "probe::twice"
                f.charge()?;
                let r2: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_end(5, BlockId(3))?; }
                // Block 3, from node 7.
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
                // node 10: FloatSub
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_sub(0.0, r6);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 9: FloatAbs
                if ALL { f.charge()?; }
                let r4: f64 = f64::abs(r5);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 8: FloatRound
                if ALL { f.charge()?; }
                let r3: i64 = rt::round_to_int(r4);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r3, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 12.
                // node 12: set "p.int"
                f.charge()?;
                let f1_v = f.get(Reg(1));
                f.host_set(1, f1_v).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 13.
                // node 13: call "probe::twice"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 14.
                // node 15: EntityValid
                if ALL { f.charge()?; }
                let r10: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                // node 14: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = None;
                let a1 = r10;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::tag", "e", e)))?;
                let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(6)), (1, BlockId(7))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 16.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Enter, Some(BlockId(13)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 16.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(13)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 16.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(13)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 16.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, Some(BlockId(13)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 17.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(2, GateAction::Enter, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 17.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(2, GateAction::Open, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 17.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(2, GateAction::Close, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 17.
                f.end_block(BlockId(14));
                f.charge()?;
                match f.gate(2, GateAction::Toggle, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            15 => {
                // Block 15, from node 18.
                // node 21: get "p.transform"
                f.charge()?;
                let r15: Transform = rt::transform_of(&f.host_value(5, PinType::Transform).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(15), Value::Transform(r15));
                }
                if !ALL { f.charge_n(2)?; }
                // node 20: Break Transform
                if ALL { f.charge()?; }
                let r12: Vec3 = r15.translation;
                if ALL {
                    f.set(Reg(12), Value::Vec3(r12));
                }
                let r13: Quat = r15.rotation;
                if ALL {
                    f.set(Reg(13), Value::Quat(r13));
                }
                let r14: Vec3 = r15.scale;
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 19: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = Quat::IDENTITY;
                let a1 = r14;
                f.direct_call();
                let r11: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                // node 18: call "fx.note"
                f.charge()?;
                f.host_call(3, &[Value::Entity(None), Value::Vec3(r11)], None).map_err(|e| rt::at_node(18, e))?;
                f.end_block(BlockId(15));
                f.charge()?;
                return Ok(None)
            }
            16 => {
                // Block 16, from node 22.
                // node 22: call "fx.count"
                f.charge()?;
                let r16: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(16)), (2, BlockId(17))])?; }
                f.end_block(BlockId(16));
                if ALL { f.charge()?; }
                // Block 17, from node 23.
                // node 24: FloatRound
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r17: i64 = rt::round_to_int(f0_f);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                f.end_block(BlockId(17));
                if ALL { f.charge()?; }
                match f.delay(3, r17, Some(BlockId(18)))? { Some(next) => next, None => return Ok(None) }
            }
            18 => {
                // Block 18, from node 25.
                // node 25: call "probe::twice"
                f.charge()?;
                let r18: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(18))])?; }
                f.end_block(BlockId(18));
                if ALL { f.charge()?; }
                // Block 19, from node 26.
                // node 26: emit "e0"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(26, e))?;
                f.end_block(BlockId(19));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
