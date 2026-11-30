//! Graph `rand_097` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x369f4d04d0fa03e5`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_097`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_097", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x369f4d04d0fa03e5;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.5),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Int(65536),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .gate(5, false)
        .host_items(&["p.int", "p.transform", "fx.pick", "p.bool", "p.vec3", "p.quat", "fx.fail"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(1)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(3)])
        .block(5)
        .block(5)
        .block(5)
        .block(5)
        .block(6)
        .block(7)
        .block(18)
        .block(19)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 5.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 6.
                // node 6: set "p.int"
                f.charge()?;
                let f1_v = f.get(Reg(1));
                f.host_set(0, f1_v).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 7.
                // node 11: get "p.bool"
                if ALL { f.charge()?; }
                let r7: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                // node 12: get "p.vec3"
                f.charge()?;
                let r8: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 10: call "fx.pick"
                f.charge()?;
                let r6: Vec3 = rt::vec3_of(&f.host_call_value(2, &[Value::Bool(r7), Value::Vec3(r8), Value::Vec3(Vec3::ZERO)], PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 14: get "p.vec3"
                f.charge()?;
                let r12: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Vec3(r12));
                }
                if !ALL { f.charge_n(3)?; }
                // node 13: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r12, 0.5);
                let r9: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                let r10: f64 = wind.1;
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = wind.2;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 9: Vec3Scale
                if ALL { f.charge()?; }
                let r5: Vec3 = r6 * r11 as f32;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 17: get "p.quat"
                if ALL { f.charge()?; }
                let r15: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(15), Value::Quat(r15));
                }
                if !ALL { f.charge_n(5)?; }
                // node 16: QuatRotate
                if ALL { f.charge()?; }
                let r14: Vec3 = r15.rotate(Vec3::ZERO);
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r25: f64 = f1_f;
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 15: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r13: Quat = rt::quat_from_axis_angle(r14, r25 as f32);
                if ALL {
                    f.set(Reg(13), Value::Quat(r13));
                }
                // node 8: Make Transform
                if ALL { f.charge()?; }
                let r4: Transform = Transform { translation: r5, rotation: r13, scale: Vec3::ZERO };
                if ALL {
                    f.set(Reg(4), Value::Transform(r4));
                }
                // node 7: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Transform(r4)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 18.
                // node 18: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 19.
                // node 22: IntMin
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r19: i64 = i64::min(65536, f1_i);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 21: IntSub
                if ALL { f.charge()?; }
                let r18: i64 = i64::wrapping_sub(f1_i, r19);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 23: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 20: IntAdd
                if ALL { f.charge()?; }
                let r17: i64 = i64::wrapping_add(r18, r21);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 19: call "fx.fail"
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_of(&f.host_call_value(6, &[Value::Int(r17)], PinType::Int).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
