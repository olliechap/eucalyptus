//! Graph `rand_160` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1923d5482378f6fb`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_160`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_160", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1923d5482378f6fb;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Int(i64::MIN),
            Value::Int(65536),
            Value::Float(-42.125),
            Value::Float(1e-7),
            Value::Int(-1),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(2.0, 1.0, 1.0), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(1.0, 2.0, 2.0) }))
        .variable("v1", PinType::Float, Value::Float(1e-7))
        .do_once(26, true)
        .host_items(&["p.vec4", "p.float", "p.quat", "probe::bump", "fx.wrong", "p.vec3", "probe::poke", "fx.fail"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(4)), &[])
        .block(3)
        .block(12)
        .block(18)
        .block(19)
        .block(24)
        .block(25)
        .block(26)
        .block(26)
        .block(27)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                // node 7: get "p.vec4"
                f.charge()?;
                let r3: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                if !ALL { f.charge_n(3)?; }
                // node 6: Vec4Scale
                if ALL { f.charge()?; }
                let r2: Vec4 = r3 * 0.0;
                if ALL {
                    f.set(Reg(2), Value::Vec4(r2));
                }
                // node 5: Vec4Scale
                if ALL { f.charge()?; }
                let r1: Vec4 = r2 * -0.0;
                if ALL {
                    f.set(Reg(1), Value::Vec4(r1));
                }
                // node 10: get "p.float"
                if ALL { f.charge()?; }
                let r6: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                if !ALL { f.charge_n(5)?; }
                // node 11: variable "v1"
                if ALL { f.charge()?; }
                let r7: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 9: FloatMul
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_mul(r6, r7);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 8: FloatSub
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_sub(r5, r5);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 4: Vec4Scale
                if ALL { f.charge()?; }
                let r0: Vec4 = r1 * r4 as f32;
                if ALL {
                    f.set(Reg(0), Value::Vec4(r0));
                }
                // node 3: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec4(r0)).map_err(|e| rt::at_node(3, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 12.
                // node 11: variable "v1"
                if ALL { f.charge()?; }
                let r7: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(11, e))?;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 16: get "p.quat"
                if ALL { f.charge()?; }
                let r14: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                if !ALL { f.charge_end(5, BlockId(1))?; }
                // node 15: Break Quat
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r14.z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r14.w);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 17: Break Quat
                if ALL { f.charge()?; }
                let r15: f64 = f64::from(r14.x);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r14.y);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r14.z);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = f64::from(r14.w);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 14: FloatDiv
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_div(r10, r16);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 13: Ge
                if ALL { f.charge()?; }
                let r8: bool = r7 >= r9;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r8 { BlockId(2) } else { BlockId(3) }
            }
            2 => {
                // Block 2, from node 18.
                // node 18: call "probe::bump", directly
                f.charge()?;
                let a0 = i64::MIN;
                let a1 = 65536;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::bump", "tag", e)))?;
                let r19: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 19.
                // node 23: get "p.vec3"
                f.charge()?;
                let r27: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(27), Value::Vec3(r27));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: Vec3Add
                if ALL { f.charge()?; }
                let r26: Vec3 = r27 + r27;
                if ALL {
                    f.set(Reg(26), Value::Vec3(r26));
                }
                // node 21: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r25: Quat = rt::quat_from_axis_angle(r26, -42.125);
                if ALL {
                    f.set(Reg(25), Value::Quat(r25));
                }
                // node 20: Break Quat
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(r25.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r25.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(r25.z);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(r25.w);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 19: call "fx.wrong"
                if ALL { f.charge()?; }
                let r20: f64 = rt::float_of(&f.host_call_value(4, &[Value::Float(r21)], PinType::Float).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 24.
                // node 24: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 25.
                // node 25: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Float(1e-7)).map_err(|e| rt::at_node(25, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 26.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 26.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 27.
                // node 27: call "fx.fail"
                f.charge()?;
                let r28: i64 = rt::int_of(&f.host_call_value(7, &[Value::Int(-1)], PinType::Int).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
