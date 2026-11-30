//! Graph `rand_167` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5bcfc194bc0bdaec`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_167`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_167", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5bcfc194bc0bdaec;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec2(Vec2::new(-1.0, 0.5)),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(1.0, 0.5, -3.25)))
        .host_items(&["p.vec4", "p.vec3", "p.vec2", "probe::bump", "p.int"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(19)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 8: get "p.vec3"
            f.charge()?;
            let r5: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(5), Value::Vec3(r5));
            }
            if !ALL { f.charge_n(4)?; }
            // node 10: time
            if ALL { f.charge()?; }
            let r9: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: i64 = f.tick();
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            // node 9: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r5, r9 as f32);
            let r6: Vec3 = wind.0;
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            let r7: f64 = wind.1;
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: f64 = wind.2;
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 7: Vec3Dot
            if ALL { f.charge()?; }
            let r4: f64 = f64::from(r5.dot(r6));
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 13: get "p.vec2"
            if ALL { f.charge()?; }
            let r13: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(13), Value::Vec2(r13));
            }
            if !ALL { f.charge_n(5)?; }
            // node 12: Vec2Dot
            if ALL { f.charge()?; }
            let r12: f64 = f64::from(Vec2::new(-1.0, 0.5).dot(r13));
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            // node 14: FloatNeg
            if ALL { f.charge()?; }
            let r14: f64 = -r9;
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 11: FloatAdd
            if ALL { f.charge()?; }
            let r11: f64 = rt::float_add(r12, r14);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            // node 16: variable "v1"
            if ALL { f.charge()?; }
            let r18: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(16, e))?;
            if ALL {
                f.set(Reg(18), Value::Vec3(r18));
            }
            // node 18: get "p.vec3"
            if ALL { f.charge()?; }
            let r22: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(22), Value::Vec3(r22));
            }
            if !ALL { f.charge_n(4)?; }
            // node 17: BreakVec3
            if ALL { f.charge()?; }
            let r19: f64 = f64::from(r22.x);
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            let r20: f64 = f64::from(r22.y);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(r22.z);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            // node 15: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r18, r19 as f32);
            let r15: Vec3 = wind.0;
            if ALL {
                f.set(Reg(15), Value::Vec3(r15));
            }
            let r16: f64 = wind.1;
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = wind.2;
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 6: Make Vec4
            if ALL { f.charge()?; }
            let r3: Vec4 = Vec4::new(r4 as f32, r11 as f32, 0.0, r17 as f32);
            if ALL {
                f.set(Reg(3), Value::Vec4(r3));
            }
            // node 5: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec4(r3)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 19.
            // node 21: get "p.int"
            if ALL { f.charge()?; }
            let r25: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(25), Value::Int(r25));
            }
            if !ALL { f.charge_n(3)?; }
            // node 22: time
            if ALL { f.charge()?; }
            let r26: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(26), Value::Float(r26));
            }
            let r27: i64 = f.tick();
            if ALL {
                f.set(Reg(27), Value::Int(r27));
            }
            // node 20: IntSub
            if ALL { f.charge()?; }
            let r24: i64 = i64::wrapping_sub(r25, r27);
            if ALL {
                f.set(Reg(24), Value::Int(r24));
            }
            // node 23: get "p.int"
            if ALL { f.charge()?; }
            let r28: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(28), Value::Int(r28));
            }
            // node 19: call "probe::bump", directly
            f.charge()?;
            let a0 = r24;
            let a1 = r28;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::bump", "tag", e)))?;
            let r23: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(23), Value::Int(r23));
            }
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
