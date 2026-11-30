//! Graph `rand_001` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x35e30f1d47903da2`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_001`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_001", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x35e30f1d47903da2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::new(-1.0, 0.125)),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(-42.125),
            Value::Transform(Transform { translation: Vec3::new(2.0, -1.0, 2.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, -1.0, 1.0) }),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Int, Value::Int(0))
        .variable("v3", PinType::Entity, Value::Entity(None))
        .gate(7, true)
        .delay(24)
        .host_items(&["p.int", "fx.fail", "p.transform", "probe::place", "fx.note", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(2)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .block(10)
        .block(11)
        .delay_block(24, 1, Some(BlockId(7)))
        .block(25)
        .block(27)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 7.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 8.
                // node 9: get "p.int"
                f.charge()?;
                let r4: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 8: set "p.int"
                f.charge()?;
                f.host_set(0, Value::Int(r4)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 10.
                // node 10: call "fx.fail"
                if ALL { f.charge()?; }
                let f1_v = f.get(Reg(1));
                let r5: i64 = rt::int_of(&f.host_call_value(1, &[f1_v], PinType::Int).map_err(|e| rt::at_node(10, e))?);
                f.set(Reg(5), Value::Int(r5));
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 11.
                // node 15: get "p.transform"
                f.charge()?;
                let r9: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(9), Value::Transform(r9));
                }
                // node 16: get "p.transform"
                f.charge()?;
                let r10: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                if !ALL { f.charge_n(8)?; }
                // node 14: TransformMul
                if ALL { f.charge()?; }
                let r8: Transform = r9.mul_transform(&r10);
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 17: Int to Float
                if ALL { f.charge()?; }
                let f5_f = f.float(Reg(5));
                let r23: f64 = f5_f;
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 18: variable "v0"
                if ALL { f.charge()?; }
                let r12: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(18, e))?;
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 17: Int to Float
                if ALL { f.charge()?; }
                let r24: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 19: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 20: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 17: Make Vec4
                if ALL { f.charge()?; }
                let r11: Vec4 = Vec4::new(r23 as f32, r24 as f32, r13 as f32, r15 as f32);
                if ALL {
                    f.set(Reg(11), Value::Vec4(r11));
                }
                // node 13: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r8;
                let a1 = Vec2::new(-1.0, 0.125);
                let a2 = r11;
                let a3 = -42.125;
                f.direct_call();
                let r7: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(7), Value::Transform(r7));
                }
                // node 23: get "p.transform"
                f.charge()?;
                let r19: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(19), Value::Transform(r19));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: TransformMul
                if ALL { f.charge()?; }
                let r18: Transform = r19.mul_transform(&Transform { translation: Vec3::new(2.0, -1.0, 2.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, -1.0, 1.0) });
                if ALL {
                    f.set(Reg(18), Value::Transform(r18));
                }
                // node 21: TransformMul
                if ALL { f.charge()?; }
                let r17: Transform = r18.mul_transform(&r18);
                if ALL {
                    f.set(Reg(17), Value::Transform(r17));
                }
                // node 12: TransformMul
                if ALL { f.charge()?; }
                let r6: Transform = r7.mul_transform(&r17);
                if ALL {
                    f.set(Reg(6), Value::Transform(r6));
                }
                // node 11: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Transform(r6)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                BlockId(7)
            }
            7 => {
                // Block 7, from node 24.
                f.end_block(BlockId(7));
                f.charge()?;
                let f5_i = f.int(Reg(5));
                match f.delay(1, f5_i, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 25.
                // node 26: get "p.transform"
                f.charge()?;
                let r20: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(20), Value::Transform(r20));
                }
                // node 25: set "p.transform"
                f.charge()?;
                f.host_set(2, Value::Transform(r20)).map_err(|e| rt::at_node(25, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 27.
                // node 28: get "p.vec3"
                if ALL { f.charge()?; }
                let r21: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(21), Value::Vec3(r21));
                }
                // node 27: call "fx.note"
                f.charge()?;
                f.host_call(4, &[Value::Entity(None), Value::Vec3(r21)], None).map_err(|e| rt::at_node(27, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
