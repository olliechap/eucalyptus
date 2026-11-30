//! Graph `rand_147` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8568610b4cbf1ce2`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_147`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_147", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8568610b4cbf1ce2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::new(10.0, 2.0, 10.0, 10.0)),
            Value::Vec4(Vec4::new(0.5, -3.25, 1.0, 10.0)),
            Value::Float(1.0),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Float, Value::Float(0.1))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .host_items(&["p.vec4", "probe::poke", "p.bool", "probe::place", "p.transform", "p.vec2", "p.quat", "fx.pick", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(12)
        .block(13)
        .block(15)
        .block(22)
        .block(23)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 6.
            // node 10: get "p.vec4"
            f.charge()?;
            let r6: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(6), Value::Vec4(r6));
            }
            if !ALL { f.charge_n(5)?; }
            // node 9: Vec4Sub
            if ALL { f.charge()?; }
            let r5: Vec4 = Vec4::new(0.5, -3.25, 1.0, 10.0) - r6;
            if ALL {
                f.set(Reg(5), Value::Vec4(r5));
            }
            // node 11: Vec4Scale
            if ALL { f.charge()?; }
            let r7: Vec4 = r5 * 1.0;
            if ALL {
                f.set(Reg(7), Value::Vec4(r7));
            }
            // node 8: Vec4Sub
            if ALL { f.charge()?; }
            let r4: Vec4 = r5 - r7;
            if ALL {
                f.set(Reg(4), Value::Vec4(r4));
            }
            // node 7: Vec4Add
            if ALL { f.charge()?; }
            let r3: Vec4 = Vec4::new(10.0, 2.0, 10.0, 10.0) + r4;
            if ALL {
                f.set(Reg(3), Value::Vec4(r3));
            }
            // node 6: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec4(r3)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 12.
            // node 12: call "probe::poke", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            crate::probe::api::poke(rt::lend_mut(cx));
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 13.
            // node 14: get "p.bool"
            if ALL { f.charge()?; }
            let r8: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(8), Value::Bool(r8));
            }
            f.end_block(BlockId(2));
            f.charge()?;
            if r8 { return Ok(None) } else { return Ok(None) }
        }
        3 => {
            // Block 3, from node 15.
            // node 18: get "p.transform"
            f.charge()?;
            let r14: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(14), Value::Transform(r14));
            }
            // node 19: get "p.vec2"
            f.charge()?;
            let r15: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(15), Value::Vec2(r15));
            }
            // node 10: get "p.vec4"
            f.charge()?;
            let r6: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(6), Value::Vec4(r6));
            }
            // node 21: get "p.vec4"
            f.charge()?;
            let r20: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(20), Value::Vec4(r20));
            }
            if !ALL { f.charge_n(2)?; }
            // node 20: Break Vec4
            if ALL { f.charge()?; }
            let r16: f64 = f64::from(r20.x);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = f64::from(r20.y);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            let r18: f64 = f64::from(r20.z);
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            let r19: f64 = f64::from(r20.w);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            // node 17: call "probe::place", directly
            if ALL { f.charge()?; }
            let a0 = r14;
            let a1 = r15;
            let a2 = r6;
            let a3 = r17;
            f.direct_call();
            let r13: Transform = crate::probe::api::place(a0, a1, a2, a3);
            if ALL {
                f.set(Reg(13), Value::Transform(r13));
            }
            if !ALL { f.charge_n(2)?; }
            // node 16: Break Transform
            if ALL { f.charge()?; }
            let r10: Vec3 = r13.translation;
            if ALL {
                f.set(Reg(10), Value::Vec3(r10));
            }
            let r11: Quat = r13.rotation;
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            let r12: Vec3 = r13.scale;
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            // node 15: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Vec3(r12)).map_err(|e| rt::at_node(15, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(3))])?; }
            // node 15: Copy
            if ALL { f.charge()?; }
            let r9: Vec3 = r12;
            if ALL {
                f.set(Reg(9), Value::Vec3(r9));
            }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 22.
            // node 19: get "p.vec2"
            if ALL { f.charge()?; }
            let r15: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(15), Value::Vec2(r15));
            }
            // node 22: set "p.vec2"
            f.charge()?;
            f.host_set(5, Value::Vec2(r15)).map_err(|e| rt::at_node(22, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 23.
            // node 25: get "p.quat"
            if ALL { f.charge()?; }
            let r23: Quat = rt::quat_of(&f.host_value(6, PinType::Quat).map_err(|e| rt::at_node(25, e))?);
            if ALL {
                f.set(Reg(23), Value::Quat(r23));
            }
            if !ALL { f.charge_n(3)?; }
            // node 28: variable "v1"
            if ALL { f.charge()?; }
            let r26: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(28, e))?;
            if ALL {
                f.set(Reg(26), Value::Vec3(r26));
            }
            // node 29: variable "v1"
            if ALL { f.charge()?; }
            let r27: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(29, e))?;
            if ALL {
                f.set(Reg(27), Value::Vec3(r27));
            }
            // node 27: call "fx.pick"
            if ALL { f.charge()?; }
            let r25: Vec3 = rt::vec3_of(&f.host_call_value(7, &[Value::Bool(true), Value::Vec3(r26), Value::Vec3(r27)], PinType::Vec3).map_err(|e| rt::at_node(27, e))?);
            if ALL {
                f.set(Reg(25), Value::Vec3(r25));
            }
            // node 30: get "p.vec3"
            f.charge()?;
            let r28: Vec3 = rt::vec3_of(&f.host_value(8, PinType::Vec3).map_err(|e| rt::at_node(30, e))?);
            if ALL {
                f.set(Reg(28), Value::Vec3(r28));
            }
            if !ALL { f.charge_n(3)?; }
            // node 26: Vec3Sub
            if ALL { f.charge()?; }
            let r24: Vec3 = r25 - r28;
            if ALL {
                f.set(Reg(24), Value::Vec3(r24));
            }
            // node 24: QuatRotate
            if ALL { f.charge()?; }
            let r22: Vec3 = r23.rotate(r24);
            if ALL {
                f.set(Reg(22), Value::Vec3(r22));
            }
            // node 23: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Vec3(r22)).map_err(|e| rt::at_node(23, e))?;
            if !ALL { f.charge_end(2, BlockId(5))?; }
            // node 23: Copy
            if ALL { f.charge()?; }
            let r21: Vec3 = r22;
            if ALL {
                f.set(Reg(21), Value::Vec3(r21));
            }
            f.end_block(BlockId(5));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
