//! Graph `rand_164` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x765db25e58474484`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_164`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_164", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x765db25e58474484;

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
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(-1.0, 2.0, 0.0)),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(2.0, 0.0, 0.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(0.5, 1.0, 1.0) }))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-1.0, 0.5, 1.0)))
        .variable("v2", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v3", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .do_once(7, false)
        .host_items(&["fx.fail", "probe::tag", "probe::pick", "p.entity", "p.quat", "probe::twice", "p.float", "p.vec3"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(1)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(8)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(14)
        .block(16)
        .block(17)
        .block(18)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                // node 8: call "fx.fail"
                f.charge()?;
                let f1_v = f.get(Reg(1));
                let r4: i64 = rt::int_of(&f.host_call_value(0, &[f1_v], PinType::Int).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(2)), (1, BlockId(3))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                // node 12: get "p.entity"
                f.charge()?;
                let r7: Option<Entity> = rt::entity_of(&f.host_value(3, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 11: call "probe::pick", directly
                f.charge()?;
                let f3_e = f.entity(Reg(3));
                let a0 = f3_e;
                let a1 = r7;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
                let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: Gt
                if ALL { f.charge()?; }
                let r8: bool = 0.0 > 0.0;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 10: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r6;
                let a1 = r8;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(10, rt::arg_failed("probe::tag", "e", e)))?;
                let r5: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 14.
                // node 15: variable "v2"
                if ALL { f.charge()?; }
                let r9: Quat = f.var_as(2, rt::quat_of).map_err(|e| rt::at_node(15, e))?;
                if ALL {
                    f.set(Reg(9), Value::Quat(r9));
                }
                // node 14: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Quat(r9)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 16.
                // node 16: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 17.
                // node 17: call "probe::twice"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_call_value(5, &[], PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 18.
                // node 20: get "p.vec3"
                f.charge()?;
                let r12: Vec3 = rt::vec3_of(&f.host_value(7, PinType::Vec3).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(12), Value::Vec3(r12));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: Vec3Dot
                if ALL { f.charge()?; }
                let r11: f64 = f64::from(r12.dot(Vec3::new(-1.0, 2.0, 0.0)));
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 18: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Float(r11)).map_err(|e| rt::at_node(18, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
