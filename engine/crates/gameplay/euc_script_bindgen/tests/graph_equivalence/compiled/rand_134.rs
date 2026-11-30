//! Graph `rand_134` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x05764f58ea0795d7`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_134`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_134", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x05764f58ea0795d7;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(-1),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(1e-7),
        ])
        .variable("v0", PinType::Float, Value::Float(0.0))
        .variable("v1", PinType::Int, Value::Int(5))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .variable("v3", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-1.0, -1.0, 1.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, 0.5, -1.0) }))
        .do_once(6, true)
        .delay(23)
        .delay(24)
        .gate(31, false)
        .host_items(&["p.quat", "fx.pick", "p.vec3", "probe::pick", "fx.mix", "p.transform"])
        .events(&["e0", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(5)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(9)), &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(13)
        .block(17)
        .block(20)
        .delay_block(23, 1, Some(BlockId(7)))
        .delay_block(24, 2, Some(BlockId(8)))
        .block(25)
        .block(29)
        .block(31)
        .block(31)
        .block(31)
        .block(31)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                // node 11: get "p.vec3"
                f.charge()?;
                let r6: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 12: get "p.vec3"
                f.charge()?;
                let r7: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 10: call "fx.pick"
                f.charge()?;
                let r5: Vec3 = rt::vec3_of(&f.host_call_value(1, &[Value::Bool(false), Value::Vec3(r6), Value::Vec3(r7)], PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: Vec3Sub
                if ALL { f.charge()?; }
                let r4: Vec3 = r5 - r5;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 8: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r3: Quat = rt::quat_from_axis_angle(r4, 0.0);
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                // node 7: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 13.
                // node 16: call "probe::pick", directly
                if ALL { f.charge()?; }
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
                let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 15: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let a1 = r10;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::pick", "b", e)))?;
                let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 14: EntityValid
                if ALL { f.charge()?; }
                let r8: bool = matches!(Value::Entity(r9), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                if r8 { return Ok(None) } else { return Ok(None) }
            }
            4 => {
                if !ALL { f.charge_n(4)?; }
                // Block 4, from node 17.
                // node 19: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r29: f64 = f1_f;
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 19: FloatRound
                if ALL { f.charge()?; }
                let r13: i64 = rt::round_to_int(r29);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 18: IntDiv
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_div(r13, -1);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 17: call "fx.mix"
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_of(&f.host_call_value(4, &[Value::Int(r12), Value::Float(0.0)], PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                if !ALL { f.charge_n(3)?; }
                // Block 5, from node 20.
                // node 22: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 21: IntAdd
                if ALL { f.charge()?; }
                let r15: i64 = i64::wrapping_add(r17, 0);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 20: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Int(r15)).map_err(|e| rt::at_node(20, e))?;
                // node 20: Copy
                f.charge()?;
                let r14: i64 = r15;
                f.set(Reg(14), Value::Int(r14));
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 23.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                match f.delay(1, f1_i, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 24.
                f.end_block(BlockId(7));
                f.charge()?;
                let f14_i = f.int(Reg(14));
                match f.delay(2, f14_i, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 25.
                // node 28: get "p.quat"
                f.charge()?;
                let r23: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                if !ALL { f.charge_end(3, BlockId(8))?; }
                // node 27: Break Quat
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r23.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r23.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(r23.z);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r23.w);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 26: Le
                if ALL { f.charge()?; }
                let r18: bool = 1e-7 <= r20;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                if r18 { return Ok(None) } else { return Ok(None) }
            }
            9 => {
                if !ALL { f.charge_n(2)?; }
                // Block 9, from node 29.
                // node 30: variable "v3"
                if ALL { f.charge()?; }
                let r24: Transform = f.var_as(3, rt::transform_of).map_err(|e| rt::at_node(30, e))?;
                if ALL {
                    f.set(Reg(24), Value::Transform(r24));
                }
                // node 29: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Transform(r24)).map_err(|e| rt::at_node(29, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(9)), (1, BlockId(12))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 12, from node 31.
                f.end_block(BlockId(12));
                if ALL { f.charge()?; }
                match f.gate(3, GateAction::Close, Some(BlockId(14)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 31.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(3, GateAction::Enter, Some(BlockId(14)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 31.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(3, GateAction::Open, Some(BlockId(14)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 31.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(3, GateAction::Toggle, Some(BlockId(14)))? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 32.
                // node 32: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(32, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(14))])?; }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                // Block 15, from node 33.
                // node 33: emit "e2"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(33, e))?;
                f.end_block(BlockId(15));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
