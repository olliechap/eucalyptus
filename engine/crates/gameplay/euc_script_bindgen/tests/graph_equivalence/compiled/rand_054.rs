//! Graph `rand_054` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x10f4f6fbfe354d49`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_054`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_054", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x10f4f6fbfe354d49;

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
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Float(-3.75),
            Value::Float(-3.75),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .do_once(6, false)
        .do_once(15, true)
        .host_items(&["probe::twice", "fx.note", "p.vec3", "p.vec4", "p.float", "fx.wrong", "probe::tag", "p.entity", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(7)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(11)), &[Reg(3)])
        .block(5)
        .block(6)
        .block(6)
        .block(7)
        .block(9)
        .block(10)
        .block(12)
        .block(15)
        .block(15)
        .block(16)
        .block(17)
        .block(18)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: call "probe::twice"
                f.charge()?;
                let r4: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 7.
                // node 8: QuatToEuler
                if ALL { f.charge()?; }
                let r5: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 7: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(1, &[Value::Entity(None), Value::Vec3(r5)], None).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 9.
                // node 8: QuatToEuler
                if ALL { f.charge()?; }
                let r5: Vec3 = rt::quat_to_euler(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 });
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 9: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec3(r5)).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 10.
                // node 11: get "p.vec4"
                if ALL { f.charge()?; }
                let r6: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                // node 10: set "p.vec4"
                f.charge()?;
                f.host_set(3, Value::Vec4(r6)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 12.
                // node 14: get "p.float"
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_end(2, BlockId(6))?; }
                // node 13: Le
                if ALL { f.charge()?; }
                let r7: bool = -3.75 <= r8;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                if r7 { return Ok(None) } else { return Ok(None) }
            }
            7 => {
                // Block 7, from node 15.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 15.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 16.
                // node 14: get "p.float"
                f.charge()?;
                let r8: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 16: call "fx.wrong"
                f.charge()?;
                let r9: f64 = rt::float_of(&f.host_call_value(5, &[Value::Float(r8)], PinType::Float).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 17.
                // node 14: get "p.float"
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                if !ALL { f.charge_end(2, BlockId(10))?; }
                // node 13: Le
                if ALL { f.charge()?; }
                let r7: bool = -3.75 <= r8;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                if r7 { return Ok(None) } else { return Ok(None) }
            }
            11 => {
                // Block 11, from node 18.
                // node 19: get "p.entity"
                f.charge()?;
                let r11: Option<Entity> = rt::entity_of(&f.host_value(7, PinType::Entity).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(11), Value::Entity(r11));
                }
                // node 20: get "p.bool"
                f.charge()?;
                let r12: bool = rt::bool_of(&f.host_value(8, PinType::Bool).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 18: call "probe::tag", directly
                f.charge()?;
                let a0 = r11;
                let a1 = r12;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::tag", "e", e)))?;
                let r10: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
