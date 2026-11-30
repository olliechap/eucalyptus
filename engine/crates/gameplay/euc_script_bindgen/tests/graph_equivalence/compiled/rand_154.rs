//! Graph `rand_154` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x703f8af31324906c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_154`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_154", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x703f8af31324906c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(1e-7),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .host_items(&["probe::place", "p.vec2", "p.float", "p.vec3", "p.bool", "probe::pick", "p.entity", "probe::tag", "fx.wrong"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(17)
        .block(22)
        .block(27)
        .block(28)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(4)?; }
            // Block 0, from node 4.
            // node 8: variable "v0"
            if ALL { f.charge()?; }
            let r6: Transform = f.var_as(0, rt::transform_of).map_err(|e| rt::at_node(8, e))?;
            if ALL {
                f.set(Reg(6), Value::Transform(r6));
            }
            // node 7: TransformInverse
            if ALL { f.charge()?; }
            let r5: Transform = r6.inverse();
            if ALL {
                f.set(Reg(5), Value::Transform(r5));
            }
            // node 6: TransformInverse
            if ALL { f.charge()?; }
            let r4: Transform = r5.inverse();
            if ALL {
                f.set(Reg(4), Value::Transform(r4));
            }
            // node 9: get "p.vec2"
            if ALL { f.charge()?; }
            let r7: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(7), Value::Vec2(r7));
            }
            // node 12: get "p.float"
            f.charge()?;
            let r10: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            if !ALL { f.charge_n(3)?; }
            // node 11: FloatMul
            if ALL { f.charge()?; }
            let r9: f64 = rt::float_mul(r10, 0.0);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 13: Break Quat
            if ALL { f.charge()?; }
            let r11: f64 = f64::from(Quat::IDENTITY.x);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            let r12: f64 = f64::from(Quat::IDENTITY.y);
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            let r13: f64 = f64::from(Quat::IDENTITY.z);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            let r14: f64 = f64::from(Quat::IDENTITY.w);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 15: get "p.vec3"
            if ALL { f.charge()?; }
            let r18: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(18), Value::Vec3(r18));
            }
            if !ALL { f.charge_n(4)?; }
            // node 14: BreakVec3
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
            // node 16: Break Vec4
            if ALL { f.charge()?; }
            let r19: f64 = f64::from(Vec4::ZERO.x);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            let r20: f64 = f64::from(Vec4::ZERO.y);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(Vec4::ZERO.z);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(Vec4::ZERO.w);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            // node 10: Make Vec4
            if ALL { f.charge()?; }
            let r8: Vec4 = Vec4::new(r9 as f32, r13 as f32, r17 as f32, r19 as f32);
            if ALL {
                f.set(Reg(8), Value::Vec4(r8));
            }
            // node 5: call "probe::place", directly
            if ALL { f.charge()?; }
            let a0 = r4;
            let a1 = r7;
            let a2 = r8;
            let a3 = 0.0;
            f.direct_call();
            let r3: Transform = crate::probe::api::place(a0, a1, a2, a3);
            if ALL {
                f.set(Reg(3), Value::Transform(r3));
            }
            // node 4: set variable "v0"
            f.charge()?;
            f.store_var(0, Value::Transform(r3)).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
            // node 4: Copy
            if ALL { f.charge()?; }
            let r2: Transform = r3;
            if ALL {
                f.set(Reg(2), Value::Transform(r2));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 17.
            // node 20: get "p.entity"
            if ALL { f.charge()?; }
            let r25: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(20, e))?);
            if ALL {
                f.set(Reg(25), Value::Entity(r25));
            }
            // node 21: get "p.entity"
            f.charge()?;
            let r26: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(26), Value::Entity(r26));
            }
            // node 19: call "probe::pick", directly
            f.charge()?;
            let a0 = r25;
            let a1 = r26;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::pick", "b", e)))?;
            let r24: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(24), Value::Entity(r24));
            }
            if !ALL { f.charge_n(2)?; }
            // node 18: EntityValid
            if ALL { f.charge()?; }
            let r23: bool = matches!(Value::Entity(r24), Value::Entity(Some(_)));
            if ALL {
                f.set(Reg(23), Value::Bool(r23));
            }
            // node 17: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(4, Value::Bool(r23)).map_err(|e| rt::at_node(17, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 22.
            // node 21: get "p.entity"
            if ALL { f.charge()?; }
            let r26: Option<Entity> = rt::entity_of(&f.host_value(6, PinType::Entity).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(26), Value::Entity(r26));
            }
            // node 25: get "p.vec2"
            f.charge()?;
            let r30: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(25, e))?);
            if ALL {
                f.set(Reg(30), Value::Vec2(r30));
            }
            if !ALL { f.charge_n(5)?; }
            // node 24: Vec2Length
            if ALL { f.charge()?; }
            let r29: f64 = f64::from(r30.length());
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            // node 16: Break Vec4
            if ALL { f.charge()?; }
            let r19: f64 = f64::from(Vec4::ZERO.x);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            let r20: f64 = f64::from(Vec4::ZERO.y);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(Vec4::ZERO.z);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(Vec4::ZERO.w);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            // node 26: FloatSub
            if ALL { f.charge()?; }
            let r31: f64 = rt::float_sub(1e-7, r22);
            if ALL {
                f.set(Reg(31), Value::Float(r31));
            }
            // node 23: Ne
            if ALL { f.charge()?; }
            let r28: bool = r29 != r31;
            if ALL {
                f.set(Reg(28), Value::Bool(r28));
            }
            // node 22: call "probe::tag", directly
            if ALL { f.charge()?; }
            let a0 = r26;
            let a1 = r28;
            let cx = f.direct_call();
            let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(22, rt::arg_failed("probe::tag", "e", e)))?;
            let r27: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
            if ALL {
                f.set(Reg(27), Value::Entity(r27));
            }
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            if !ALL { f.charge_n(2)?; }
            // Block 3, from node 27.
            // node 16: Break Vec4
            if ALL { f.charge()?; }
            let r19: f64 = f64::from(Vec4::ZERO.x);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            let r20: f64 = f64::from(Vec4::ZERO.y);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(Vec4::ZERO.z);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(Vec4::ZERO.w);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            // node 27: call "fx.wrong"
            if ALL { f.charge()?; }
            let r32: f64 = rt::float_of(&f.host_call_value(8, &[Value::Float(r20)], PinType::Float).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(32), Value::Float(r32));
            }
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        4 => {
            // Block 4, from node 28.
            // node 28: emit "e2"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(28, e))?;
            f.end_block(BlockId(4));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
