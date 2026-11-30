//! Graph `rand_127` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xe271053aa16fa4f5`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_127`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_127", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xe271053aa16fa4f5;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
            Value::Vec2(Vec2::new(0.125, 10.0)),
            Value::Int(5),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.5, -3.25)))
        .delay(11)
        .host_items(&["p.transform", "p.quat", "fx.spin", "p.vec2", "p.int", "probe::pick", "p.entity", "probe::poke", "probe::twice"])
        .events(&["e2", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(4)), &[])
        .block(6)
        .block(8)
        .block(10)
        .delay_block(11, 0, None)
        .block(18)
        .block(23)
        .block(24)
        .block(25)
        .block(26)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
                let r3: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Transform(r3));
                }
                // node 6: set "p.transform"
                f.charge()?;
                f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                return Ok(None)
            }
            1 => {
                // Block 1, from node 8.
                // node 9: call "fx.spin"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                let r4: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }), f0_v], PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 8: set "p.quat"
                f.charge()?;
                f.host_set(1, Value::Quat(r4)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 10: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Vec2(Vec2::new(0.125, 10.0))).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                BlockId(1)
            }
            3 => {
                // Block 3, from node 11.
                // node 15: get "p.int"
                f.charge()?;
                let r8: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_end(6, BlockId(3))?; }
                // node 16: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 14: IntDiv
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_div(r8, r10);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 13: IntAdd
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_add(r7, 5);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 17: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 12: IntMax
                if ALL { f.charge()?; }
                let r5: i64 = i64::max(r6, r12);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r5, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 18.
                // node 20: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let f2_e = f.entity(Reg(2));
                let a1 = f2_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(20, rt::arg_failed("probe::pick", "b", e)))?;
                let r14: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                // node 22: get "p.entity"
                f.charge()?;
                let r16: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                // node 21: call "probe::pick", directly
                f.charge()?;
                let a0 = f2_e;
                let a1 = r16;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
                let r15: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(15), Value::Entity(r15));
                }
                if !ALL { f.charge_end(2, BlockId(4))?; }
                // node 19: EntityEq
                if ALL { f.charge()?; }
                let r13: bool = Value::Entity(r14) == Value::Entity(r15);
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                if r13 { BlockId(5) } else { BlockId(7) }
            }
            5 => {
                // Block 5, from node 23.
                // node 23: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(23, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 24.
                // node 24: emit "e0"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(24, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 25.
                // node 25: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 26.
                // node 26: call "probe::twice"
                if ALL { f.charge()?; }
                let r17: i64 = rt::int_of(&f.host_call_value(8, &[], PinType::Int).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
