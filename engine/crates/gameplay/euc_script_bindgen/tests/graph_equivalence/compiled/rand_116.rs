//! Graph `rand_116` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc0dabb59f948064a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_116`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_116", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc0dabb59f948064a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(i64::MIN),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(1.0, 0.5, -3.25)))
        .variable("v1", PinType::Int, Value::Int(2147483648))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(2.0, 10.0, 10.0, 0.0)))
        .delay(6)
        .do_once(18, true)
        .do_once(28, true)
        .host_items(&["fx.count", "p.float", "probe::scaled", "p.vec4", "p.vec3", "p.quat", "p.transform", "fx.wrong", "p.int"])
        .events(&["e1", "e0", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(7)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(12)), &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(17)), &[])
        .delay_block(6, 0, Some(BlockId(1)))
        .block(7)
        .block(8)
        .block(13)
        .block(14)
        .block(15)
        .block(16)
        .block(17)
        .block(18)
        .block(18)
        .block(19)
        .block(26)
        .block(27)
        .block(28)
        .block(28)
        .block(29)
        .block(34)
        .block(35)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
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
                match f.delay(0, i64::MIN, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 7.
                // node 7: call "fx.count"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 8.
                // node 12: get "p.vec4"
                if ALL { f.charge()?; }
                let r10: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                if !ALL { f.charge_n(3)?; }
                // node 11: Vec4Add
                if ALL { f.charge()?; }
                let r9: Vec4 = r10 + Vec4::ZERO;
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                // node 10: Break Vec4
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 9: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r8;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r4: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 8: set "p.float"
                f.charge()?;
                f.host_set(1, Value::Float(r4)).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 13.
                // node 13: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 14.
                // node 14: emit "e0"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 15.
                // node 15: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 16.
                // node 16: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 17.
                // node 17: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7)), (1, BlockId(8))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 18.
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                match f.do_once(1, false, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 18.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 19.
                // node 21: get "p.quat"
                f.charge()?;
                let r12: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                // node 24: get "p.vec3"
                f.charge()?;
                let r15: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 25: get "p.vec3"
                f.charge()?;
                let r16: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 23: Vec3Add
                if ALL { f.charge()?; }
                let r14: Vec3 = r15 + r16;
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 12: get "p.vec4"
                if ALL { f.charge()?; }
                let r10: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                if !ALL { f.charge_n(5)?; }
                // node 11: Vec4Add
                if ALL { f.charge()?; }
                let r9: Vec4 = r10 + Vec4::ZERO;
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                // node 10: Break Vec4
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 22: Vec3Scale
                if ALL { f.charge()?; }
                let r13: Vec3 = r14 * r8 as f32;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 20: QuatRotate
                if ALL { f.charge()?; }
                let r11: Vec3 = r12.rotate(r13);
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                // node 19: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec3(r11)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(10))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 26.
                // node 26: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Int(0)).map_err(|e| rt::at_node(26, e))?;
                if !ALL { f.charge_end(2, BlockId(11))?; }
                // node 26: Copy
                if ALL { f.charge()?; }
                let r17: i64 = 0;
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            12 => {
                // Block 12, from node 27.
                // node 27: call "fx.count"
                f.charge()?;
                let r18: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(12)), (1, BlockId(14))])?; }
                f.end_block(BlockId(12));
                if ALL { f.charge()?; }
                // Block 14, from node 28.
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                match f.do_once(2, true, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 28.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.do_once(2, false, Some(BlockId(15)))? { Some(next) => next, None => return Ok(None) }
            }
            15 => {
                // Block 15, from node 29.
                // node 33: get "p.transform"
                f.charge()?;
                let r24: Transform = rt::transform_of(&f.host_value(6, PinType::Transform).map_err(|e| rt::at_node(33, e))?);
                if ALL {
                    f.set(Reg(24), Value::Transform(r24));
                }
                if !ALL { f.charge_n(4)?; }
                // node 32: TransformInverse
                if ALL { f.charge()?; }
                let r23: Transform = r24.inverse();
                if ALL {
                    f.set(Reg(23), Value::Transform(r23));
                }
                // node 31: TransformInverse
                if ALL { f.charge()?; }
                let r22: Transform = r23.inverse();
                if ALL {
                    f.set(Reg(22), Value::Transform(r22));
                }
                // node 30: Break Transform
                if ALL { f.charge()?; }
                let r19: Vec3 = r22.translation;
                if ALL {
                    f.set(Reg(19), Value::Vec3(r19));
                }
                let r20: Quat = r22.rotation;
                if ALL {
                    f.set(Reg(20), Value::Quat(r20));
                }
                let r21: Vec3 = r22.scale;
                if ALL {
                    f.set(Reg(21), Value::Vec3(r21));
                }
                // node 29: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Quat(r20)).map_err(|e| rt::at_node(29, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(15))])?; }
                f.end_block(BlockId(15));
                if ALL { f.charge()?; }
                // Block 16, from node 34.
                // node 34: emit "e2"
                if ALL { f.charge()?; }
                f.emit(2).map_err(|e| rt::at_node(34, e))?;
                f.end_block(BlockId(16));
                f.charge()?;
                return Ok(None)
            }
            17 => {
                // Block 17, from node 35.
                // node 36: get "p.int"
                f.charge()?;
                let r26: i64 = rt::int_of(&f.host_value(8, PinType::Int).map_err(|e| rt::at_node(36, e))?);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                if !ALL { f.charge_n(2)?; }
                // node 35: Int to Float
                if ALL { f.charge()?; }
                let r31: f64 = rt::widen(r26);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                // node 35: call "fx.wrong"
                if ALL { f.charge()?; }
                let r25: f64 = rt::float_of(&f.host_call_value(7, &[Value::Float(r31)], PinType::Float).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                f.end_block(BlockId(17));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
