//! Graph `rand_028` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1076465a7b091d6b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_028`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_028", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1076465a7b091d6b;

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
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(7.0),
            Value::Vec4(Vec4::new(1.0, 0.5, 2.0, 1.0)),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(1e-7),
            Value::Transform(Transform::IDENTITY),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, 1.0, -3.25), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, 2.0) }))
        .host_items(&["probe::tag", "probe::pick", "p.entity", "probe::weigh", "probe::ratio", "probe::poke", "fx.mix", "p.float", "p.vec4", "fx.count", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(17)
        .block(18)
        .block(19)
        .block(20)
        .block(27)
        .block(34)
        .block(35)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 8: get "p.entity"
                f.charge()?;
                let r6: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                // node 7: call "probe::pick", directly
                f.charge()?;
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r6;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
                let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                // node 9: get "p.entity"
                f.charge()?;
                let r7: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 6: call "probe::pick", directly
                f.charge()?;
                let a0 = r5;
                let a1 = r7;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::pick", "b", e)))?;
                let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                if !ALL { f.charge_n(2)?; }
                // node 12: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 11: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let a0 = f0_f;
                let a1 = r11;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
                let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 14: IntRem
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_rem(r15, r11);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 16: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r16: i64 = i64::max(0, f1_i);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 13: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r13;
                let a1 = r16;
                f.direct_call();
                let r12: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(13, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: Ne
                if ALL { f.charge()?; }
                let r8: bool = r9 != r12;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 5: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r8;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
                let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 17.
                // node 17: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 18.
                // node 18: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 19.
                // node 12: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 11: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let a0 = f0_f;
                let a1 = r11;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
                let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 14: IntRem
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_rem(r15, r11);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 16: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r16: i64 = i64::max(0, f1_i);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 13: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r13;
                let a1 = r16;
                f.direct_call();
                let r12: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(13, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 10: Ne
                if ALL { f.charge()?; }
                let r8: bool = r9 != r12;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                if r8 { BlockId(4) } else { return Ok(None) }
            }
            4 => {
                // Block 4, from node 20.
                // node 24: get "p.float"
                f.charge()?;
                let r21: f64 = rt::float_of(&f.host_value(7, PinType::Float).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                if !ALL { f.charge_n(2)?; }
                // node 23: FloatMax
                if ALL { f.charge()?; }
                let r20: f64 = rt::float_max(7.0, r21);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 26: get "p.vec4"
                if ALL { f.charge()?; }
                let r23: Vec4 = rt::vec4_of(&f.host_value(8, PinType::Vec4).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec4(r23));
                }
                if !ALL { f.charge_n(5)?; }
                // node 25: Vec4Dot
                if ALL { f.charge()?; }
                let r22: f64 = f64::from(Vec4::new(1.0, 0.5, 2.0, 1.0).dot(r23));
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 22: FloatMax
                if ALL { f.charge()?; }
                let r19: f64 = rt::float_max(r20, r22);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 21: FloatRound
                if ALL { f.charge()?; }
                let r18: i64 = rt::round_to_int(r19);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 20: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r37: f64 = f1_f;
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                // node 20: call "fx.mix"
                if ALL { f.charge()?; }
                let r17: f64 = rt::float_of(&f.host_call_value(6, &[Value::Int(r18), Value::Float(r37)], PinType::Float).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 27.
                // node 12: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 11: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let a0 = f0_f;
                let a1 = r11;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
                let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 14: IntRem
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_rem(r15, r11);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 16: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r16: i64 = i64::max(0, f1_i);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 13: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r13;
                let a1 = r16;
                f.direct_call();
                let r12: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(13, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_end(8, BlockId(5))?; }
                // node 10: Ne
                if ALL { f.charge()?; }
                let r8: bool = r9 != r12;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 31: time
                if ALL { f.charge()?; }
                let r27: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                let r28: i64 = f.tick();
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                // node 30: FloatAbs
                if ALL { f.charge()?; }
                let r26: f64 = f64::abs(r27);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 33: time
                if ALL { f.charge()?; }
                let r30: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                let r31: i64 = f.tick();
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 32: FloatSub
                if ALL { f.charge()?; }
                let r29: f64 = rt::float_sub(r30, 1e-7);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 29: Eq
                if ALL { f.charge()?; }
                let r25: bool = r26 == r29;
                if ALL {
                    f.set(Reg(25), Value::Bool(r25));
                }
                // node 28: BoolXor
                if ALL { f.charge()?; }
                let r24: bool = r8 ^ r25;
                if ALL {
                    f.set(Reg(24), Value::Bool(r24));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                if r24 { BlockId(6) } else { BlockId(7) }
            }
            6 => {
                // Block 6, from node 34.
                // node 34: call "fx.count"
                f.charge()?;
                let r32: i64 = rt::int_of(&f.host_call_value(9, &[], PinType::Int).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 35.
                // node 35: set "p.transform"
                f.charge()?;
                f.host_set(10, Value::Transform(Transform::IDENTITY)).map_err(|e| rt::at_node(35, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
