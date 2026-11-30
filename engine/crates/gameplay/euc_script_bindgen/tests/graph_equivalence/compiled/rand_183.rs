//! Graph `rand_183` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x05c7fbc0aeca9904`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_183`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_183", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x05c7fbc0aeca9904;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::new(0.125, 1.0)),
            Value::Int(0),
            Value::Int(2147483648),
            Value::Int(2147483648),
            Value::Float(2.25),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform { translation: Vec3::new(0.5, 0.125, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, -1.0, 1.0) }),
            Value::Int(0),
            Value::Float(2.25),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(2.0, 0.125, 0.5), rotation: Quat::IDENTITY, scale: Vec3::new(0.5, 1.0, -1.0) }))
        .variable("v1", PinType::Float, Value::Float(0.0))
        .variable("v2", PinType::Int, Value::Int(13))
        .variable("v3", PinType::Entity, Value::Entity(None))
        .host_items(&["p.quat", "p.vec3", "p.vec2", "p.bool", "probe::pick", "p.entity", "p.int", "fx.mix", "p.vec4", "p.transform"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(3)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e2".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(9)
        .block(10)
        .block(17)
        .block(22)
        .block(33)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 4.
            // node 8: get "p.vec3"
            f.charge()?;
            let r4: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(4), Value::Vec3(r4));
            }
            if !ALL { f.charge_n(4)?; }
            // node 7: Vec3Sub
            if ALL { f.charge()?; }
            let r3: Vec3 = r4 - r4;
            if ALL {
                f.set(Reg(3), Value::Vec3(r3));
            }
            // node 6: QuatFromEuler
            if ALL { f.charge()?; }
            let r2: Quat = rt::quat_from_euler(r3);
            if ALL {
                f.set(Reg(2), Value::Quat(r2));
            }
            // node 5: QuatInverse
            if ALL { f.charge()?; }
            let r1: Quat = r2.inverse();
            if ALL {
                f.set(Reg(1), Value::Quat(r1));
            }
            // node 4: set "p.quat"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Quat(r1)).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 9.
            // node 9: set "p.vec2"
            if ALL { f.charge()?; }
            f.host_set(2, Value::Vec2(Vec2::new(0.125, 1.0))).map_err(|e| rt::at_node(9, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 10.
            // node 14: variable "v3"
            if ALL { f.charge()?; }
            let r8: Option<Entity> = f.var_as(3, rt::entity_of).map_err(|e| rt::at_node(14, e))?;
            if ALL {
                f.set(Reg(8), Value::Entity(r8));
            }
            // node 15: get "p.entity"
            if ALL { f.charge()?; }
            let r9: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(9), Value::Entity(r9));
            }
            // node 13: call "probe::pick", directly
            f.charge()?;
            let a0 = r8;
            let a1 = r9;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
            let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(7), Value::Entity(r7));
            }
            if !ALL { f.charge_n(2)?; }
            // node 16: variable "v3"
            if ALL { f.charge()?; }
            let r10: Option<Entity> = f.var_as(3, rt::entity_of).map_err(|e| rt::at_node(16, e))?;
            if ALL {
                f.set(Reg(10), Value::Entity(r10));
            }
            // node 12: call "probe::pick", directly
            if ALL { f.charge()?; }
            let a0 = r7;
            let a1 = r10;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
            let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(6), Value::Entity(r6));
            }
            if !ALL { f.charge_n(2)?; }
            // node 11: EntityValid
            if ALL { f.charge()?; }
            let r5: bool = matches!(Value::Entity(r6), Value::Entity(Some(_)));
            if ALL {
                f.set(Reg(5), Value::Bool(r5));
            }
            // node 10: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(3, Value::Bool(r5)).map_err(|e| rt::at_node(10, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            if !ALL { f.charge_n(5)?; }
            // Block 3, from node 17.
            // node 21: variable "v1"
            if ALL { f.charge()?; }
            let r14: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(21, e))?;
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 20: FloatRound
            if ALL { f.charge()?; }
            let r13: i64 = rt::round_to_int(r14);
            if ALL {
                f.set(Reg(13), Value::Int(r13));
            }
            // node 19: IntAdd
            if ALL { f.charge()?; }
            let r12: i64 = i64::wrapping_add(r13, r13);
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 18: IntSub
            if ALL { f.charge()?; }
            let r11: i64 = i64::wrapping_sub(r12, 0);
            if ALL {
                f.set(Reg(11), Value::Int(r11));
            }
            // node 17: set "p.int"
            if ALL { f.charge()?; }
            f.host_set(6, Value::Int(r11)).map_err(|e| rt::at_node(17, e))?;
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        4 => {
            if !ALL { f.charge_n(4)?; }
            // Block 4, from node 22.
            // node 24: IntMul
            if ALL { f.charge()?; }
            let r17: i64 = i64::wrapping_mul(2147483648, 2147483648);
            if ALL {
                f.set(Reg(17), Value::Int(r17));
            }
            // node 25: time
            if ALL { f.charge()?; }
            let r18: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            let r19: i64 = f.tick();
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 23: IntMax
            if ALL { f.charge()?; }
            let r16: i64 = i64::max(r17, r19);
            if ALL {
                f.set(Reg(16), Value::Int(r16));
            }
            // node 27: get "p.vec4"
            if ALL { f.charge()?; }
            let r21: Vec4 = rt::vec4_of(&f.host_value(8, PinType::Vec4).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(21), Value::Vec4(r21));
            }
            if !ALL { f.charge_n(3)?; }
            // node 29: Break Vec4
            if ALL { f.charge()?; }
            let r23: f64 = f64::from(r21.x);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: f64 = f64::from(r21.y);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r21.z);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            let r26: f64 = f64::from(r21.w);
            if ALL {
                f.set(Reg(26), Value::Float(r26));
            }
            // node 30: variable "v1"
            if ALL { f.charge()?; }
            let r27: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(30, e))?;
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            // node 32: get "p.vec3"
            if ALL { f.charge()?; }
            let r29: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(32, e))?);
            if ALL {
                f.set(Reg(29), Value::Vec3(r29));
            }
            if !ALL { f.charge_n(4)?; }
            // node 31: Vec3Dot
            if ALL { f.charge()?; }
            let r28: f64 = f64::from(r29.dot(Vec3::ZERO));
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            // node 28: Make Vec4
            if ALL { f.charge()?; }
            let r22: Vec4 = Vec4::new(r23 as f32, 2.25, r27 as f32, r28 as f32);
            if ALL {
                f.set(Reg(22), Value::Vec4(r22));
            }
            // node 26: Vec4Dot
            if ALL { f.charge()?; }
            let r20: f64 = f64::from(r21.dot(r22));
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            // node 22: call "fx.mix"
            if ALL { f.charge()?; }
            let r15: f64 = rt::float_of(&f.host_call_value(7, &[Value::Int(r16), Value::Float(r20)], PinType::Float).map_err(|e| rt::at_node(22, e))?);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 33.
            // node 33: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(9, Value::Transform(Transform { translation: Vec3::new(0.5, 0.125, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, -1.0, 1.0) })).map_err(|e| rt::at_node(33, e))?;
            if !ALL { f.charge_over(10, &[(0, BlockId(5))])?; }
            f.end_block(BlockId(5));
            if ALL { f.charge()?; }
            // Block 6, from node 34.
            // node 21: variable "v1"
            if ALL { f.charge()?; }
            let r14: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(21, e))?;
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 20: FloatRound
            if ALL { f.charge()?; }
            let r13: i64 = rt::round_to_int(r14);
            if ALL {
                f.set(Reg(13), Value::Int(r13));
            }
            // node 19: IntAdd
            if ALL { f.charge()?; }
            let r12: i64 = i64::wrapping_add(r13, r13);
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 18: IntSub
            if ALL { f.charge()?; }
            let r11: i64 = i64::wrapping_sub(r12, 0);
            if ALL {
                f.set(Reg(11), Value::Int(r11));
            }
            // node 37: variable "v2"
            if ALL { f.charge()?; }
            let r33: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(37, e))?;
            if ALL {
                f.set(Reg(33), Value::Int(r33));
            }
            // node 38: time
            if ALL { f.charge()?; }
            let r34: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(34), Value::Float(r34));
            }
            let r35: i64 = f.tick();
            if ALL {
                f.set(Reg(35), Value::Int(r35));
            }
            // node 36: IntMin
            if ALL { f.charge()?; }
            let r32: i64 = i64::min(r33, r35);
            if ALL {
                f.set(Reg(32), Value::Int(r32));
            }
            // node 35: IntMul
            if ALL { f.charge()?; }
            let r31: i64 = i64::wrapping_mul(r11, r32);
            if ALL {
                f.set(Reg(31), Value::Int(r31));
            }
            // node 27: get "p.vec4"
            if ALL { f.charge()?; }
            let r21: Vec4 = rt::vec4_of(&f.host_value(8, PinType::Vec4).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(21), Value::Vec4(r21));
            }
            if !ALL { f.charge_n(3)?; }
            // node 29: Break Vec4
            if ALL { f.charge()?; }
            let r23: f64 = f64::from(r21.x);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: f64 = f64::from(r21.y);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r21.z);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            let r26: f64 = f64::from(r21.w);
            if ALL {
                f.set(Reg(26), Value::Float(r26));
            }
            // node 30: variable "v1"
            if ALL { f.charge()?; }
            let r27: f64 = f.var_as(1, rt::float_of).map_err(|e| rt::at_node(30, e))?;
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            // node 32: get "p.vec3"
            if ALL { f.charge()?; }
            let r29: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(32, e))?);
            if ALL {
                f.set(Reg(29), Value::Vec3(r29));
            }
            if !ALL { f.charge_n(4)?; }
            // node 31: Vec3Dot
            if ALL { f.charge()?; }
            let r28: f64 = f64::from(r29.dot(Vec3::ZERO));
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            // node 28: Make Vec4
            if ALL { f.charge()?; }
            let r22: Vec4 = Vec4::new(r23 as f32, 2.25, r27 as f32, r28 as f32);
            if ALL {
                f.set(Reg(22), Value::Vec4(r22));
            }
            // node 26: Vec4Dot
            if ALL { f.charge()?; }
            let r20: f64 = f64::from(r21.dot(r22));
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            // node 34: call "fx.mix"
            if ALL { f.charge()?; }
            let r30: f64 = rt::float_of(&f.host_call_value(7, &[Value::Int(r31), Value::Float(r20)], PinType::Float).map_err(|e| rt::at_node(34, e))?);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            f.end_block(BlockId(6));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
