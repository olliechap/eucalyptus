//! Graph `rand_012` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x202bac38e9da835f`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_012`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_012", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x202bac38e9da835f;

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
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(1),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::new(-3.25, 0.0)),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(-3.25, 0.125, 0.5, 2.0)))
        .do_once(9, false)
        .host_items(&["fx.count", "p.int", "p.vec2", "probe::bump", "p.vec3", "p.float"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(1)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(5)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(9)
        .block(9)
        .block(10)
        .block(11)
        .block(17)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 7: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(0)
            }
            1 => {
                // Block 1, from node 8.
                // node 8: call "fx.count"
                f.charge()?;
                let r4: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 9.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                // node 10: set "p.int"
                f.charge()?;
                f.host_set(1, Value::Int(1)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 11.
                // node 15: get "p.vec2"
                f.charge()?;
                let r8: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec2(r8));
                }
                if !ALL { f.charge_n(5)?; }
                // node 14: Vec2Sub
                if ALL { f.charge()?; }
                let r7: Vec2 = r8 - Vec2::ZERO;
                if ALL {
                    f.set(Reg(7), Value::Vec2(r7));
                }
                // node 13: Vec2Add
                if ALL { f.charge()?; }
                let r6: Vec2 = r7 + Vec2::new(-3.25, 0.0);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                // node 16: Vec2Sub
                if ALL { f.charge()?; }
                let r9: Vec2 = r6 - r6;
                if ALL {
                    f.set(Reg(9), Value::Vec2(r9));
                }
                // node 12: Vec2Add
                if ALL { f.charge()?; }
                let r5: Vec2 = r6 + r9;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 11: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec2(r5)).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 17.
                // node 21: get "p.vec3"
                if ALL { f.charge()?; }
                let r14: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 20: Vec3Length
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(r14.length());
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 22: get "p.float"
                if ALL { f.charge()?; }
                let r15: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                if !ALL { f.charge_n(3)?; }
                // node 19: FloatMul
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_mul(r13, r15);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 18: FloatRound
                if ALL { f.charge()?; }
                let r11: i64 = rt::round_to_int(r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 23: get "p.int"
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 17: call "probe::bump", directly
                f.charge()?;
                let a0 = r11;
                let a1 = r16;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(17, rt::arg_failed("probe::bump", "tag", e)))?;
                let r10: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
