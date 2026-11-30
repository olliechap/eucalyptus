//! Graph `rand_075` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6b2f2a1a2ea1f9af`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_075`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_075", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6b2f2a1a2ea1f9af;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(2147483648),
            Value::Vec2(Vec2::ZERO),
            Value::Int(13),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v1", PinType::Float, Value::Float(1.0))
        .variable("v2", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v3", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .host_items(&["probe::bump", "fx.fail", "p.vec2", "probe::id", "p.int", "p.bool", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(3)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(12)
        .block(15)
        .block(24)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(5)?; }
            // Block 0, from node 7.
            // node 11: time
            if ALL { f.charge()?; }
            let r8: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            let r9: i64 = f.tick();
            if ALL {
                f.set(Reg(9), Value::Int(r9));
            }
            // node 10: IntMax
            if ALL { f.charge()?; }
            let r7: i64 = i64::max(r9, r9);
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 9: IntMin
            if ALL { f.charge()?; }
            let f1_i = f.int(Reg(1));
            let r6: i64 = i64::min(f1_i, r7);
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            // node 8: IntMax
            if ALL { f.charge()?; }
            let r5: i64 = i64::max(f1_i, r6);
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 7: call "probe::bump", directly
            if ALL { f.charge()?; }
            let a0 = r5;
            let a1 = r9;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
            let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(4), Value::Int(r4));
            }
            if !ALL { f.charge_over(8, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 12.
            // node 11: time
            if ALL { f.charge()?; }
            let r8: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            let r9: i64 = f.tick();
            if ALL {
                f.set(Reg(9), Value::Int(r9));
            }
            // node 10: IntMax
            if ALL { f.charge()?; }
            let r7: i64 = i64::max(r9, r9);
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 9: IntMin
            if ALL { f.charge()?; }
            let r6: i64 = i64::min(f1_i, r7);
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            // node 8: IntMax
            if ALL { f.charge()?; }
            let r5: i64 = i64::max(f1_i, r6);
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 14: IntAdd
            if ALL { f.charge()?; }
            let r12: i64 = i64::wrapping_add(2147483648, r5);
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 13: IntMin
            if ALL { f.charge()?; }
            let r11: i64 = i64::min(r12, f1_i);
            if ALL {
                f.set(Reg(11), Value::Int(r11));
            }
            // node 12: call "fx.fail"
            if ALL { f.charge()?; }
            let r10: i64 = rt::int_of(&f.host_call_value(1, &[Value::Int(r11)], PinType::Int).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 15.
            // node 19: get "p.vec2"
            if ALL { f.charge()?; }
            let r17: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(17), Value::Vec2(r17));
            }
            if !ALL { f.charge_n(3)?; }
            // node 18: Vec2Sub
            if ALL { f.charge()?; }
            let r16: Vec2 = r17 - Vec2::ZERO;
            if ALL {
                f.set(Reg(16), Value::Vec2(r16));
            }
            // node 17: Break Vec2
            if ALL { f.charge()?; }
            let r14: f64 = f64::from(r16.x);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = f64::from(r16.y);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            // node 22: get "p.int"
            if ALL { f.charge()?; }
            let r20: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(22, e))?);
            if ALL {
                f.set(Reg(20), Value::Int(r20));
            }
            // node 23: get "p.bool"
            f.charge()?;
            let r21: bool = rt::bool_of(&f.host_value(5, PinType::Bool).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(21), Value::Bool(r21));
            }
            // node 21: call "probe::id", directly
            f.charge()?;
            let a0 = r20;
            let a1 = r21;
            f.direct_call();
            let r19: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            if !ALL { f.charge_end(4, BlockId(2))?; }
            // node 20: IntMax
            if ALL { f.charge()?; }
            let r18: i64 = i64::max(13, r19);
            if ALL {
                f.set(Reg(18), Value::Int(r18));
            }
            // node 16: Int to Float
            if ALL { f.charge()?; }
            let r40: f64 = rt::widen(r18);
            if ALL {
                f.set(Reg(40), Value::Float(r40));
            }
            // node 16: Eq
            if ALL { f.charge()?; }
            let r13: bool = r14 == r40;
            if ALL {
                f.set(Reg(13), Value::Bool(r13));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            if r13 { return Ok(None) } else { return Ok(None) }
        }
        3 => {
            if !ALL { f.charge_n(6)?; }
            // Block 3, from node 24.
            // node 28: variable "v2"
            if ALL { f.charge()?; }
            let r26: Quat = f.var_as(2, rt::quat_of).map_err(|e| rt::at_node(28, e))?;
            if ALL {
                f.set(Reg(26), Value::Quat(r26));
            }
            // node 27: QuatMul
            if ALL { f.charge()?; }
            let r25: Quat = r26 * r26;
            if ALL {
                f.set(Reg(25), Value::Quat(r25));
            }
            // node 30: variable "v3"
            if ALL { f.charge()?; }
            let r30: Transform = f.var_as(3, rt::transform_of).map_err(|e| rt::at_node(30, e))?;
            if ALL {
                f.set(Reg(30), Value::Transform(r30));
            }
            // node 29: Break Transform
            if ALL { f.charge()?; }
            let r27: Vec3 = r30.translation;
            if ALL {
                f.set(Reg(27), Value::Vec3(r27));
            }
            let r28: Quat = r30.rotation;
            if ALL {
                f.set(Reg(28), Value::Quat(r28));
            }
            let r29: Vec3 = r30.scale;
            if ALL {
                f.set(Reg(29), Value::Vec3(r29));
            }
            // node 32: time
            if ALL { f.charge()?; }
            let r32: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(32), Value::Float(r32));
            }
            let r33: i64 = f.tick();
            if ALL {
                f.set(Reg(33), Value::Int(r33));
            }
            // node 33: get "p.int"
            if ALL { f.charge()?; }
            let r34: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(33, e))?);
            if ALL {
                f.set(Reg(34), Value::Int(r34));
            }
            if !ALL { f.charge_n(5)?; }
            // node 31: IntMul
            if ALL { f.charge()?; }
            let r31: i64 = i64::wrapping_mul(r33, r34);
            if ALL {
                f.set(Reg(31), Value::Int(r31));
            }
            // node 26: Int to Float
            if ALL { f.charge()?; }
            let r41: f64 = rt::widen(r31);
            if ALL {
                f.set(Reg(41), Value::Float(r41));
            }
            // node 26: QuatSlerp
            if ALL { f.charge()?; }
            let r24: Quat = r25.slerp(r28, r41 as f32);
            if ALL {
                f.set(Reg(24), Value::Quat(r24));
            }
            // node 34: variable "v2"
            if ALL { f.charge()?; }
            let r35: Quat = f.var_as(2, rt::quat_of).map_err(|e| rt::at_node(34, e))?;
            if ALL {
                f.set(Reg(35), Value::Quat(r35));
            }
            // node 35: get "p.float"
            if ALL { f.charge()?; }
            let r36: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(35, e))?);
            if ALL {
                f.set(Reg(36), Value::Float(r36));
            }
            if !ALL { f.charge_n(2)?; }
            // node 25: QuatSlerp
            if ALL { f.charge()?; }
            let r23: Quat = r24.slerp(r35, r36 as f32);
            if ALL {
                f.set(Reg(23), Value::Quat(r23));
            }
            // node 24: set variable "v2"
            if ALL { f.charge()?; }
            f.store_var(2, Value::Quat(r23)).map_err(|e| rt::at_node(24, e))?;
            if !ALL { f.charge_end(2, BlockId(3))?; }
            // node 24: Copy
            if ALL { f.charge()?; }
            let r22: Quat = r23;
            if ALL {
                f.set(Reg(22), Value::Quat(r22));
            }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
