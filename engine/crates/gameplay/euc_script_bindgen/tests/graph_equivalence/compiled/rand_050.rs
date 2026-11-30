//! Graph `rand_050` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x681ab9c858655064`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_050`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_050", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x681ab9c858655064;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Vec3(Vec3::new(2.0, 0.125, 2.0)),
            Value::Int(i64::MIN),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, 2.0, 0.5), rotation: Quat::IDENTITY, scale: Vec3::new(1.0, -1.0, 0.5) }))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 1.0)))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, 0.5, 0.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(0.5, 2.0, 0.5) }))
        .do_once(5, true)
        .host_items(&["p.vec3", "p.float", "probe::ratio", "fx.count", "probe::poke", "p.transform", "p.quat", "fx.note", "p.entity", "p.int"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(9)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(10)), &[])
        .block(5)
        .block(5)
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(14)
        .block(15)
        .block(17)
        .block(18)
        .block(19)
        .block(21)
        .block(23)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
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
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                // node 6: set "p.vec3"
                f.charge()?;
                f.host_set(0, Value::Vec3(Vec3::new(2.0, 0.125, 2.0))).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 7.
                // node 7: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 8.
                // node 8: emit "e1"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 9.
                // node 12: get "p.float"
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                if !ALL { f.charge_n(3)?; }
                // node 11: FloatRound
                if ALL { f.charge()?; }
                let r3: i64 = rt::round_to_int(r4);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 13: IntMul
                if ALL { f.charge()?; }
                let r5: i64 = i64::wrapping_mul(r3, i64::MIN);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 10: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r3;
                let a1 = r5;
                f.direct_call();
                let r2: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(10, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                // node 9: set "p.float"
                f.charge()?;
                f.host_set(1, Value::Float(r2)).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 14.
                // node 14: call "fx.count"
                if ALL { f.charge()?; }
                let r6: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 15.
                // node 16: get "p.vec3"
                if ALL { f.charge()?; }
                let r7: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 15: set "p.vec3"
                f.charge()?;
                f.host_set(0, Value::Vec3(r7)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 17.
                // node 16: get "p.vec3"
                if ALL { f.charge()?; }
                let r7: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 17: set "p.vec3"
                f.charge()?;
                f.host_set(0, Value::Vec3(r7)).map_err(|e| rt::at_node(17, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            9 => {
                // Block 9, from node 18.
                // node 18: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            10 => {
                // Block 10, from node 19.
                // node 20: get "p.transform"
                f.charge()?;
                let r8: Transform = rt::transform_of(&f.host_value(5, PinType::Transform).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 19: set "p.transform"
                f.charge()?;
                f.host_set(5, Value::Transform(r8)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(10))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 21.
                // node 16: get "p.vec3"
                if ALL { f.charge()?; }
                let r7: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 22: QuatFromEuler
                if ALL { f.charge()?; }
                let r9: Quat = rt::quat_from_euler(r7);
                if ALL {
                    f.set(Reg(9), Value::Quat(r9));
                }
                // node 21: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Quat(r9)).map_err(|e| rt::at_node(21, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(11))])?; }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                // Block 12, from node 23.
                // node 24: get "p.entity"
                if ALL { f.charge()?; }
                let r10: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 16: get "p.vec3"
                f.charge()?;
                let r7: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 28: get "p.vec3"
                f.charge()?;
                let r19: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                // node 29: get "p.int"
                f.charge()?;
                let r20: i64 = rt::int_of(&f.host_value(9, PinType::Int).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                if !ALL { f.charge_n(5)?; }
                // node 27: Int to Float
                if ALL { f.charge()?; }
                let r23: f64 = rt::widen(r20);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 27: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r18: Quat = rt::quat_from_axis_angle(r19, r23 as f32);
                if ALL {
                    f.set(Reg(18), Value::Quat(r18));
                }
                // node 26: Break Quat
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(r18.x);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r18.y);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r18.z);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r18.w);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 25: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r7, r16 as f32);
                let r11: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: f64 = wind.1;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = wind.2;
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 23: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(7, &[Value::Entity(r10), Value::Vec3(r11)], None).map_err(|e| rt::at_node(23, e))?;
                f.end_block(BlockId(12));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
