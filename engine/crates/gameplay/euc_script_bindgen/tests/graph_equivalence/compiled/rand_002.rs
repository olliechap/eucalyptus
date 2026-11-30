//! Graph `rand_002` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x087261ccfef6b853`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_002`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_002", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x087261ccfef6b853;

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
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(1),
            Value::Int(1),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(1.0, -3.25, 0.125, 0.5)))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .variable("v3", PinType::Int, Value::Int(0))
        .delay(8)
        .host_items(&["p.bool", "probe::bump", "probe::poke", "p.transform", "probe::place", "p.vec4", "p.vec2", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .delay_block(8, 0, Some(BlockId(2)))
        .block(9)
        .block(14)
        .block(15)
        .block(16)
        .block(18)
        .block(19)
        .block(20)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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
                if !ALL { f.charge_over(3, &[(1, BlockId(0)), (2, BlockId(1))])?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let r3: Vec2 = r4;
                if ALL {
                    f.set(Reg(3), Value::Vec2(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                match f.delay(0, f1_i, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 9.
                // node 13: get "p.bool"
                f.charge()?;
                let r8: bool = rt::bool_of(&f.host_value(0, PinType::Bool).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                if !ALL { f.charge_end(4, BlockId(2))?; }
                // node 12: BoolXor
                if ALL { f.charge()?; }
                let r7: bool = r8 ^ r8;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                // node 11: BoolNot
                if ALL { f.charge()?; }
                let r6: bool = !r7;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 10: BoolAnd
                if ALL { f.charge()?; }
                let r5: bool = r6 && r8;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r5 { return Ok(None) } else { return Ok(None) }
            }
            3 => {
                // Block 3, from node 14.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(4)), Some(BlockId(7)), None]) { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 15.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(5)), Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_n(2)?; }
                // Block 5, from node 16.
                // node 17: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r10: i64 = i64::wrapping_mul(f1_i, 1);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 16: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = f1_i;
                let a1 = r10;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::bump", "tag", e)))?;
                let r9: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 18.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 19.
                // node 19: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 20.
                // node 24: get "p.transform"
                if ALL { f.charge()?; }
                let r14: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 25: variable "v0"
                if ALL { f.charge()?; }
                let r15: Vec2 = f.var_as(0, rt::vec2_of).map_err(|e| rt::at_node(25, e))?;
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                // node 26: get "p.vec4"
                if ALL { f.charge()?; }
                let r16: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(16), Value::Vec4(r16));
                }
                if !ALL { f.charge_n(3)?; }
                // node 17: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r10: i64 = i64::wrapping_mul(f1_i, 1);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 23: Int to Float
                if ALL { f.charge()?; }
                let r24: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 23: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r14;
                let a1 = r15;
                let a2 = r16;
                let a3 = r24;
                f.direct_call();
                let r13: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(13), Value::Transform(r13));
                }
                // node 27: get "p.vec2"
                f.charge()?;
                let r17: Vec2 = rt::vec2_of(&f.host_value(6, PinType::Vec2).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec2(r17));
                }
                // node 29: get "p.vec4"
                f.charge()?;
                let r19: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec4(r19));
                }
                if !ALL { f.charge_n(3)?; }
                // node 30: variable "v1"
                if ALL { f.charge()?; }
                let r20: Vec4 = f.var_as(1, rt::vec4_of).map_err(|e| rt::at_node(30, e))?;
                if ALL {
                    f.set(Reg(20), Value::Vec4(r20));
                }
                // node 28: Vec4Sub
                if ALL { f.charge()?; }
                let r18: Vec4 = r19 - r20;
                if ALL {
                    f.set(Reg(18), Value::Vec4(r18));
                }
                // node 31: get "p.float"
                if ALL { f.charge()?; }
                let r21: f64 = rt::float_of(&f.host_value(7, PinType::Float).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 22: call "probe::place", directly
                f.charge()?;
                let a0 = r13;
                let a1 = r17;
                let a2 = r18;
                let a3 = r21;
                f.direct_call();
                let r12: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(12), Value::Transform(r12));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: TransformInverse
                if ALL { f.charge()?; }
                let r11: Transform = r12.inverse();
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                // node 20: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Transform(r11)).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
