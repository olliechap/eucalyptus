//! Graph `rand_089` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa9bb57f1721b7ce1`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_089`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_089", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa9bb57f1721b7ce1;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 0.5)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .do_once(6, true)
        .host_items(&["p.vec3", "fx.pick", "p.bool", "fx.count", "fx.mix"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(15)
        .block(16)
        .block(17)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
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
                // Block 0, from node 6.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                if !ALL { f.charge_n(4)?; }
                // Block 2, from node 7.
                // node 10: Break Transform
                if ALL { f.charge()?; }
                let r7: Vec3 = Transform::IDENTITY.translation;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                let r8: Quat = Transform::IDENTITY.rotation;
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                let r9: Vec3 = Transform::IDENTITY.scale;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r19: f64 = f1_f;
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 9: Vec3Scale
                if ALL { f.charge()?; }
                let r6: Vec3 = r7 * r19 as f32;
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 13: get "p.bool"
                if ALL { f.charge()?; }
                let r12: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: variable "v1"
                if ALL { f.charge()?; }
                let r13: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 12: call "fx.pick"
                if ALL { f.charge()?; }
                let r11: Vec3 = rt::vec3_of(&f.host_call_value(1, &[Value::Bool(r12), Value::Vec3(r13), Value::Vec3(r7)], PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                if !ALL { f.charge_n(3)?; }
                // node 11: Vec3Dot
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r11.dot(Vec3::ZERO));
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 8: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r6, r10 as f32);
                let r3: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                let r4: f64 = wind.1;
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = wind.2;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 7: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec3(r3)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 15.
                // node 15: call "fx.count"
                if ALL { f.charge()?; }
                let r14: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 16.
                // node 16: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 17.
                // node 18: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 17: call "fx.mix"
                if ALL { f.charge()?; }
                let f1_v = f.get(Reg(1));
                let r15: f64 = rt::float_of(&f.host_call_value(4, &[f1_v, Value::Float(r16)], PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
