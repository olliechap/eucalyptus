//! Graph `rand_017` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x18df413faf19f507`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_017`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_017", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x18df413faf19f507;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(7.0),
            Value::Vec2(Vec2::new(10.0, 0.0)),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(5000000000))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .host_items(&["p.vec4", "p.float", "p.vec3", "p.quat", "p.vec2", "probe::poke"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(20)
        .block(21)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 9: get "p.float"
            f.charge()?;
            let r5: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 10: get "p.float"
            f.charge()?;
            let r6: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            if !ALL { f.charge_n(3)?; }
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
            // node 8: FloatClamp
            if ALL { f.charge()?; }
            let r4: f64 = rt::float_clamp(r5, r6, r7);
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 13: get "p.vec3"
            if ALL { f.charge()?; }
            let r12: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            if !ALL { f.charge_n(2)?; }
            // node 12: BreakVec3
            if ALL { f.charge()?; }
            let r9: f64 = f64::from(r12.x);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: f64 = f64::from(r12.y);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            let r11: f64 = f64::from(r12.z);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            // node 15: get "p.quat"
            if ALL { f.charge()?; }
            let r17: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(17), Value::Quat(r17));
            }
            if !ALL { f.charge_n(3)?; }
            // node 14: Break Quat
            if ALL { f.charge()?; }
            let r13: f64 = f64::from(r17.x);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            let r14: f64 = f64::from(r17.y);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = f64::from(r17.z);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(r17.w);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 7: Make Vec4
            if ALL { f.charge()?; }
            let r3: Vec4 = Vec4::new(r4 as f32, r9 as f32, 7.0, r15 as f32);
            if ALL {
                f.set(Reg(3), Value::Vec4(r3));
            }
            // node 18: get "p.vec2"
            if ALL { f.charge()?; }
            let r20: Vec2 = rt::vec2_of(&f.host_value(4, PinType::Vec2).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(20), Value::Vec2(r20));
            }
            if !ALL { f.charge_n(6)?; }
            // node 19: variable "v0"
            if ALL { f.charge()?; }
            let r21: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(19, e))?;
            if ALL {
                f.set(Reg(21), Value::Int(r21));
            }
            // node 17: Int to Float
            if ALL { f.charge()?; }
            let r25: f64 = rt::widen(r21);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 17: Vec2Scale
            if ALL { f.charge()?; }
            let r19: Vec2 = r20 * r25 as f32;
            if ALL {
                f.set(Reg(19), Value::Vec2(r19));
            }
            // node 16: Vec2Dot
            if ALL { f.charge()?; }
            let r18: f64 = f64::from(Vec2::new(10.0, 0.0).dot(r19));
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 6: Vec4Scale
            if ALL { f.charge()?; }
            let r2: Vec4 = r3 * r18 as f32;
            if ALL {
                f.set(Reg(2), Value::Vec4(r2));
            }
            // node 5: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec4(r2)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 20.
            // node 20: call "probe::poke", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            crate::probe::api::poke(rt::lend_mut(cx));
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 21.
            // node 22: get "p.vec3"
            if ALL { f.charge()?; }
            let r22: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(22, e))?);
            if ALL {
                f.set(Reg(22), Value::Vec3(r22));
            }
            // node 21: set "p.vec3"
            f.charge()?;
            f.host_set(2, Value::Vec3(r22)).map_err(|e| rt::at_node(21, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
