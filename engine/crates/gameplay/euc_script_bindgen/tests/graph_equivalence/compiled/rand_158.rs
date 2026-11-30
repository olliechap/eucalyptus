//! Graph `rand_158` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x565e802a9f473e51`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_158`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_158", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x565e802a9f473e51;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v3", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .host_items(&["p.vec3", "p.quat", "fx.spin", "p.int", "probe::place", "p.vec2", "p.vec4", "p.bool", "p.float"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(12)
        .block(19)
        .block(20)
        .block(31)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 5: emit "e0"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 10: get "p.vec3"
            if ALL { f.charge()?; }
            let r8: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(8), Value::Vec3(r8));
            }
            // node 11: get "p.vec3"
            f.charge()?;
            let r9: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec3(r9));
            }
            if !ALL { f.charge_n(4)?; }
            // node 9: Vec3Sub
            if ALL { f.charge()?; }
            let r7: Vec3 = r8 - r9;
            if ALL {
                f.set(Reg(7), Value::Vec3(r7));
            }
            // node 8: QuatRotate
            if ALL { f.charge()?; }
            let r6: Vec3 = Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.rotate(r7);
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            // node 7: BreakVec3
            if ALL { f.charge()?; }
            let r3: f64 = f64::from(r6.x);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            let r4: f64 = f64::from(r6.y);
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            let r5: f64 = f64::from(r6.z);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 6: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Float(r5)).map_err(|e| rt::at_node(6, e))?;
            // node 6: Copy
            f.charge()?;
            let r2: f64 = r5;
            f.set(Reg(2), Value::Float(r2));
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 12.
            // node 14: call "fx.spin"
            if ALL { f.charge()?; }
            let r11: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }), Value::Float(0.0)], PinType::Quat).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            // node 17: get "p.int"
            f.charge()?;
            let r14: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(14), Value::Int(r14));
            }
            if !ALL { f.charge_n(5)?; }
            // node 16: IntRem
            if ALL { f.charge()?; }
            let r13: i64 = rt::int_rem(r14, 0);
            if ALL {
                f.set(Reg(13), Value::Int(r13));
            }
            // node 18: IntSub
            if ALL { f.charge()?; }
            let r15: i64 = i64::wrapping_sub(r13, 0);
            if ALL {
                f.set(Reg(15), Value::Int(r15));
            }
            // node 15: IntMax
            if ALL { f.charge()?; }
            let r12: i64 = i64::max(r13, r15);
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 13: Int to Float
            if ALL { f.charge()?; }
            let r36: f64 = rt::widen(r12);
            if ALL {
                f.set(Reg(36), Value::Float(r36));
            }
            // node 13: call "fx.spin"
            if ALL { f.charge()?; }
            let r10: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r11), Value::Float(r36)], PinType::Quat).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(10), Value::Quat(r10));
            }
            // node 12: set "p.quat"
            f.charge()?;
            f.host_set(1, Value::Quat(r10)).map_err(|e| rt::at_node(12, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 19.
            // node 19: emit "e1"
            f.charge()?;
            f.emit(1).map_err(|e| rt::at_node(19, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 20.
            // node 10: get "p.vec3"
            if ALL { f.charge()?; }
            let r8: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(8), Value::Vec3(r8));
            }
            // node 11: get "p.vec3"
            f.charge()?;
            let r9: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec3(r9));
            }
            if !ALL { f.charge_n(4)?; }
            // node 9: Vec3Sub
            if ALL { f.charge()?; }
            let r7: Vec3 = r8 - r9;
            if ALL {
                f.set(Reg(7), Value::Vec3(r7));
            }
            // node 8: QuatRotate
            if ALL { f.charge()?; }
            let r6: Vec3 = Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }.rotate(r7);
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            // node 24: variable "v0"
            if ALL { f.charge()?; }
            let r19: Quat = f.var_as(0, rt::quat_of).map_err(|e| rt::at_node(24, e))?;
            if ALL {
                f.set(Reg(19), Value::Quat(r19));
            }
            // node 25: get "p.vec3"
            if ALL { f.charge()?; }
            let r20: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(25, e))?);
            if ALL {
                f.set(Reg(20), Value::Vec3(r20));
            }
            if !ALL { f.charge_n(2)?; }
            // node 23: Make Transform
            if ALL { f.charge()?; }
            let r18: Transform = Transform { translation: r6, rotation: r19, scale: r20 };
            if ALL {
                f.set(Reg(18), Value::Transform(r18));
            }
            // node 27: get "p.vec2"
            if ALL { f.charge()?; }
            let r22: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(22), Value::Vec2(r22));
            }
            if !ALL { f.charge_n(2)?; }
            // node 26: Vec2Add
            if ALL { f.charge()?; }
            let r21: Vec2 = r22 + r22;
            if ALL {
                f.set(Reg(21), Value::Vec2(r21));
            }
            // node 29: get "p.vec4"
            if ALL { f.charge()?; }
            let r24: Vec4 = rt::vec4_of(&f.host_value(6, PinType::Vec4).map_err(|e| rt::at_node(29, e))?);
            if ALL {
                f.set(Reg(24), Value::Vec4(r24));
            }
            if !ALL { f.charge_n(3)?; }
            // node 30: variable "v1"
            if ALL { f.charge()?; }
            let r25: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(30, e))?;
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 28: Vec4Scale
            if ALL { f.charge()?; }
            let r23: Vec4 = r24 * r25 as f32;
            if ALL {
                f.set(Reg(23), Value::Vec4(r23));
            }
            // node 22: call "probe::place", directly
            if ALL { f.charge()?; }
            let a0 = r18;
            let a1 = r21;
            let a2 = r23;
            let f2_f = f.float(Reg(2));
            let a3 = f2_f;
            f.direct_call();
            let r17: Transform = crate::probe::api::place(a0, a1, a2, a3);
            if ALL {
                f.set(Reg(17), Value::Transform(r17));
            }
            if !ALL { f.charge_n(2)?; }
            // node 21: TransformPoint
            if ALL { f.charge()?; }
            let r16: Vec3 = r17.transform_point(r8);
            if ALL {
                f.set(Reg(16), Value::Vec3(r16));
            }
            // node 20: set "p.vec3"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec3(r16)).map_err(|e| rt::at_node(20, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 31.
            // node 34: variable "v1"
            if ALL { f.charge()?; }
            let r28: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(34, e))?;
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            // node 35: get "p.float"
            if ALL { f.charge()?; }
            let r29: f64 = rt::float_of(&f.host_value(8, PinType::Float).map_err(|e| rt::at_node(35, e))?);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            if !ALL { f.charge_n(2)?; }
            // node 33: Eq
            if ALL { f.charge()?; }
            let r27: bool = r28 == r29;
            if ALL {
                f.set(Reg(27), Value::Bool(r27));
            }
            // node 36: get "p.bool"
            if ALL { f.charge()?; }
            let r30: bool = rt::bool_of(&f.host_value(7, PinType::Bool).map_err(|e| rt::at_node(36, e))?);
            if ALL {
                f.set(Reg(30), Value::Bool(r30));
            }
            if !ALL { f.charge_n(2)?; }
            // node 32: BoolOr
            if ALL { f.charge()?; }
            let r26: bool = r27 || r30;
            if ALL {
                f.set(Reg(26), Value::Bool(r26));
            }
            // node 31: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(7, Value::Bool(r26)).map_err(|e| rt::at_node(31, e))?;
            f.end_block(BlockId(5));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
