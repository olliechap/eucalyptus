//! Graph `rand_143` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x73568a5947768e12`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_143`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_143", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x73568a5947768e12;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(5),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Float, Value::Float(2.25))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 0.125, 0.0, 0.5)))
        .host_items(&["p.vec2", "p.float", "fx.mix", "p.int", "probe::weigh", "probe::twice", "fx.note", "p.entity", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(14)
        .block(25)
        .block(26)
        .block(27)
        .block(29)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 11: get "p.vec2"
                f.charge()?;
                let r6: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: Vec2Add
                if ALL { f.charge()?; }
                let r5: Vec2 = Vec2::ZERO + r6;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 13: get "p.float"
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: FloatMul
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_mul(0.0, r8);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 9: Vec2Scale
                if ALL { f.charge()?; }
                let r4: Vec2 = r5 * r7 as f32;
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                // node 8: Vec2Add
                if ALL { f.charge()?; }
                let r3: Vec2 = r4 + r5;
                if ALL {
                    f.set(Reg(3), Value::Vec2(r3));
                }
                // node 7: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec2(r3)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 14.
                // node 18: get "p.int"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 19: get "p.int"
                f.charge()?;
                let r14: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                if !ALL { f.charge_n(5)?; }
                // node 17: IntMin
                if ALL { f.charge()?; }
                let r12: i64 = i64::min(r13, r14);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 16: IntMax
                if ALL { f.charge()?; }
                let r11: i64 = i64::max(r12, r14);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 15: Int to Float
                if ALL { f.charge()?; }
                let r29: f64 = rt::widen(r11);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 15: FloatRound
                if ALL { f.charge()?; }
                let r10: i64 = rt::round_to_int(r29);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 23: get "p.float"
                if ALL { f.charge()?; }
                let r18: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                if !ALL { f.charge_n(2)?; }
                // node 24: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 22: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r18;
                let a1 = r20;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(22, rt::arg_failed("probe::weigh", "y", e)))?;
                let r17: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                if !ALL { f.charge_n(3)?; }
                // node 21: FloatAbs
                if ALL { f.charge()?; }
                let r16: f64 = f64::abs(r17);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 20: FloatNeg
                if ALL { f.charge()?; }
                let r15: f64 = -r16;
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 14: call "fx.mix"
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r10), Value::Float(r15)], PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 25.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 26.
                // node 26: call "probe::twice"
                f.charge()?;
                let r21: i64 = rt::int_of(&f.host_call_value(5, &[], PinType::Int).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 27.
                // node 11: get "p.vec2"
                if ALL { f.charge()?; }
                let r6: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: Vec2Add
                if ALL { f.charge()?; }
                let r5: Vec2 = Vec2::ZERO + r6;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 13: get "p.float"
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: FloatMul
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_mul(0.0, r8);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 9: Vec2Scale
                if ALL { f.charge()?; }
                let r4: Vec2 = r5 * r7 as f32;
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                // node 28: Break Vec2
                if ALL { f.charge()?; }
                let r23: f64 = f64::from(r4.x);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(r4.y);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 27: call "fx.mix"
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(5), Value::Float(r24)], PinType::Float).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 29.
                // node 30: get "p.entity"
                if ALL { f.charge()?; }
                let r25: Option<Entity> = rt::entity_of(&f.host_value(7, PinType::Entity).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(25), Value::Entity(r25));
                }
                // node 31: get "p.vec3"
                f.charge()?;
                let r26: Vec3 = rt::vec3_of(&f.host_value(8, PinType::Vec3).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(26), Value::Vec3(r26));
                }
                // node 29: call "fx.note"
                f.charge()?;
                f.host_call(6, &[Value::Entity(r25), Value::Vec3(r26)], None).map_err(|e| rt::at_node(29, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
