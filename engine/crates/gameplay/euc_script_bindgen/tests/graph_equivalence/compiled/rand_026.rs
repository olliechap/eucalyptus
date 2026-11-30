//! Graph `rand_026` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xac9a45e94d8239ab`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_026`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_026", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xac9a45e94d8239ab;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(1e-7),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(0.125, 10.0, -3.25)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.5, 0.5)))
        .host_items(&["p.quat", "p.float", "p.transform", "fx.mix", "p.vec3"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(22)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 5: emit "e1"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(5, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 10: variable "v0"
            if ALL { f.charge()?; }
            let r6: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(10, e))?;
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            // node 11: time
            if ALL { f.charge()?; }
            let r7: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: i64 = f.tick();
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            // node 9: QuatFromAxisAngle
            if ALL { f.charge()?; }
            let r5: Quat = rt::quat_from_axis_angle(r6, r7 as f32);
            if ALL {
                f.set(Reg(5), Value::Quat(r5));
            }
            // node 13: get "p.float"
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            if !ALL { f.charge_n(3)?; }
            // node 12: FloatMul
            if ALL { f.charge()?; }
            let r9: f64 = rt::float_mul(r10, 1e-7);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 8: QuatSlerp
            if ALL { f.charge()?; }
            let r4: Quat = r5.slerp(r5, r9 as f32);
            if ALL {
                f.set(Reg(4), Value::Quat(r4));
            }
            // node 16: get "p.transform"
            if ALL { f.charge()?; }
            let r15: Transform = rt::transform_of(&f.host_value(2, PinType::Transform).map_err(|e| rt::at_node(16, e))?);
            if ALL {
                f.set(Reg(15), Value::Transform(r15));
            }
            if !ALL { f.charge_n(5)?; }
            // node 15: Break Transform
            if ALL { f.charge()?; }
            let r12: Vec3 = r15.translation;
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            let r13: Quat = r15.rotation;
            if ALL {
                f.set(Reg(13), Value::Quat(r13));
            }
            let r14: Vec3 = r15.scale;
            if ALL {
                f.set(Reg(14), Value::Vec3(r14));
            }
            // node 14: QuatFromEuler
            if ALL { f.charge()?; }
            let r11: Quat = rt::quat_from_euler(r12);
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            // node 19: time
            if ALL { f.charge()?; }
            let r18: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            let r19: i64 = f.tick();
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 18: FloatAbs
            if ALL { f.charge()?; }
            let r17: f64 = f64::abs(r18);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 21: get "p.quat"
            if ALL { f.charge()?; }
            let r24: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(24), Value::Quat(r24));
            }
            if !ALL { f.charge_n(4)?; }
            // node 20: Break Quat
            if ALL { f.charge()?; }
            let r20: f64 = f64::from(r24.x);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(r24.y);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(r24.z);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(r24.w);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            // node 17: FloatClamp
            if ALL { f.charge()?; }
            let r16: f64 = rt::float_clamp(0.0, r17, r23);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 7: QuatSlerp
            if ALL { f.charge()?; }
            let r3: Quat = r4.slerp(r11, r16 as f32);
            if ALL {
                f.set(Reg(3), Value::Quat(r3));
            }
            // node 6: set "p.quat"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(6, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 22.
            // node 19: time
            if ALL { f.charge()?; }
            let r18: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            let r19: i64 = f.tick();
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 23: Int to Float
            if ALL { f.charge()?; }
            let r38: f64 = rt::widen(r19);
            if ALL {
                f.set(Reg(38), Value::Float(r38));
            }
            // node 23: FloatRound
            if ALL { f.charge()?; }
            let r26: i64 = rt::round_to_int(r38);
            if ALL {
                f.set(Reg(26), Value::Int(r26));
            }
            // node 27: variable "v2"
            if ALL { f.charge()?; }
            let r32: Vec3 = f.var_as(2, rt::vec3_of).map_err(|e| rt::at_node(27, e))?;
            if ALL {
                f.set(Reg(32), Value::Vec3(r32));
            }
            // node 28: get "p.quat"
            if ALL { f.charge()?; }
            let r33: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(28, e))?);
            if ALL {
                f.set(Reg(33), Value::Quat(r33));
            }
            if !ALL { f.charge_n(3)?; }
            // node 29: variable "v0"
            if ALL { f.charge()?; }
            let r34: Vec3 = f.var_as(0, rt::vec3_of).map_err(|e| rt::at_node(29, e))?;
            if ALL {
                f.set(Reg(34), Value::Vec3(r34));
            }
            // node 26: Make Transform
            if ALL { f.charge()?; }
            let r31: Transform = Transform { translation: r32, rotation: r33, scale: r34 };
            if ALL {
                f.set(Reg(31), Value::Transform(r31));
            }
            // node 30: get "p.vec3"
            if ALL { f.charge()?; }
            let r35: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(30, e))?);
            if ALL {
                f.set(Reg(35), Value::Vec3(r35));
            }
            if !ALL { f.charge_n(3)?; }
            // node 25: TransformPoint
            if ALL { f.charge()?; }
            let r30: Vec3 = r31.transform_point(r35);
            if ALL {
                f.set(Reg(30), Value::Vec3(r30));
            }
            // node 24: BreakVec3
            if ALL { f.charge()?; }
            let r27: f64 = f64::from(r30.x);
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            let r28: f64 = f64::from(r30.y);
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            let r29: f64 = f64::from(r30.z);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            // node 22: call "fx.mix"
            if ALL { f.charge()?; }
            let r25: f64 = rt::float_of(&f.host_call_value(3, &[Value::Int(r26), Value::Float(r28)], PinType::Float).map_err(|e| rt::at_node(22, e))?);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
