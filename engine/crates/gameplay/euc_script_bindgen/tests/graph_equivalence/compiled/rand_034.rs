//! Graph `rand_034` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6c838ce73a6f429b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_034`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_034", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6c838ce73a6f429b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(1.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(2.0, 0.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .delay(9)
        .host_items(&["p.transform", "fx.wrong", "p.float", "p.vec2", "probe::tag", "probe::pick", "p.entity", "probe::scaled"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(1)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(2)), &[])
        .block(6)
        .block(8)
        .delay_block(9, 0, Some(BlockId(3)))
        .block(11)
        .block(18)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 7: get "p.transform"
                f.charge()?;
                let r2: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(2), Value::Transform(r2));
                }
                // node 6: set "p.transform"
                f.charge()?;
                f.host_set(0, Value::Transform(r2)).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 8.
                // node 8: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // Block 2, from node 9.
                // node 10: FloatRound
                if ALL { f.charge()?; }
                let r3: i64 = rt::round_to_int(1.0);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.delay(0, r3, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 11.
                // node 15: get "p.float"
                f.charge()?;
                let r8: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: FloatDiv
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_div(0.0, r8);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 16: get "p.float"
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: Make Vec2
                if ALL { f.charge()?; }
                let r6: Vec2 = Vec2::new(r7 as f32, r9 as f32);
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                // node 17: get "p.vec2"
                if ALL { f.charge()?; }
                let r10: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                if !ALL { f.charge_n(2)?; }
                // node 12: Vec2Dot
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r6.dot(r10));
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 11: call "fx.wrong"
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_of(&f.host_call_value(1, &[Value::Float(r5)], PinType::Float).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 18.
                // node 20: get "p.entity"
                if ALL { f.charge()?; }
                let r13: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(13), Value::Entity(r13));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: variable "v1"
                if ALL { f.charge()?; }
                let r14: Option<Entity> = f.var_as(1, rt::entity_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                // node 19: call "probe::pick", directly
                if ALL { f.charge()?; }
                let a0 = r13;
                let a1 = r14;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::pick", "b", e)))?;
                let r12: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                // node 15: get "p.float"
                f.charge()?;
                let r8: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: FloatDiv
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_div(0.0, r8);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 23: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = 0.0;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(23, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r16: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 22: Gt
                if ALL { f.charge()?; }
                let r15: bool = r7 > r16;
                if ALL {
                    f.set(Reg(15), Value::Bool(r15));
                }
                // node 18: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r15;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::tag", "e", e)))?;
                let r11: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(11), Value::Entity(r11));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
