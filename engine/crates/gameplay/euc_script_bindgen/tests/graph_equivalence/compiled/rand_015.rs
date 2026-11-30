//! Graph `rand_015` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x6a464cb360895e83`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_015`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_015", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x6a464cb360895e83;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(true),
            Value::Int(0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v1", PinType::Int, Value::Int(300))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .variable("v3", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.125, 0.0, 1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 2.0, 1.0) }))
        .do_once(10, true)
        .delay(11)
        .host_items(&["probe::twice", "probe::tag", "fx.mix", "p.int"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(10)
        .delay_block(11, 1, Some(BlockId(6)))
        .block(12)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 7: call "probe::twice"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                // node 8: call "probe::tag", directly
                if ALL { f.charge()?; }
                let f2_e = f.entity(Reg(2));
                let a0 = f2_e;
                let a1 = true;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
                let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 9.
                // node 9: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(9, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 10.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 11.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.delay(1, 0, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 12.
                // node 14: time
                if ALL { f.charge()?; }
                let r7: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: i64 = f.tick();
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 17: get "p.int"
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(9)?; }
                // node 16: IntAdd
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r10: i64 = i64::wrapping_add(r11, f1_i);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 15: IntSub
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_sub(r8, r10);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 13: IntAdd
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_add(r8, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 21: variable "v3"
                if ALL { f.charge()?; }
                let r19: Transform = f.var_as(3, rt::transform_of).map_err(|e| rt::at_node(21, e))?;
                if ALL {
                    f.set(Reg(19), Value::Transform(r19));
                }
                // node 20: Break Transform
                if ALL { f.charge()?; }
                let r16: Vec3 = r19.translation;
                if ALL {
                    f.set(Reg(16), Value::Vec3(r16));
                }
                let r17: Quat = r19.rotation;
                if ALL {
                    f.set(Reg(17), Value::Quat(r17));
                }
                let r18: Vec3 = r19.scale;
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 23: variable "v3"
                if ALL { f.charge()?; }
                let r21: Transform = f.var_as(3, rt::transform_of).map_err(|e| rt::at_node(23, e))?;
                if ALL {
                    f.set(Reg(21), Value::Transform(r21));
                }
                // node 22: TransformPoint
                if ALL { f.charge()?; }
                let r20: Vec3 = r21.transform_point(r18);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                // node 19: Vec3Sub
                if ALL { f.charge()?; }
                let r15: Vec3 = r16 - r20;
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 26: get "p.int"
                if ALL { f.charge()?; }
                let r24: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                if !ALL { f.charge_n(6)?; }
                // node 27: time
                if ALL { f.charge()?; }
                let r25: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: i64 = f.tick();
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 25: IntRem
                if ALL { f.charge()?; }
                let r23: i64 = rt::int_rem(r24, r26);
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 24: IntMul
                if ALL { f.charge()?; }
                let r22: i64 = i64::wrapping_mul(r11, r23);
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 18: Int to Float
                if ALL { f.charge()?; }
                let r29: f64 = rt::widen(r22);
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 18: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r15, r29 as f32);
                let r12: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(12), Value::Vec3(r12));
                }
                let r13: f64 = wind.1;
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = wind.2;
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 12: call "fx.mix"
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r6), Value::Float(r14)], PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
