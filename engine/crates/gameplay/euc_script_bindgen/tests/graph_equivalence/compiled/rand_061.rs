//! Graph `rand_061` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdd389d6a20cb9c2c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_061`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_061", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdd389d6a20cb9c2c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .gate(18, false)
        .delay(25)
        .host_items(&["p.entity", "probe::pick", "fx.note", "p.vec3", "p.int", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerExit { trigger: None }, Some(BlockId(6)), &[Reg(0)])
        .block(3)
        .block(6)
        .block(18)
        .block(18)
        .block(18)
        .block(18)
        .block(19)
        .delay_block(25, 1, Some(BlockId(1)))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 3.
                // node 5: variable "v0"
                if ALL { f.charge()?; }
                let r2: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(5, e))?;
                if ALL {
                    f.set(Reg(2), Value::Entity(r2));
                }
                // node 4: call "probe::pick", directly
                if ALL { f.charge()?; }
                let f0_e = f.entity(Reg(0));
                let a0 = f0_e;
                let a1 = r2;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(4, rt::arg_failed("probe::pick", "b", e)))?;
                let r1: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(1), Value::Entity(r1));
                }
                // node 3: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r1)).map_err(|e| rt::at_node(3, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(1)
            }
            1 => {
                // Block 1, from node 6.
                // node 7: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 11: get "p.vec3"
                f.charge()?;
                let r9: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                if !ALL { f.charge_n(3)?; }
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
                // node 10: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r9, r10 as f32);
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
                // node 14: get "p.int"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_n(8)?; }
                // node 13: IntMul
                if ALL { f.charge()?; }
                let r12: i64 = i64::wrapping_mul(r11, r13);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let r28: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 9: FloatMin
                if ALL { f.charge()?; }
                let r5: f64 = rt::float_min(r7, r28);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 15: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 17: Make Quat
                if ALL { f.charge()?; }
                let r20: Quat = rt::quat_make(0.0, r14 as f32, r5 as f32, 0.0);
                if ALL {
                    f.set(Reg(20), Value::Quat(r20));
                }
                // node 16: Break Quat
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
                // node 8: MakeVec3
                if ALL { f.charge()?; }
                let r4: Vec3 = Vec3::new(r5 as f32, r14 as f32, r16 as f32);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 6: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(2, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(3))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 3, from node 18.
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 18.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 18.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 18.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 19.
                // node 23: variable "v0"
                if ALL { f.charge()?; }
                let r24: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(23, e))?;
                if ALL {
                    f.set(Reg(24), Value::Entity(r24));
                }
                // node 24: get "p.entity"
                if ALL { f.charge()?; }
                let r25: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(25), Value::Entity(r25));
                }
                // node 22: call "probe::pick", directly
                f.charge()?;
                let a0 = r24;
                let a1 = r25;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(22, rt::arg_failed("probe::pick", "b", e)))?;
                let r23: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(23), Value::Entity(r23));
                }
                if !ALL { f.charge_n(3)?; }
                // node 21: EntityValid
                if ALL { f.charge()?; }
                let r22: bool = matches!(Value::Entity(r23), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(22), Value::Bool(r22));
                }
                // node 20: BoolNot
                if ALL { f.charge()?; }
                let r21: bool = !r22;
                if ALL {
                    f.set(Reg(21), Value::Bool(r21));
                }
                // node 19: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Bool(r21)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(6)), (2, BlockId(7))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 25.
                // node 26: time
                if ALL { f.charge()?; }
                let r26: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: i64 = f.tick();
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.delay(1, r27, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
