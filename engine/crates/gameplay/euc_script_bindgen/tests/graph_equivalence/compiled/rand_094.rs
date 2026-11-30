//! Graph `rand_094` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4385c3dccc9efeb5`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_094`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_094", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4385c3dccc9efeb5;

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
            Value::Bool(false),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.001),
            Value::Int(0),
            Value::Int(1),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .host_items(&["probe::tag", "p.entity", "fx.note", "p.transform", "fx.pick", "p.bool", "p.vec3", "probe::bump"])
        .events(&["e0", "e1", "e2"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(5)), &[])
        .block(5)
        .block(9)
        .block(10)
        .block(11)
        .block(19)
        .block(20)
        .block(21)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 6: get "p.entity"
                f.charge()?;
                let r4: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 8: get "p.entity"
                f.charge()?;
                let r6: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                if !ALL { f.charge_n(2)?; }
                // node 7: EntityValid
                if ALL { f.charge()?; }
                let r5: bool = matches!(Value::Entity(r6), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 5: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r5;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
                let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 9.
                // node 9: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 10: emit "e1"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 11.
                // node 15: get "p.transform"
                f.charge()?;
                let r14: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(14), Value::Transform(r14));
                }
                if !ALL { f.charge_n(2)?; }
                // node 14: Break Transform
                if ALL { f.charge()?; }
                let r11: Vec3 = r14.translation;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: Quat = r14.rotation;
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                let r13: Vec3 = r14.scale;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 17: get "p.bool"
                if ALL { f.charge()?; }
                let r16: bool = rt::bool_of(&f.host_value(5, PinType::Bool).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                // node 18: get "p.vec3"
                f.charge()?;
                let r17: Vec3 = rt::vec3_of(&f.host_value(6, PinType::Vec3).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 16: call "fx.pick"
                f.charge()?;
                let r15: Vec3 = rt::vec3_of(&f.host_call_value(4, &[Value::Bool(r16), Value::Vec3(Vec3::ZERO), Value::Vec3(r17)], PinType::Vec3).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                if !ALL { f.charge_n(3)?; }
                // node 13: Make Transform
                if ALL { f.charge()?; }
                let r10: Transform = Transform { translation: r11, rotation: r12, scale: r15 };
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                // node 12: Break Transform
                if ALL { f.charge()?; }
                let r7: Vec3 = r10.translation;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                let r8: Quat = r10.rotation;
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                let r9: Vec3 = r10.scale;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 11: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(2, &[Value::Entity(None), Value::Vec3(r7)], None).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 19.
                // node 19: emit "e2"
                if ALL { f.charge()?; }
                f.emit(2).map_err(|e| rt::at_node(19, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                BlockId(5)
            }
            5 => {
                // Block 5, from node 20.
                // node 20: emit "e1"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 21.
                // node 23: FloatRound
                if ALL { f.charge()?; }
                let r20: i64 = rt::round_to_int(0.001);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 25: IntDiv
                if ALL { f.charge()?; }
                let r22: i64 = rt::int_div(r20, 0);
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 24: IntSub
                if ALL { f.charge()?; }
                let r21: i64 = i64::wrapping_sub(r20, r22);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 22: IntRem
                if ALL { f.charge()?; }
                let r19: i64 = rt::int_rem(r20, r21);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 21: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r19;
                let a1 = 1;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "tag", e)))?;
                let r18: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
