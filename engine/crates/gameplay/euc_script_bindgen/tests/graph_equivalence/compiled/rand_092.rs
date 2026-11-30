//! Graph `rand_092` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x911bc31ab2309023`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_092`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_092", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x911bc31ab2309023;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Entity(None),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v3", PinType::Vec2, Value::Vec2(Vec2::new(-1.0, 0.125)))
        .do_once(25, false)
        .host_items(&["p.entity", "probe::pick", "probe::poke", "p.vec2", "probe::scaled", "probe::weigh", "p.transform", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(3)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(5)), &[])
        .block(5)
        .block(7)
        .block(9)
        .block(10)
        .block(11)
        .block(22)
        .block(23)
        .block(25)
        .block(25)
        .block(26)
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // Block 0, from node 5.
                // node 6: EntityValid
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                let r3: bool = matches!(f2_v, Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                if r3 { BlockId(1) } else { BlockId(2) }
            }
            1 => {
                // Block 1, from node 7.
                // node 8: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
                let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 7: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r4)).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // Block 2, from node 9.
                // node 6: EntityValid
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                let r3: bool = matches!(f2_v, Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r3 { return Ok(None) } else { return Ok(None) }
            }
            3 => {
                // Block 3, from node 10.
                // node 10: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(3, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 11.
                // node 15: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 14: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r8;
                let a1 = 0;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::weigh", "y", e)))?;
                let r7: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 13: call "probe::scaled", directly
                f.charge()?;
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r7;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r6: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                if !ALL { f.charge_n(9)?; }
                // node 18: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 17: FloatRound
                if ALL { f.charge()?; }
                let r11: i64 = rt::round_to_int(r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 20: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 21: time
                if ALL { f.charge()?; }
                let r17: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: i64 = f.tick();
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 19: IntRem
                if ALL { f.charge()?; }
                let r14: i64 = rt::int_rem(r16, r18);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 16: IntMax
                if ALL { f.charge()?; }
                let r10: i64 = i64::max(r11, r14);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let r24: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 12: Make Vec2
                if ALL { f.charge()?; }
                let r5: Vec2 = Vec2::new(r6 as f32, r24 as f32);
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 11: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Vec2(r5)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                BlockId(3)
            }
            5 => {
                // Block 5, from node 22.
                // node 22: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 23.
                // node 24: get "p.transform"
                if ALL { f.charge()?; }
                let r19: Transform = rt::transform_of(&f.host_value(6, PinType::Transform).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(19), Value::Transform(r19));
                }
                // node 23: set "p.transform"
                f.charge()?;
                f.host_set(6, Value::Transform(r19)).map_err(|e| rt::at_node(23, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6)), (1, BlockId(7))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 25.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 25.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                if !ALL { f.charge_n(2)?; }
                // Block 9, from node 26.
                // node 27: variable "v0"
                if ALL { f.charge()?; }
                let r20: bool = f.var_as(0, rt::bool_of).map_err(|e| rt::at_node(27, e))?;
                if ALL {
                    f.set(Reg(20), Value::Bool(r20));
                }
                // node 26: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(7, Value::Bool(r20)).map_err(|e| rt::at_node(26, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
