//! Graph `rand_165` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xda2027872932b5ef`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_165`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_165", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xda2027872932b5ef;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(9223372036854775807),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(100.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(13),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .variable("v1", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v2", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 0.125, 0.125, -3.25)))
        .delay(9)
        .do_once(19, false)
        .gate(21, true)
        .do_once(24, true)
        .host_items(&["probe::id", "p.int", "fx.fail", "fx.note", "probe::pick", "p.entity", "probe::turn", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(5)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(13)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(7, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(8)
        .delay_block(9, 0, None)
        .block(18)
        .block(19)
        .block(19)
        .block(20)
        .block(21)
        .block(21)
        .block(21)
        .block(21)
        .block(22)
        .block(24)
        .block(24)
        .block(25)
        .block(27)
        .block(36)
        .block(37)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 8.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(1)), Some(BlockId(2)), Some(BlockId(3))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 9.
                // node 13: get "p.int"
                f.charge()?;
                let r7: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_n(8)?; }
                // node 12: IntSub
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_sub(r7, 0);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 11: IntDiv
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_div(9223372036854775807, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 16: variable "v2"
                if ALL { f.charge()?; }
                let r13: Vec4 = f.var_as(2, rt::vec4_of).map_err(|e| rt::at_node(16, e))?;
                if ALL {
                    f.set(Reg(13), Value::Vec4(r13));
                }
                // node 15: Break Vec4
                if ALL { f.charge()?; }
                let r9: f64 = f64::from(r13.x);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r13.y);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r13.z);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r13.w);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 17: Int to Float
                if ALL { f.charge()?; }
                let r38: f64 = rt::widen(r5);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 17: FloatNeg
                if ALL { f.charge()?; }
                let r14: f64 = -r38;
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 14: Lt
                if ALL { f.charge()?; }
                let r8: bool = r12 < r14;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 10: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r8;
                f.direct_call();
                let r4: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(1));
                f.charge()?;
                match f.delay(0, r4, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 18.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.sequence_first(&[None, None]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 19.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(1, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 19.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.do_once(1, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 20.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(9)), None]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 21.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(2, GateAction::Enter, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 21.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(2, GateAction::Open, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 21.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(2, GateAction::Close, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 21.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(2, GateAction::Toggle, Some(BlockId(10)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                if !ALL { f.charge_n(2)?; }
                // Block 10, from node 22.
                // node 23: FloatRound
                if ALL { f.charge()?; }
                let r16: i64 = rt::round_to_int(100.0);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 22: call "fx.fail"
                if ALL { f.charge()?; }
                let r15: i64 = rt::int_of(&f.host_call_value(2, &[Value::Int(r16)], PinType::Int).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(10)), (1, BlockId(12))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 12, from node 24.
                f.end_block(BlockId(12));
                if ALL { f.charge()?; }
                match f.do_once(3, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 24.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.do_once(3, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                if !ALL { f.charge_n(2)?; }
                // Block 13, from node 25.
                // node 26: EntityValid
                if ALL { f.charge()?; }
                let r18: bool = matches!(Value::Entity(None), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 25: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Bool(r18)).map_err(|e| rt::at_node(25, e))?;
                if !ALL { f.charge_over(6, &[(1, BlockId(13))])?; }
                // node 25: Copy
                if ALL { f.charge()?; }
                let r17: bool = r18;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                f.end_block(BlockId(13));
                if ALL { f.charge()?; }
                // Block 14, from node 27.
                // node 30: FloatFloor
                if ALL { f.charge()?; }
                let r22: i64 = rt::floor_to_int(0.0);
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 31: time
                if ALL { f.charge()?; }
                let r23: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: i64 = f.tick();
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 29: IntDiv
                if ALL { f.charge()?; }
                let r21: i64 = rt::int_div(r22, r24);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 34: get "p.int"
                if ALL { f.charge()?; }
                let r27: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                // node 35: get "p.int"
                f.charge()?;
                let r28: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(35, e))?);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                if !ALL { f.charge_n(4)?; }
                // node 33: IntSub
                if ALL { f.charge()?; }
                let r26: i64 = i64::wrapping_sub(r27, r28);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 32: IntMin
                if ALL { f.charge()?; }
                let r25: i64 = i64::min(13, r26);
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                // node 28: IntAdd
                if ALL { f.charge()?; }
                let r20: i64 = i64::wrapping_add(r21, r25);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 27: call "fx.fail"
                if ALL { f.charge()?; }
                let r19: i64 = rt::int_of(&f.host_call_value(2, &[Value::Int(r20)], PinType::Int).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(14)), (1, BlockId(15))])?; }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                // Block 15, from node 36.
                f.end_block(BlockId(15));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(16)), None, None]) { Some(next) => next, None => return Ok(None) }
            }
            16 => {
                // Block 16, from node 37.
                // node 39: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let f2_e = f.entity(Reg(2));
                let a1 = f2_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(39, rt::arg_failed("probe::pick", "b", e)))?;
                let r30: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(30), Value::Entity(r30));
                }
                // node 40: get "p.entity"
                f.charge()?;
                let r31: Option<Entity> = rt::entity_of(&f.host_value(5, PinType::Entity).map_err(|e| rt::at_node(40, e))?);
                if ALL {
                    f.set(Reg(31), Value::Entity(r31));
                }
                // node 38: call "probe::pick", directly
                f.charge()?;
                let a0 = r30;
                let a1 = r31;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(38, rt::arg_failed("probe::pick", "b", e)))?;
                let r29: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(29), Value::Entity(r29));
                }
                if !ALL { f.charge_n(2)?; }
                // node 43: variable "v1"
                if ALL { f.charge()?; }
                let r34: Quat = f.var_as(1, rt::quat_of).map_err(|e| rt::at_node(43, e))?;
                if ALL {
                    f.set(Reg(34), Value::Quat(r34));
                }
                // node 44: get "p.vec3"
                if ALL { f.charge()?; }
                let r35: Vec3 = rt::vec3_of(&f.host_value(7, PinType::Vec3).map_err(|e| rt::at_node(44, e))?);
                if ALL {
                    f.set(Reg(35), Value::Vec3(r35));
                }
                // node 42: call "probe::turn", directly
                f.charge()?;
                let a0 = r34;
                let a1 = r35;
                f.direct_call();
                let r33: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(33), Value::Vec3(r33));
                }
                if !ALL { f.charge_n(2)?; }
                // node 41: Vec3Sub
                if ALL { f.charge()?; }
                let r32: Vec3 = r33 - r33;
                if ALL {
                    f.set(Reg(32), Value::Vec3(r32));
                }
                // node 37: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(3, &[Value::Entity(r29), Value::Vec3(r32)], None).map_err(|e| rt::at_node(37, e))?;
                f.end_block(BlockId(16));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
