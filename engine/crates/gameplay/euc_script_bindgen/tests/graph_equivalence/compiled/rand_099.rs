//! Graph `rand_099` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfa8a7927c90c2c33`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_099`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_099", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfa8a7927c90c2c33;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Float, Value::Float(-3.75))
        .delay(5)
        .do_once(10, false)
        .host_items(&["p.int", "probe::tag", "p.entity", "p.float", "p.vec3", "fx.note", "probe::pick"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(5)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .delay_block(5, 0, Some(BlockId(1)))
        .block(10)
        .block(10)
        .block(11)
        .block(14)
        .block(23)
        .block(30)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 8: get "p.int"
                f.charge()?;
                let r4: i64 = rt::int_of(&f.host_value(0, PinType::Int).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_end(4, BlockId(0))?; }
                // node 9: time
                if ALL { f.charge()?; }
                let r5: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: i64 = f.tick();
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 7: IntMul
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_mul(r4, r6);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 6: IntMin
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r2: i64 = i64::min(f1_i, r3);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r2, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 10.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 10.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 11.
                // node 12: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: time
                if ALL { f.charge()?; }
                let r5: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: i64 = f.tick();
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 13: Gt
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r9: bool = f0_f > r5;
                if ALL {
                    f.set(Reg(9), Value::Bool(r9));
                }
                // node 11: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r8;
                let a1 = r9;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::tag", "e", e)))?;
                let r7: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 14.
                // node 18: get "p.vec3"
                f.charge()?;
                let r15: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                if !ALL { f.charge_n(3)?; }
                // node 19: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 17: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r14: Quat = rt::quat_from_axis_angle(r15, r16 as f32);
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                // node 21: get "p.vec3"
                if ALL { f.charge()?; }
                let r19: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                // node 22: get "p.vec3"
                f.charge()?;
                let r20: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                if !ALL { f.charge_n(4)?; }
                // node 20: Vec3Add
                if ALL { f.charge()?; }
                let r18: Vec3 = r19 + r20;
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 16: QuatRotate
                if ALL { f.charge()?; }
                let r13: Vec3 = r14.rotate(r18);
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 15: BreakVec3
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r13.x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r13.y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r13.z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 14: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Float(r12)).map_err(|e| rt::at_node(14, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 23.
                // node 12: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 27: get "p.entity"
                f.charge()?;
                let r24: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(24), Value::Entity(r24));
                }
                // node 28: get "p.entity"
                f.charge()?;
                let r25: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(25), Value::Entity(r25));
                }
                // node 26: call "probe::pick", directly
                f.charge()?;
                let a0 = r24;
                let a1 = r25;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(26, rt::arg_failed("probe::pick", "b", e)))?;
                let r23: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(23), Value::Entity(r23));
                }
                // node 29: call "probe::pick", directly
                f.charge()?;
                let a0 = r25;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(29, rt::arg_failed("probe::pick", "b", e)))?;
                let r26: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(26), Value::Entity(r26));
                }
                // node 25: call "probe::pick", directly
                f.charge()?;
                let a0 = r23;
                let a1 = r26;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(25, rt::arg_failed("probe::pick", "b", e)))?;
                let r22: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(22), Value::Entity(r22));
                }
                // node 24: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r22;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::pick", "b", e)))?;
                let r21: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(21), Value::Entity(r21));
                }
                // node 23: call "fx.note"
                f.charge()?;
                f.host_call(5, &[Value::Entity(r21), Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(23, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 30.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
