//! Graph `rand_141` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb46eeed4af4cfeb3`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_141`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_141", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb46eeed4af4cfeb3;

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
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(65536),
            Value::Bool(true),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::new(0.0, 2.0)),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 0.0, 10.0, 0.5)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(10.0, 2.0, 0.125, 2.0)))
        .variable("v2", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .delay(4)
        .do_once(7, false)
        .host_items(&["probe::tag", "p.entity", "probe::pick", "p.int", "p.vec2", "fx.wrong"])
        .events(&["e0", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(6)), &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(5)
        .block(7)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(24)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.delay(0, 65536, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                // node 6: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 5: call "probe::tag", directly
                f.charge()?;
                let a0 = r3;
                let a1 = true;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
                let r2: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(2), Value::Entity(r2));
                }
                f.end_block(BlockId(1));
                f.charge()?;
                BlockId(0)
            }
            2 => {
                // Block 2, from node 7.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 7.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 8.
                // node 8: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 9.
                // node 9: emit "e2"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(9, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 10.
                // node 14: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 15: get "p.entity"
                f.charge()?;
                let r9: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 13: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r9;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 16: get "p.entity"
                f.charge()?;
                let r10: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 12: call "probe::pick", directly
                f.charge()?;
                let a0 = r7;
                let a1 = r10;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
                let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                // node 11: call "probe::pick", directly
                f.charge()?;
                let a0 = r6;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
                let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                // node 20: get "p.int"
                f.charge()?;
                let r15: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                if !ALL { f.charge_n(5)?; }
                // node 19: Int to Float
                if ALL { f.charge()?; }
                let r24: f64 = rt::widen(r15);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 19: Int to Float
                if ALL { f.charge()?; }
                let r25: f64 = rt::widen(r15);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 19: Make Vec2
                if ALL { f.charge()?; }
                let r14: Vec2 = Vec2::new(r24 as f32, r25 as f32);
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 18: Break Vec2
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 23: get "p.vec2"
                if ALL { f.charge()?; }
                let r19: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec2(r19));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: Vec2Add
                if ALL { f.charge()?; }
                let r18: Vec2 = r19 + Vec2::new(0.0, 2.0);
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                // node 21: Break Vec2
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(r18.x);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r18.y);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 17: Le
                if ALL { f.charge()?; }
                let r11: bool = r12 <= r17;
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                // node 10: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r11;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(10, rt::arg_failed("probe::tag", "e", e)))?;
                let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 24.
                // node 24: call "fx.wrong"
                if ALL { f.charge()?; }
                let r20: f64 = rt::float_of(&f.host_call_value(5, &[Value::Float(0.0)], PinType::Float).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
