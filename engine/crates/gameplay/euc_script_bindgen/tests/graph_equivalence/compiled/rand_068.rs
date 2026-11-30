//! Graph `rand_068` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x13c00da7a43bf9b6`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_068`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_068", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x13c00da7a43bf9b6;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::new(0.5, 0.125, 1.0)),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(0.5, 0.125, 1.0)),
            Value::Int(9223372036854775807),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .delay(4)
        .delay(17)
        .host_items(&["fx.fail", "probe::weigh", "p.int", "p.vec2", "probe::pick", "p.entity"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(6)
        .block(7)
        .block(14)
        .delay_block(17, 1, Some(BlockId(5)))
        .block(19)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // Block 0, from node 4.
                // node 5: FloatRound
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r2: i64 = rt::round_to_int(f0_f);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r2, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(4)), None]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                if !ALL { f.charge_n(3)?; }
                // Block 2, from node 7.
                // node 10: BreakVec3
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(Vec3::new(0.5, 0.125, 1.0).x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(Vec3::new(0.5, 0.125, 1.0).y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(Vec3::new(0.5, 0.125, 1.0).z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 12: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 11: call "probe::weigh", directly
                f.charge()?;
                let a0 = r10;
                let a1 = r12;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
                let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: FloatAdd
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_add(r6, r9);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 8: FloatFloor
                if ALL { f.charge()?; }
                let r4: i64 = rt::floor_to_int(r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 7: call "fx.fail"
                if ALL { f.charge()?; }
                let r3: i64 = rt::int_of(&f.host_call_value(0, &[Value::Int(r4)], PinType::Int).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                if !ALL { f.charge_over(6, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 14.
                // node 16: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r22: f64 = f1_f;
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 10: BreakVec3
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(Vec3::new(0.5, 0.125, 1.0).x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(Vec3::new(0.5, 0.125, 1.0).y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(Vec3::new(0.5, 0.125, 1.0).z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 16: Make Vec2
                if ALL { f.charge()?; }
                let r14: Vec2 = Vec2::new(r22 as f32, r8 as f32);
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 15: Vec2Scale
                if ALL { f.charge()?; }
                let r13: Vec2 = r14 * r8 as f32;
                if ALL {
                    f.set(Reg(13), Value::Vec2(r13));
                }
                // node 14: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Vec2(r13)).map_err(|e| rt::at_node(14, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                if !ALL { f.charge_end(2, BlockId(4))?; }
                // Block 4, from node 17.
                // node 18: IntRem
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r15: i64 = rt::int_rem(9223372036854775807, f1_i);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(1, r15, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 19.
                // node 22: get "p.entity"
                f.charge()?;
                let r19: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(19), Value::Entity(r19));
                }
                // node 21: call "probe::pick", directly
                f.charge()?;
                let a0 = r19;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::pick", "b", e)))?;
                let r18: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(18), Value::Entity(r18));
                }
                // node 23: get "p.entity"
                f.charge()?;
                let r20: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(20), Value::Entity(r20));
                }
                // node 20: call "probe::pick", directly
                f.charge()?;
                let a0 = r18;
                let a1 = r20;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(20, rt::arg_failed("probe::pick", "b", e)))?;
                let r17: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(17), Value::Entity(r17));
                }
                // node 19: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Entity(r17)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_end(2, BlockId(5))?; }
                // node 19: Copy
                if ALL { f.charge()?; }
                let r16: Option<Entity> = r17;
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
