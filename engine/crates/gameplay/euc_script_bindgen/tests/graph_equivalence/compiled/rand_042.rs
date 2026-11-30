//! Graph `rand_042` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x60e44e16ef5593fd`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_042`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_042", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x60e44e16ef5593fd;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(i64::MIN),
            Value::Float(0.0),
            Value::Int(i64::MIN),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(1.0, 1.0, -3.25, 0.0)))
        .variable("v2", PinType::Int, Value::Int(0))
        .host_items(&["p.transform", "p.int", "p.float", "p.vec3", "p.vec4", "probe::ratio", "fx.wrong", "p.entity"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(3)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(22)
        .block(32)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 8: get "p.int"
            f.charge()?;
            let r3: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(3), Value::Int(r3));
            }
            if !ALL { f.charge_n(3)?; }
            // node 7: Int to Float
            if ALL { f.charge()?; }
            let r39: f64 = rt::widen(r3);
            if ALL {
                f.set(Reg(39), Value::Float(r39));
            }
            // node 10: time
            if ALL { f.charge()?; }
            let r5: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            let r6: i64 = f.tick();
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            // node 11: get "p.float"
            if ALL { f.charge()?; }
            let r7: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            if !ALL { f.charge_n(7)?; }
            // node 9: FloatMin
            if ALL { f.charge()?; }
            let r4: f64 = rt::float_min(r5, r7);
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 13: time
            if ALL { f.charge()?; }
            let r9: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: i64 = f.tick();
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            // node 14: time
            if ALL { f.charge()?; }
            let r11: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            let r12: i64 = f.tick();
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 12: IntMax
            if ALL { f.charge()?; }
            let r8: i64 = i64::max(r10, r12);
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            // node 7: Int to Float
            if ALL { f.charge()?; }
            let r40: f64 = rt::widen(r8);
            if ALL {
                f.set(Reg(40), Value::Float(r40));
            }
            // node 7: MakeVec3
            if ALL { f.charge()?; }
            let r2: Vec3 = Vec3::new(r39 as f32, r4 as f32, r40 as f32);
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            // node 17: get "p.transform"
            if ALL { f.charge()?; }
            let r15: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(15), Value::Transform(r15));
            }
            if !ALL { f.charge_n(3)?; }
            // node 16: TransformPoint
            if ALL { f.charge()?; }
            let r14: Vec3 = r15.transform_point(Vec3::ZERO);
            if ALL {
                f.set(Reg(14), Value::Vec3(r14));
            }
            // node 15: QuatFromEuler
            if ALL { f.charge()?; }
            let r13: Quat = rt::quat_from_euler(r14);
            if ALL {
                f.set(Reg(13), Value::Quat(r13));
            }
            // node 20: get "p.transform"
            if ALL { f.charge()?; }
            let r18: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(20, e))?);
            if ALL {
                f.set(Reg(18), Value::Transform(r18));
            }
            // node 21: get "p.vec3"
            f.charge()?;
            let r19: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(19), Value::Vec3(r19));
            }
            if !ALL { f.charge_n(4)?; }
            // node 19: TransformPoint
            if ALL { f.charge()?; }
            let r17: Vec3 = r18.transform_point(r19);
            if ALL {
                f.set(Reg(17), Value::Vec3(r17));
            }
            // node 18: QuatRotate
            if ALL { f.charge()?; }
            let r16: Vec3 = r13.rotate(r17);
            if ALL {
                f.set(Reg(16), Value::Vec3(r16));
            }
            // node 6: Make Transform
            if ALL { f.charge()?; }
            let r1: Transform = Transform { translation: r2, rotation: r13, scale: r16 };
            if ALL {
                f.set(Reg(1), Value::Transform(r1));
            }
            // node 5: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Transform(r1)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 22.
            // node 26: get "p.transform"
            if ALL { f.charge()?; }
            let r25: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(26, e))?);
            if ALL {
                f.set(Reg(25), Value::Transform(r25));
            }
            // node 27: get "p.vec3"
            f.charge()?;
            let r26: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(26), Value::Vec3(r26));
            }
            if !ALL { f.charge_n(6)?; }
            // node 25: TransformPoint
            if ALL { f.charge()?; }
            let r24: Vec3 = r25.transform_point(r26);
            if ALL {
                f.set(Reg(24), Value::Vec3(r24));
            }
            // node 24: BreakVec3
            if ALL { f.charge()?; }
            let r21: f64 = f64::from(r24.x);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(r24.y);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(r24.z);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            // node 30: time
            if ALL { f.charge()?; }
            let r29: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            let r30: i64 = f.tick();
            if ALL {
                f.set(Reg(30), Value::Int(r30));
            }
            // node 31: time
            if ALL { f.charge()?; }
            let r31: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(31), Value::Float(r31));
            }
            let r32: i64 = f.tick();
            if ALL {
                f.set(Reg(32), Value::Int(r32));
            }
            // node 29: IntDiv
            if ALL { f.charge()?; }
            let r28: i64 = rt::int_div(r30, r32);
            if ALL {
                f.set(Reg(28), Value::Int(r28));
            }
            // node 28: call "probe::ratio", directly
            if ALL { f.charge()?; }
            let a0 = i64::MIN;
            let a1 = r28;
            f.direct_call();
            let r27: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(28, rt::failed("probe::ratio", e)))?;
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            if !ALL { f.charge_n(2)?; }
            // node 23: Make Vec4
            if ALL { f.charge()?; }
            let r20: Vec4 = Vec4::new(r21 as f32, r23 as f32, 0.0, r27 as f32);
            if ALL {
                f.set(Reg(20), Value::Vec4(r20));
            }
            // node 22: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(4, Value::Vec4(r20)).map_err(|e| rt::at_node(22, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 32.
            // node 26: get "p.transform"
            if ALL { f.charge()?; }
            let r25: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(26, e))?);
            if ALL {
                f.set(Reg(25), Value::Transform(r25));
            }
            // node 27: get "p.vec3"
            f.charge()?;
            let r26: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(26), Value::Vec3(r26));
            }
            if !ALL { f.charge_n(6)?; }
            // node 25: TransformPoint
            if ALL { f.charge()?; }
            let r24: Vec3 = r25.transform_point(r26);
            if ALL {
                f.set(Reg(24), Value::Vec3(r24));
            }
            // node 24: BreakVec3
            if ALL { f.charge()?; }
            let r21: f64 = f64::from(r24.x);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(r24.y);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(r24.z);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            // node 30: time
            if ALL { f.charge()?; }
            let r29: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            let r30: i64 = f.tick();
            if ALL {
                f.set(Reg(30), Value::Int(r30));
            }
            // node 31: time
            if ALL { f.charge()?; }
            let r31: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(31), Value::Float(r31));
            }
            let r32: i64 = f.tick();
            if ALL {
                f.set(Reg(32), Value::Int(r32));
            }
            // node 29: IntDiv
            if ALL { f.charge()?; }
            let r28: i64 = rt::int_div(r30, r32);
            if ALL {
                f.set(Reg(28), Value::Int(r28));
            }
            // node 28: call "probe::ratio", directly
            if ALL { f.charge()?; }
            let a0 = i64::MIN;
            let a1 = r28;
            f.direct_call();
            let r27: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(28, rt::failed("probe::ratio", e)))?;
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            if !ALL { f.charge_n(3)?; }
            // node 23: Make Vec4
            if ALL { f.charge()?; }
            let r20: Vec4 = Vec4::new(r21 as f32, r23 as f32, 0.0, r27 as f32);
            if ALL {
                f.set(Reg(20), Value::Vec4(r20));
            }
            // node 33: Break Vec4
            if ALL { f.charge()?; }
            let r34: f64 = f64::from(r20.x);
            if ALL {
                f.set(Reg(34), Value::Float(r34));
            }
            let r35: f64 = f64::from(r20.y);
            if ALL {
                f.set(Reg(35), Value::Float(r35));
            }
            let r36: f64 = f64::from(r20.z);
            if ALL {
                f.set(Reg(36), Value::Float(r36));
            }
            let r37: f64 = f64::from(r20.w);
            if ALL {
                f.set(Reg(37), Value::Float(r37));
            }
            // node 32: call "fx.wrong"
            if ALL { f.charge()?; }
            let r33: f64 = rt::float_of(&f.host_call_value(6, &[Value::Float(r34)], PinType::Float).map_err(|e| rt::at_node(32, e))?);
            if ALL {
                f.set(Reg(33), Value::Float(r33));
            }
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 34.
            // node 35: get "p.entity"
            f.charge()?;
            let r38: Option<Entity> = rt::entity_of(&f.host_value(7, PinType::Entity).map_err(|e| rt::at_node(35, e))?);
            if ALL {
                f.set(Reg(38), Value::Entity(r38));
            }
            // node 34: set "p.entity"
            f.charge()?;
            f.host_set(7, Value::Entity(r38)).map_err(|e| rt::at_node(34, e))?;
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
