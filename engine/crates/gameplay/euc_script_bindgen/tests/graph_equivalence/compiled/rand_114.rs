//! Graph `rand_114` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1f59745a7751a0a5`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_114`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_114", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1f59745a7751a0a5;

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
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::new(10.0, 0.0)),
            Value::Int(7),
            Value::Transform(Transform { translation: Vec3::new(-3.25, 2.0, 0.125), rotation: Quat::IDENTITY, scale: Vec3::new(2.0, 1.0, 1.0) }),
            Value::Int(0),
            Value::Int(7),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 1.0, 0.0, 10.0)))
        .delay(12)
        .gate(16, true)
        .host_items(&["p.float", "p.vec4", "p.transform", "p.int", "probe::tag", "p.bool", "probe::bump"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(11)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(8)
        .block(11)
        .delay_block(12, 0, Some(BlockId(4)))
        .block(14)
        .block(15)
        .block(16)
        .block(16)
        .block(16)
        .block(16)
        .block(17)
        .block(19)
        .block(21)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 6.
                // node 7: variable "v0"
                if ALL { f.charge()?; }
                let r4: Vec2 = f.var_as(0, rt::vec2_of).map_err(|e| rt::at_node(7, e))?;
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                // node 6: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec2(r4)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let r3: Vec2 = r4;
                if ALL {
                    f.set(Reg(3), Value::Vec2(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                // node 10: get "p.vec4"
                if ALL { f.charge()?; }
                let r6: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                if !ALL { f.charge_n(2)?; }
                // node 9: Vec4Dot
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r6.dot(Vec4::ZERO));
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 8: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Float(r5)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 11.
                // node 11: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec2(Vec2::new(10.0, 0.0))).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 11: Copy
                if ALL { f.charge()?; }
                let r7: Vec2 = Vec2::new(10.0, 0.0);
                if ALL {
                    f.set(Reg(7), Value::Vec2(r7));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // Block 3, from node 12.
                // node 13: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r8: i64 = i64::wrapping_mul(f1_i, 7);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r8, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 14.
                // node 14: set "p.transform"
                f.charge()?;
                f.host_set(2, Value::Transform(Transform { translation: Vec3::new(-3.25, 2.0, 0.125), rotation: Quat::IDENTITY, scale: Vec3::new(2.0, 1.0, 1.0) })).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 15.
                // node 15: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Int(0)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(8))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 8, from node 16.
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Close, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 16.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 16.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 16.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                if !ALL { f.charge_n(2)?; }
                // Block 10, from node 17.
                // node 18: variable "v1"
                if ALL { f.charge()?; }
                let r10: bool = f.var_as(1, rt::bool_of).map_err(|e| rt::at_node(18, e))?;
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                // node 17: call "probe::tag", directly
                if ALL { f.charge()?; }
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = r10;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::tag", "e", e)))?;
                let r9: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            11 => {
                // Block 11, from node 19.
                // node 20: get "p.bool"
                f.charge()?;
                let r11: bool = rt::bool_of(&f.host_value(5, PinType::Bool).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                f.end_block(BlockId(11));
                f.charge()?;
                if r11 { return Ok(None) } else { BlockId(12) }
            }
            12 => {
                if !ALL { f.charge_n(3)?; }
                // Block 12, from node 21.
                // node 13: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r8: i64 = i64::wrapping_mul(f1_i, 7);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 25: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 26: get "p.int"
                if ALL { f.charge()?; }
                let r18: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_n(3)?; }
                // node 24: IntAdd
                if ALL { f.charge()?; }
                let r15: i64 = i64::wrapping_add(r17, r18);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 28: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 29: get "p.int"
                if ALL { f.charge()?; }
                let r22: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                if !ALL { f.charge_n(4)?; }
                // node 27: IntMin
                if ALL { f.charge()?; }
                let r19: i64 = i64::min(r21, r22);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 23: IntMin
                if ALL { f.charge()?; }
                let r14: i64 = i64::min(r15, r19);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 22: IntSub
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_sub(r8, r14);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 21: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r8;
                let a1 = r13;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "tag", e)))?;
                let r12: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                f.end_block(BlockId(12));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
