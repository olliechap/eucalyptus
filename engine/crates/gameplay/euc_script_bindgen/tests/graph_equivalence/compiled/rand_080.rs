//! Graph `rand_080` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcc874b187a915543`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_080`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_080", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcc874b187a915543;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(5000000000),
            Value::Float(1234.5678),
            Value::Float(0.0),
            Value::Float(0.5),
            Value::Vec2(Vec2::new(0.5, 0.0)),
            Value::Float(0.5),
            Value::Vec2(Vec2::new(0.5, 0.0)),
            Value::Vec2(Vec2::ZERO),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 0.125, 0.5, -1.0)))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v2", PinType::Int, Value::Int(5))
        .variable("v3", PinType::Float, Value::Float(2.25))
        .host_items(&["fx.wrong", "probe::scaled", "p.vec2", "p.bool", "p.vec3", "p.quat", "fx.count", "probe::tag", "p.entity", "p.vec4", "probe::poke"])
        .events(&["e1", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(7)), &[])
        .block(4)
        .block(5)
        .block(8)
        .block(15)
        .block(24)
        .block(25)
        .block(27)
        .block(28)
        .block(29)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 4.
            // node 4: emit "e1"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(4, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 5.
            // node 7: time
            if ALL { f.charge()?; }
            let r3: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            let r4: i64 = f.tick();
            if ALL {
                f.set(Reg(4), Value::Int(r4));
            }
            // node 6: IntMax
            if ALL { f.charge()?; }
            let r2: i64 = i64::max(r4, r4);
            if ALL {
                f.set(Reg(2), Value::Int(r2));
            }
            // node 5: set variable "v2"
            if ALL { f.charge()?; }
            f.store_var(2, Value::Int(r2)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(1))])?; }
            // node 5: Copy
            if ALL { f.charge()?; }
            let r1: i64 = r2;
            if ALL {
                f.set(Reg(1), Value::Int(r1));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 8.
            // node 11: call "probe::scaled", directly
            if ALL { f.charge()?; }
            let a0 = 5000000000;
            let a1 = 1234.5678;
            let cx = f.direct_call();
            let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::scaled", "n", e)))?;
            let a1 = a1 as f32;
            let r8: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 13: get "p.vec2"
            f.charge()?;
            let r11: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(11), Value::Vec2(r11));
            }
            if !ALL { f.charge_n(5)?; }
            // node 12: Break Vec2
            if ALL { f.charge()?; }
            let r9: f64 = f64::from(r11.x);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: f64 = f64::from(r11.y);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 10: Make Vec4
            if ALL { f.charge()?; }
            let r7: Vec4 = Vec4::new(r8 as f32, r10 as f32, 0.0, r9 as f32);
            if ALL {
                f.set(Reg(7), Value::Vec4(r7));
            }
            // node 14: variable "v0"
            if ALL { f.charge()?; }
            let r12: Vec4 = f.var_as(0, rt::vec4_of).map_err(|e| rt::at_node(14, e))?;
            if ALL {
                f.set(Reg(12), Value::Vec4(r12));
            }
            // node 9: Vec4Dot
            if ALL { f.charge()?; }
            let r6: f64 = f64::from(r7.dot(r12));
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            // node 8: call "fx.wrong"
            if ALL { f.charge()?; }
            let r5: f64 = rt::float_of(&f.host_call_value(0, &[Value::Float(r6)], PinType::Float).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 15.
            // node 19: get "p.vec3"
            f.charge()?;
            let r18: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(18), Value::Vec3(r18));
            }
            if !ALL { f.charge_n(4)?; }
            // node 18: BreakVec3
            if ALL { f.charge()?; }
            let r15: f64 = f64::from(r18.x);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(r18.y);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = f64::from(r18.z);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 17: FloatSub
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_sub(0.5, r17);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 21: Break Vec2
            if ALL { f.charge()?; }
            let r20: f64 = f64::from(Vec2::new(0.5, 0.0).x);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(Vec2::new(0.5, 0.0).y);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            // node 23: get "p.quat"
            if ALL { f.charge()?; }
            let r26: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(26), Value::Quat(r26));
            }
            if !ALL { f.charge_n(4)?; }
            // node 22: Break Quat
            if ALL { f.charge()?; }
            let r22: f64 = f64::from(r26.x);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(r26.y);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: f64 = f64::from(r26.z);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r26.w);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 20: FloatSub
            if ALL { f.charge()?; }
            let r19: f64 = rt::float_sub(r20, r23);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            // node 16: Lt
            if ALL { f.charge()?; }
            let r13: bool = r14 < r19;
            if ALL {
                f.set(Reg(13), Value::Bool(r13));
            }
            // node 15: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(3, Value::Bool(r13)).map_err(|e| rt::at_node(15, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 24.
            // node 24: call "fx.count"
            if ALL { f.charge()?; }
            let r27: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(24, e))?);
            if ALL {
                f.set(Reg(27), Value::Int(r27));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 25.
            // node 26: get "p.entity"
            if ALL { f.charge()?; }
            let r29: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(26, e))?);
            if ALL {
                f.set(Reg(29), Value::Entity(r29));
            }
            // node 19: get "p.vec3"
            f.charge()?;
            let r18: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(18), Value::Vec3(r18));
            }
            if !ALL { f.charge_n(4)?; }
            // node 18: BreakVec3
            if ALL { f.charge()?; }
            let r15: f64 = f64::from(r18.x);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(r18.y);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = f64::from(r18.z);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 17: FloatSub
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_sub(0.5, r17);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 21: Break Vec2
            if ALL { f.charge()?; }
            let r20: f64 = f64::from(Vec2::new(0.5, 0.0).x);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(Vec2::new(0.5, 0.0).y);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            // node 23: get "p.quat"
            if ALL { f.charge()?; }
            let r26: Quat = rt::quat_of(&f.host_value(5, PinType::Quat).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(26), Value::Quat(r26));
            }
            if !ALL { f.charge_n(4)?; }
            // node 22: Break Quat
            if ALL { f.charge()?; }
            let r22: f64 = f64::from(r26.x);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(r26.y);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: f64 = f64::from(r26.z);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r26.w);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 20: FloatSub
            if ALL { f.charge()?; }
            let r19: f64 = rt::float_sub(r20, r23);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            // node 16: Lt
            if ALL { f.charge()?; }
            let r13: bool = r14 < r19;
            if ALL {
                f.set(Reg(13), Value::Bool(r13));
            }
            // node 25: call "probe::tag", directly
            if ALL { f.charge()?; }
            let a0 = r29;
            let a1 = r13;
            let cx = f.direct_call();
            let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(25, rt::arg_failed("probe::tag", "e", e)))?;
            let r28: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
            if ALL {
                f.set(Reg(28), Value::Entity(r28));
            }
            if !ALL { f.charge_over(3, &[(0, BlockId(5))])?; }
            f.end_block(BlockId(5));
            if ALL { f.charge()?; }
            // Block 6, from node 27.
            // node 14: variable "v0"
            if ALL { f.charge()?; }
            let r12: Vec4 = f.var_as(0, rt::vec4_of).map_err(|e| rt::at_node(14, e))?;
            if ALL {
                f.set(Reg(12), Value::Vec4(r12));
            }
            // node 27: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(9, Value::Vec4(r12)).map_err(|e| rt::at_node(27, e))?;
            f.end_block(BlockId(6));
            f.charge()?;
            return Ok(None)
        }
        7 => {
            // Block 7, from node 28.
            // node 28: emit "e1"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(28, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
            f.end_block(BlockId(7));
            if ALL { f.charge()?; }
            // Block 8, from node 29.
            // node 31: get "p.vec2"
            if ALL { f.charge()?; }
            let r32: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(31, e))?);
            if ALL {
                f.set(Reg(32), Value::Vec2(r32));
            }
            if !ALL { f.charge_n(2)?; }
            // node 30: Vec2Dot
            if ALL { f.charge()?; }
            let r31: f64 = f64::from(r32.dot(Vec2::ZERO));
            if ALL {
                f.set(Reg(31), Value::Float(r31));
            }
            // node 29: set variable "v3"
            if ALL { f.charge()?; }
            f.store_var(3, Value::Float(r31)).map_err(|e| rt::at_node(29, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(8))])?; }
            // node 29: Copy
            if ALL { f.charge()?; }
            let r30: f64 = r31;
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            f.end_block(BlockId(8));
            if ALL { f.charge()?; }
            // Block 9, from node 32.
            // node 32: emit "e0"
            if ALL { f.charge()?; }
            f.emit(1).map_err(|e| rt::at_node(32, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
            f.end_block(BlockId(9));
            if ALL { f.charge()?; }
            // Block 10, from node 33.
            // node 33: call "probe::poke", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            crate::probe::api::poke(rt::lend_mut(cx));
            f.end_block(BlockId(10));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
