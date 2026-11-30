//! Graph `rand_069` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xf893aa6432d87439`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_069`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_069", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xf893aa6432d87439;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.125, 0.0, 0.5), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(1.0, 1.0, 1.0) }))
        .gate(19, false)
        .host_items(&["p.transform", "probe::place", "p.vec3", "p.quat", "p.float", "p.vec4", "fx.mix"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(19)
        .block(19)
        .block(19)
        .block(19)
        .block(20)
        .block(22)
        .block(23)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 9: get "p.vec3"
                f.charge()?;
                let r6: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 10: get "p.quat"
                f.charge()?;
                let r7: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(7), Value::Quat(r7));
                }
                // node 11: get "p.vec3"
                f.charge()?;
                let r8: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 8: Make Transform
                if ALL { f.charge()?; }
                let r5: Transform = Transform { translation: r6, rotation: r7, scale: r8 };
                if ALL {
                    f.set(Reg(5), Value::Transform(r5));
                }
                // node 13: get "p.float"
                if ALL { f.charge()?; }
                let r10: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 12: Make Vec2
                if ALL { f.charge()?; }
                let r9: Vec2 = Vec2::new(r10 as f32, r10 as f32);
                if ALL {
                    f.set(Reg(9), Value::Vec2(r9));
                }
                // node 15: get "p.vec4"
                if ALL { f.charge()?; }
                let r12: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(12), Value::Vec4(r12));
                }
                if !ALL { f.charge_n(6)?; }
                // node 16: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 14: Vec4Scale
                if ALL { f.charge()?; }
                let r11: Vec4 = r12 * r13 as f32;
                if ALL {
                    f.set(Reg(11), Value::Vec4(r11));
                }
                // node 17: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r30: f64 = f1_f;
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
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
                // node 17: FloatDiv
                if ALL { f.charge()?; }
                let r15: f64 = rt::float_div(r30, r16);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 7: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r9;
                let a2 = r11;
                let a3 = r15;
                f.direct_call();
                let r4: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(4), Value::Transform(r4));
                }
                if !ALL { f.charge_n(2)?; }
                // node 6: TransformInverse
                if ALL { f.charge()?; }
                let r3: Transform = r4.inverse();
                if ALL {
                    f.set(Reg(3), Value::Transform(r3));
                }
                // node 5: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(3))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 3, from node 19.
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 19.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 19.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 19.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_n(2)?; }
                // Block 5, from node 20.
                // node 21: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 20: call "fx.mix"
                if ALL { f.charge()?; }
                let r18: f64 = rt::float_of(&f.host_call_value(6, &[Value::Int(r20), Value::Float(0.0)], PinType::Float).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 22.
                // node 22: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(22, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 23.
                // node 16: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 27: get "p.vec4"
                if ALL { f.charge()?; }
                let r28: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(28), Value::Vec4(r28));
                }
                if !ALL { f.charge_n(4)?; }
                // node 21: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 26: Int to Float
                if ALL { f.charge()?; }
                let r32: f64 = rt::widen(r20);
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                // node 26: Vec4Scale
                if ALL { f.charge()?; }
                let r27: Vec4 = r28 * r32 as f32;
                if ALL {
                    f.set(Reg(27), Value::Vec4(r27));
                }
                // node 28: get "p.vec4"
                if ALL { f.charge()?; }
                let r29: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(29), Value::Vec4(r29));
                }
                if !ALL { f.charge_n(3)?; }
                // node 25: Vec4Sub
                if ALL { f.charge()?; }
                let r26: Vec4 = r27 - r29;
                if ALL {
                    f.set(Reg(26), Value::Vec4(r26));
                }
                // node 24: Break Vec4
                if ALL { f.charge()?; }
                let r22: f64 = f64::from(r26.x);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r26.y);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(r26.z);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(r26.w);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 23: call "fx.mix"
                if ALL { f.charge()?; }
                let r21: f64 = rt::float_of(&f.host_call_value(6, &[Value::Int(r14), Value::Float(r22)], PinType::Float).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
