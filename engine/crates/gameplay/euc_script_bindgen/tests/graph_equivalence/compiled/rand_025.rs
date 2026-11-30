//! Graph `rand_025` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xffc9467bf074f7a1`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_025`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_025", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xffc9467bf074f7a1;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(100.0),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Vec4(Vec4::new(1.0, 0.125, 10.0, 10.0)),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(10.0, 0.0, 0.5)))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .variable("v3", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, 2.0, 1.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(2.0, -1.0, 1.0) }))
        .gate(15, true)
        .delay(19)
        .do_once(21, false)
        .do_once(22, true)
        .host_items(&["p.vec3", "p.quat", "fx.spin", "p.int", "p.vec4", "p.float"])
        .events(&["e1", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(8)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(8)
        .block(9)
        .block(10)
        .block(15)
        .block(15)
        .block(15)
        .block(15)
        .block(16)
        .block(17)
        .delay_block(19, 1, Some(BlockId(11)))
        .block(21)
        .block(21)
        .block(22)
        .block(22)
        .block(23)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 7: get "p.vec3"
                f.charge()?;
                let r5: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 6: set variable "v1"
                f.charge()?;
                f.store_var(1, Value::Vec3(r5)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(0)), (2, BlockId(1))])?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let r4: Vec3 = r5;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 9.
                // node 9: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(9, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 10.
                // node 11: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r23: f64 = f1_f;
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 14: get "p.quat"
                if ALL { f.charge()?; }
                let r12: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                // node 13: call "fx.spin"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r12), Value::Float(-0.0)], PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(3)?; }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 11: Make Quat
                if ALL { f.charge()?; }
                let r6: Quat = rt::quat_make(r23 as f32, r9 as f32, 0.0, 0.0);
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                // node 10: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Quat(r6)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 15.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 15.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 15.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 15.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 16.
                // node 16: emit "e2"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 17.
                // node 14: get "p.quat"
                if ALL { f.charge()?; }
                let r12: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                // node 13: call "fx.spin"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r12), Value::Float(-0.0)], PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(3)?; }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 18: Le
                if ALL { f.charge()?; }
                let r14: bool = r9 <= r9;
                if ALL {
                    f.set(Reg(14), Value::Bool(r14));
                }
                // node 17: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Bool(r14)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(9))])?; }
                // node 17: Copy
                if ALL { f.charge()?; }
                let r13: bool = r14;
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 19.
                // node 20: get "p.int"
                if ALL { f.charge()?; }
                let r15: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                f.end_block(BlockId(10));
                f.charge()?;
                match f.delay(1, r15, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 21.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.do_once(2, false, Some(BlockId(13)))? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 21.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(2, true, Some(BlockId(13)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 22.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.do_once(3, false, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 22.
                f.end_block(BlockId(14));
                f.charge()?;
                match f.do_once(3, true, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            15 => {
                // Block 15, from node 23.
                // node 27: get "p.float"
                f.charge()?;
                let r19: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 14: get "p.quat"
                f.charge()?;
                let r12: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                // node 13: call "fx.spin"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r12), Value::Float(-0.0)], PinType::Quat).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: Break Quat
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 26: Make Vec4
                if ALL { f.charge()?; }
                let r18: Vec4 = Vec4::new(100.0, 0.0, r19 as f32, r7 as f32);
                if ALL {
                    f.set(Reg(18), Value::Vec4(r18));
                }
                // node 25: Vec4Add
                if ALL { f.charge()?; }
                let r17: Vec4 = Vec4::ZERO + r18;
                if ALL {
                    f.set(Reg(17), Value::Vec4(r17));
                }
                // node 30: get "p.vec4"
                if ALL { f.charge()?; }
                let r22: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(22), Value::Vec4(r22));
                }
                if !ALL { f.charge_n(4)?; }
                // node 29: Vec4Add
                if ALL { f.charge()?; }
                let r21: Vec4 = r22 + Vec4::new(1.0, 0.125, 10.0, 10.0);
                if ALL {
                    f.set(Reg(21), Value::Vec4(r21));
                }
                // node 28: Vec4Sub
                if ALL { f.charge()?; }
                let r20: Vec4 = r18 - r21;
                if ALL {
                    f.set(Reg(20), Value::Vec4(r20));
                }
                // node 24: Vec4Add
                if ALL { f.charge()?; }
                let r16: Vec4 = r17 + r20;
                if ALL {
                    f.set(Reg(16), Value::Vec4(r16));
                }
                // node 23: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec4(r16)).map_err(|e| rt::at_node(23, e))?;
                f.end_block(BlockId(15));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
