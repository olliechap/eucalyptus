//! Graph `rand_156` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd9443aab30d6b972`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_156`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_156", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd9443aab30d6b972;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(2.25),
            Value::Int(0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .gate(20, true)
        .host_items(&["probe::tag", "p.entity", "fx.spin", "p.quat", "fx.fail", "probe::id", "p.int", "p.float", "probe::twice", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(0)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(7)), &[])
        .block(5)
        .block(12)
        .block(19)
        .block(20)
        .block(20)
        .block(20)
        .block(20)
        .block(21)
        .block(22)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 6: get "p.entity"
                f.charge()?;
                let r4: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 10: get "p.quat"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r23: f64 = f1_f;
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 9: call "fx.spin"
                if ALL { f.charge()?; }
                let r10: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r11), Value::Float(r23)], PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                if !ALL { f.charge_n(4)?; }
                // node 8: Break Quat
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
                // node 11: FloatNeg
                if ALL { f.charge()?; }
                let r12: f64 = -2.25;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 7: Ne
                if ALL { f.charge()?; }
                let r5: bool = r6 != r12;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 5: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r5;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
                let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 12.
                // node 15: get "p.int"
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 17: get "p.float"
                f.charge()?;
                let r18: f64 = rt::float_of(&f.host_value(7, PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                if !ALL { f.charge_n(3)?; }
                // node 18: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 16: Ge
                if ALL { f.charge()?; }
                let r17: bool = r18 >= r19;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                // node 14: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r16;
                let a1 = r17;
                f.direct_call();
                let r15: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: IntAdd
                if ALL { f.charge()?; }
                let r14: i64 = i64::wrapping_add(r15, 0);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 12: call "fx.fail"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_call_value(4, &[Value::Int(r14)], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 19.
                // node 19: call "probe::twice"
                if ALL { f.charge()?; }
                let r21: i64 = rt::int_of(&f.host_call_value(8, &[], PinType::Int).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 20.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 20.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 20.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 20.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 21.
                // node 10: get "p.quat"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r26: f64 = f1_f;
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 9: call "fx.spin"
                if ALL { f.charge()?; }
                let r10: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r11), Value::Float(r26)], PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: Break Quat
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
                // node 21: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(7, Value::Float(r6)).map_err(|e| rt::at_node(21, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 22.
                // node 23: get "p.transform"
                if ALL { f.charge()?; }
                let r22: Transform = rt::transform_of(&f.host_value(9, PinType::Transform).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(22), Value::Transform(r22));
                }
                // node 22: set "p.transform"
                f.charge()?;
                f.host_set(9, Value::Transform(r22)).map_err(|e| rt::at_node(22, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
