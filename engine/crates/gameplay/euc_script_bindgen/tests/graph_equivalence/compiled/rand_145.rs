//! Graph `rand_145` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x589bd59bdde8198b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_145`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_145", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x589bd59bdde8198b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(1234.5678),
            Value::Vec3(Vec3::new(0.125, -1.0, 0.5)),
            Value::Entity(None),
            Value::Int(1),
            Value::Float(-1.0),
        ])
        .variable("v0", PinType::Float, Value::Float(-3.75))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, 0.0, -1.0), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, 0.5, 0.5) }))
        .host_items(&["p.vec2", "p.vec3", "fx.pick", "p.vec4", "p.transform", "p.entity", "probe::pick", "probe::bump"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(5)), &[Reg(2)])
        .block(4)
        .block(6)
        .block(7)
        .block(15)
        .block(20)
        .block(24)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 4.
            // node 5: get "p.vec2"
            f.charge()?;
            let r3: Vec2 = rt::vec2_of(&f.host_value(0, PinType::Vec2).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(3), Value::Vec2(r3));
            }
            // node 4: set "p.vec2"
            f.charge()?;
            f.host_set(0, Value::Vec2(r3)).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 6: emit "e1"
            if ALL { f.charge()?; }
            f.emit(0).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 7.
            // node 11: get "p.vec4"
            if ALL { f.charge()?; }
            let r10: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(10), Value::Vec4(r10));
            }
            if !ALL { f.charge_n(3)?; }
            // node 10: Break Vec4
            if ALL { f.charge()?; }
            let r6: f64 = f64::from(r10.x);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            let r7: f64 = f64::from(r10.y);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: f64 = f64::from(r10.z);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            let r9: f64 = f64::from(r10.w);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 9: Lt
            if ALL { f.charge()?; }
            let r5: bool = 1234.5678 < r6;
            if ALL {
                f.set(Reg(5), Value::Bool(r5));
            }
            // node 13: get "p.vec3"
            if ALL { f.charge()?; }
            let r12: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            // node 14: get "p.vec3"
            f.charge()?;
            let r13: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(13), Value::Vec3(r13));
            }
            if !ALL { f.charge_n(2)?; }
            // node 12: Vec3Add
            if ALL { f.charge()?; }
            let r11: Vec3 = r12 + r13;
            if ALL {
                f.set(Reg(11), Value::Vec3(r11));
            }
            // node 8: call "fx.pick"
            if ALL { f.charge()?; }
            let r4: Vec3 = rt::vec3_of(&f.host_call_value(2, &[Value::Bool(r5), Value::Vec3(r11), Value::Vec3(Vec3::new(0.125, -1.0, 0.5))], PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(4), Value::Vec3(r4));
            }
            // node 7: set "p.vec3"
            f.charge()?;
            f.host_set(1, Value::Vec3(r4)).map_err(|e| rt::at_node(7, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 15.
            // node 18: get "p.transform"
            f.charge()?;
            let r16: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(16), Value::Transform(r16));
            }
            if !ALL { f.charge_n(4)?; }
            // node 17: TransformInverse
            if ALL { f.charge()?; }
            let r15: Transform = r16.inverse();
            if ALL {
                f.set(Reg(15), Value::Transform(r15));
            }
            // node 19: variable "v1"
            if ALL { f.charge()?; }
            let r17: Transform = f.var_as(1, rt::transform_of).map_err(|e| rt::at_node(19, e))?;
            if ALL {
                f.set(Reg(17), Value::Transform(r17));
            }
            // node 16: TransformMul
            if ALL { f.charge()?; }
            let r14: Transform = r15.mul_transform(&r17);
            if ALL {
                f.set(Reg(14), Value::Transform(r14));
            }
            // node 15: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(4, Value::Transform(r14)).map_err(|e| rt::at_node(15, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 20.
            // node 22: call "probe::pick", directly
            if ALL { f.charge()?; }
            let a0 = None;
            let f2_e = f.entity(Reg(2));
            let a1 = f2_e;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(22, rt::arg_failed("probe::pick", "b", e)))?;
            let r19: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(19), Value::Entity(r19));
            }
            // node 23: get "p.entity"
            f.charge()?;
            let r20: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(20), Value::Entity(r20));
            }
            // node 21: call "probe::pick", directly
            f.charge()?;
            let a0 = r19;
            let a1 = r20;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
            let r18: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(18), Value::Entity(r18));
            }
            // node 20: set "p.entity"
            f.charge()?;
            f.host_set(5, Value::Entity(r18)).map_err(|e| rt::at_node(20, e))?;
            f.end_block(BlockId(4));
            f.charge()?;
            return Ok(None)
        }
        5 => {
            if !ALL { f.charge_n(5)?; }
            // Block 5, from node 24.
            // node 26: time
            if ALL { f.charge()?; }
            let r23: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: i64 = f.tick();
            if ALL {
                f.set(Reg(24), Value::Int(r24));
            }
            // node 25: IntDiv
            if ALL { f.charge()?; }
            let r22: i64 = rt::int_div(r24, 1);
            if ALL {
                f.set(Reg(22), Value::Int(r22));
            }
            // node 28: FloatRound
            if ALL { f.charge()?; }
            let r26: i64 = rt::round_to_int(-1.0);
            if ALL {
                f.set(Reg(26), Value::Int(r26));
            }
            // node 27: IntSub
            if ALL { f.charge()?; }
            let r25: i64 = i64::wrapping_sub(r22, r26);
            if ALL {
                f.set(Reg(25), Value::Int(r25));
            }
            // node 24: call "probe::bump", directly
            if ALL { f.charge()?; }
            let a0 = r22;
            let a1 = r25;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(24, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(24, rt::arg_failed("probe::bump", "tag", e)))?;
            let r21: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(21), Value::Int(r21));
            }
            f.end_block(BlockId(5));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
