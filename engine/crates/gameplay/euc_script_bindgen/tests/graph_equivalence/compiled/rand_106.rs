//! Graph `rand_106` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdeeb169e121e4865`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_106`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_106", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdeeb169e121e4865;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::new(0.0, 0.0, 10.0, 0.125)),
            Value::Transform(Transform::IDENTITY),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .gate(8, false)
        .host_items(&["probe::poke", "p.vec4", "p.vec3", "fx.pick"])
        .events(&["e2", "e1"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(6)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(7)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(8)
        .block(8)
        .block(8)
        .block(9)
        .block(11)
        .block(12)
        .block(13)
        .block(15)
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 7: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(4))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 4, from node 8.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 8.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 8.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_n(2)?; }
                // Block 5, from node 9.
                // node 10: Vec4Add
                if ALL { f.charge()?; }
                let r3: Vec4 = Vec4::ZERO + Vec4::new(0.0, 0.0, 10.0, 0.125);
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                // node 9: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Vec4(r3)).map_err(|e| rt::at_node(9, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                // Block 6, from node 11.
                // node 11: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                BlockId(6)
            }
            7 => {
                // Block 7, from node 12.
                // node 12: emit "e1"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 13.
                // node 14: variable "v0"
                if ALL { f.charge()?; }
                let r5: Quat = f.var_as(0, rt::quat_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(5), Value::Quat(r5));
                }
                // node 13: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Quat(r5)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(8, &[(1, BlockId(8))])?; }
                // node 13: Copy
                if ALL { f.charge()?; }
                let r4: Quat = r5;
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 15.
                // node 18: variable "v2"
                if ALL { f.charge()?; }
                let r8: Option<Entity> = f.var_as(2, rt::entity_of).map_err(|e| rt::at_node(18, e))?;
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 19: variable "v2"
                if ALL { f.charge()?; }
                let r9: Option<Entity> = f.var_as(2, rt::entity_of).map_err(|e| rt::at_node(19, e))?;
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 17: EntityEq
                if ALL { f.charge()?; }
                let r7: bool = Value::Entity(r8) == Value::Entity(r9);
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                // node 20: Break Transform
                if ALL { f.charge()?; }
                let r10: Vec3 = Transform::IDENTITY.translation;
                if ALL {
                    f.set(Reg(10), Value::Vec3(r10));
                }
                let r11: Quat = Transform::IDENTITY.rotation;
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                let r12: Vec3 = Transform::IDENTITY.scale;
                if ALL {
                    f.set(Reg(12), Value::Vec3(r12));
                }
                // node 22: variable "v1"
                if ALL { f.charge()?; }
                let r14: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(22, e))?;
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 23: get "p.vec3"
                if ALL { f.charge()?; }
                let r15: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 21: call "fx.pick"
                f.charge()?;
                let r13: Vec3 = rt::vec3_of(&f.host_call_value(3, &[Value::Bool(r7), Value::Vec3(r14), Value::Vec3(r15)], PinType::Vec3).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 16: call "fx.pick"
                f.charge()?;
                let r6: Vec3 = rt::vec3_of(&f.host_call_value(3, &[Value::Bool(r7), Value::Vec3(r12), Value::Vec3(r13)], PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 15: set "p.vec3"
                f.charge()?;
                f.host_set(2, Value::Vec3(r6)).map_err(|e| rt::at_node(15, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
