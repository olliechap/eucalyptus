//! Graph `rand_152` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2f819cc3e7d0680b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_152`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_152", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2f819cc3e7d0680b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(1e-7),
        ])
        .variable("v0", PinType::Int, Value::Int(7))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .gate(13, false)
        .host_items(&["p.vec3", "fx.wrong", "fx.mix", "probe::id", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(3)])
        .block(5)
        .block(12)
        .block(13)
        .block(13)
        .block(13)
        .block(13)
        .block(14)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(8)?; }
                // Block 0, from node 5.
                // node 8: QuatToEuler
                if ALL { f.charge()?; }
                let r8: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 10: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 9: FloatClamp
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r9: f64 = rt::float_clamp(f0_f, r10, 0.0);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 7: Vec3Scale
                if ALL { f.charge()?; }
                let r7: Vec3 = r8 * r9 as f32;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 11: variable "v0"
                if ALL { f.charge()?; }
                let r12: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r20: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 6: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r7, r20 as f32);
                let r4: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                let r5: f64 = wind.1;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = wind.2;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 5: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec3(r4)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(9, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 12.
                // node 8: QuatToEuler
                if ALL { f.charge()?; }
                let r8: Vec3 = rt::quat_to_euler(Quat::IDENTITY);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 10: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 9: FloatClamp
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_clamp(f0_f, r10, 0.0);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 7: Vec3Scale
                if ALL { f.charge()?; }
                let r7: Vec3 = r8 * r9 as f32;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 11: variable "v0"
                if ALL { f.charge()?; }
                let r12: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r23: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 6: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r7, r23 as f32);
                let r4: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                let r5: f64 = wind.1;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = wind.2;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 12: call "fx.wrong"
                if ALL { f.charge()?; }
                let r13: f64 = rt::float_of(&f.host_call_value(1, &[Value::Float(r6)], PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 13.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 13.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 13.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 13.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 14.
                // node 17: get "p.bool"
                f.charge()?;
                let r17: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: BoolAnd
                if ALL { f.charge()?; }
                let r16: bool = false && r17;
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                // node 15: call "probe::id", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r16;
                f.direct_call();
                let r15: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 14: call "fx.mix"
                f.charge()?;
                let r14: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r15), Value::Float(1e-7)], PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
