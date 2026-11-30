//! Graph `rand_082` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x3bd28fcdfbf70a83`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_082`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_082", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x3bd28fcdfbf70a83;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::new(2.0, 0.0)),
            Value::Vec4(Vec4::new(-1.0, -1.0, 10.0, 0.125)),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-3.25, 0.5, 2.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(0.5, 0.5, 2.0) }))
        .gate(24, false)
        .host_items(&["fx.wrong", "p.float", "probe::tag", "probe::pick", "p.entity", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(6)
        .block(13)
        .block(24)
        .block(24)
        .block(24)
        .block(24)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(3)?; }
                // Block 0, from node 6.
                // node 9: Break Vec2
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(Vec2::new(2.0, 0.0).x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(Vec2::new(2.0, 0.0).y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 12: get "p.float"
                if ALL { f.charge()?; }
                let r15: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                if !ALL { f.charge_n(4)?; }
                // node 10: FloatClamp
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_clamp(r13, r10, r15);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 8: Make Vec4
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r9: Vec4 = Vec4::new(f0_f as f32, f0_f as f32, r11 as f32, r12 as f32);
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                // node 7: Break Vec4
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 6: call "fx.wrong"
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_of(&f.host_call_value(0, &[Value::Float(r8)], PinType::Float).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 13.
                // node 15: get "p.entity"
                if ALL { f.charge()?; }
                let r18: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(18), Value::Entity(r18));
                }
                // node 16: get "p.entity"
                f.charge()?;
                let r19: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                // node 14: call "probe::pick", directly
                f.charge()?;
                let a0 = r18;
                let a1 = r19;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
                let r17: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(17), Value::Entity(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 20: time
                if ALL { f.charge()?; }
                let r26: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: i64 = f.tick();
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                // node 19: Vec4Scale
                if ALL { f.charge()?; }
                let r25: Vec4 = Vec4::new(-1.0, -1.0, 10.0, 0.125) * r26 as f32;
                if ALL {
                    f.set(Reg(25), Value::Vec4(r25));
                }
                // node 18: Break Vec4
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(r25.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r25.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r25.z);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(r25.w);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 23: get "p.vec3"
                if ALL { f.charge()?; }
                let r30: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(30), Value::Vec3(r30));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: Vec3Length
                if ALL { f.charge()?; }
                let r29: f64 = f64::from(r30.length());
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 21: FloatAbs
                if ALL { f.charge()?; }
                let r28: f64 = f64::abs(r29);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 17: Gt
                if ALL { f.charge()?; }
                let r20: bool = r22 > r28;
                if ALL {
                    f.set(Reg(20), Value::Bool(r20));
                }
                // node 13: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r17;
                let a1 = r20;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::tag", "e", e)))?;
                let r16: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(4))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 4, from node 24.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 24.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 24.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 24.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
