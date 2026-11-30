//! Graph `rand_088` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc04dda66a7d1305d`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_088`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_088", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc04dda66a7d1305d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(1234.5678),
            Value::Float(0.5),
            Value::Float(0.0),
            Value::Float(0.1),
            Value::Vec3(Vec3::new(1.0, 2.0, 0.125)),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, -3.25, -1.0)))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Int, Value::Int(5))
        .host_items(&["p.vec3", "probe::tag", "p.entity", "probe::id", "fx.note", "fx.mix", "fx.fail"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(5)), &[])
        .block(4)
        .block(10)
        .block(11)
        .block(14)
        .block(20)
        .block(21)
        .block(23)
        .block(25)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 8: get "p.vec3"
                f.charge()?;
                let r8: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 9: get "p.vec3"
                f.charge()?;
                let r9: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 7: Vec3Sub
                if ALL { f.charge()?; }
                let r7: Vec3 = r8 - r9;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 6: BreakVec3
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r7.x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r7.y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r7.z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 5: MakeVec3
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r3: Vec3 = Vec3::new(f0_f as f32, r6 as f32, 1234.5677);
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                // node 4: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec3(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_end(2, BlockId(0))?; }
                // node 4: Copy
                if ALL { f.charge()?; }
                let r2: Vec3 = r3;
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            1 => {
                // Block 1, from node 10.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 11.
                // node 12: get "p.entity"
                f.charge()?;
                let r11: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(11), Value::Entity(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: variable "v1"
                if ALL { f.charge()?; }
                let r12: bool = f.var_as(1, rt::bool_of).map_err(|e| rt::at_node(13, e))?;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 11: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r11;
                let a1 = r12;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::tag", "e", e)))?;
                let r10: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                BlockId(2)
            }
            3 => {
                // Block 3, from node 14.
                // node 8: get "p.vec3"
                f.charge()?;
                let r8: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 9: get "p.vec3"
                f.charge()?;
                let r9: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                if !ALL { f.charge_n(5)?; }
                // node 7: Vec3Sub
                if ALL { f.charge()?; }
                let r7: Vec3 = r8 - r9;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 6: BreakVec3
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r7.x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r7.y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r7.z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 18: time
                if ALL { f.charge()?; }
                let r17: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: i64 = f.tick();
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 19: variable "v1"
                if ALL { f.charge()?; }
                let r19: bool = f.var_as(1, rt::bool_of).map_err(|e| rt::at_node(19, e))?;
                if ALL {
                    f.set(Reg(19), Value::Bool(r19));
                }
                // node 17: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r18;
                let a1 = r19;
                f.direct_call();
                let r16: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_n(4)?; }
                // node 16: Int to Float
                if ALL { f.charge()?; }
                let r28: f64 = rt::widen(r16);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 16: FloatDiv
                if ALL { f.charge()?; }
                let r15: f64 = rt::float_div(r28, 0.1);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 15: MakeVec3
                if ALL { f.charge()?; }
                let r14: Vec3 = Vec3::new(0.5, r5 as f32, r15 as f32);
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                // node 14: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec3(r14)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(3))])?; }
                // node 14: Copy
                if ALL { f.charge()?; }
                let r13: Vec3 = r14;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 20.
                // node 12: get "p.entity"
                if ALL { f.charge()?; }
                let r11: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(11), Value::Entity(r11));
                }
                // node 20: call "fx.note"
                f.charge()?;
                f.host_call(4, &[Value::Entity(r11), Value::Vec3(Vec3::new(1.0, 2.0, 0.125))], None).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                if !ALL { f.charge_n(3)?; }
                // Block 5, from node 21.
                // node 18: time
                if ALL { f.charge()?; }
                let r17: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: i64 = f.tick();
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 19: variable "v1"
                if ALL { f.charge()?; }
                let r19: bool = f.var_as(1, rt::bool_of).map_err(|e| rt::at_node(19, e))?;
                if ALL {
                    f.set(Reg(19), Value::Bool(r19));
                }
                // node 17: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r18;
                let a1 = r19;
                f.direct_call();
                let r16: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_n(2)?; }
                // node 22: Break Vec2
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(Vec2::ZERO.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(Vec2::ZERO.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 21: call "fx.mix"
                if ALL { f.charge()?; }
                let r20: f64 = rt::float_of(&f.host_call_value(5, &[Value::Int(r16), Value::Float(r22)], PinType::Float).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                if !ALL { f.charge_over(4, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 23.
                // node 22: Break Vec2
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(Vec2::ZERO.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(Vec2::ZERO.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 24: FloatRound
                if ALL { f.charge()?; }
                let r24: i64 = rt::round_to_int(r21);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 23: call "fx.fail"
                if ALL { f.charge()?; }
                let r23: i64 = rt::int_of(&f.host_call_value(6, &[Value::Int(r24)], PinType::Int).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 25.
                // node 26: get "p.entity"
                if ALL { f.charge()?; }
                let r25: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(25), Value::Entity(r25));
                }
                // node 25: set "p.entity"
                f.charge()?;
                f.host_set(2, Value::Entity(r25)).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
