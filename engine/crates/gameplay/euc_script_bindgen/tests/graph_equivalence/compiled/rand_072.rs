//! Graph `rand_072` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc03b0c4f56d46ca1`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_072`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_072", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc03b0c4f56d46ca1;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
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
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Vec4(Vec4::new(0.5, -3.25, -1.0, -3.25)),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-1.0, -1.0, -3.25)))
        .variable("v2", PinType::Float, Value::Float(-1.0))
        .do_once(6, true)
        .gate(7, true)
        .delay(15)
        .delay(27)
        .host_items(&["probe::tag", "probe::pick", "p.quat", "p.vec3", "p.int", "fx.wrong", "probe::id", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(1)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(7)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(9)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(6)
        .block(6)
        .block(7)
        .block(7)
        .block(7)
        .block(7)
        .block(8)
        .delay_block(15, 2, Some(BlockId(8)))
        .block(24)
        .block(26)
        .delay_block(27, 3, Some(BlockId(11)))
        .block(35)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 6.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 7.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 7.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 7.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 7.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 8.
                // node 9: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let f3_e = f.entity(Reg(3));
                let a1 = f3_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
                let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                // node 12: get "p.quat"
                f.charge()?;
                let r11: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(11), Value::Quat(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 11: Break Quat
                if ALL { f.charge()?; }
                let r7: f64 = f64::from(r11.x);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r11.y);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r11.z);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r11.w);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                // node 14: get "p.vec3"
                if ALL { f.charge()?; }
                let r15: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                if !ALL { f.charge_n(3)?; }
                // node 13: BreakVec3
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r15.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(r15.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r15.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 10: Ge
                if ALL { f.charge()?; }
                let r6: bool = r9 >= r14;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 8: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r6;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(8, rt::arg_failed("probe::tag", "e", e)))?;
                let r4: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                if !ALL { f.charge_n(5)?; }
                // Block 7, from node 15.
                // node 19: variable "v2"
                if ALL { f.charge()?; }
                let r19: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(19, e))?;
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 18: FloatRound
                if ALL { f.charge()?; }
                let r18: i64 = rt::round_to_int(r19);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 17: IntMul
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r17: i64 = i64::wrapping_mul(r18, f1_i);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 22: time
                if ALL { f.charge()?; }
                let r22: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: i64 = f.tick();
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 23: get "p.int"
                if ALL { f.charge()?; }
                let r24: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                if !ALL { f.charge_end(4, BlockId(7))?; }
                // node 21: IntMul
                if ALL { f.charge()?; }
                let r21: i64 = i64::wrapping_mul(r23, r24);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 20: IntDiv
                if ALL { f.charge()?; }
                let r20: i64 = rt::int_div(0, r21);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 16: IntMul
                if ALL { f.charge()?; }
                let r16: i64 = i64::wrapping_mul(r17, r20);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.delay(2, r16, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                if !ALL { f.charge_n(2)?; }
                // Block 8, from node 24.
                // node 25: Vec4Length
                if ALL { f.charge()?; }
                let r26: f64 = f64::from(Vec4::new(0.5, -3.25, -1.0, -3.25).length());
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                // node 24: call "fx.wrong"
                if ALL { f.charge()?; }
                let r25: f64 = rt::float_of(&f.host_call_value(5, &[Value::Float(r26)], PinType::Float).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            9 => {
                // Block 9, from node 26.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.sequence_first(&[None, Some(BlockId(10))]) { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                if !ALL { f.charge_n(2)?; }
                // Block 10, from node 27.
                // node 22: time
                if ALL { f.charge()?; }
                let r22: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: i64 = f.tick();
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 23: get "p.int"
                if ALL { f.charge()?; }
                let r24: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                if !ALL { f.charge_n(4)?; }
                // node 21: IntMul
                if ALL { f.charge()?; }
                let r21: i64 = i64::wrapping_mul(r23, r24);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 20: IntDiv
                if ALL { f.charge()?; }
                let r20: i64 = rt::int_div(0, r21);
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 31: time
                if ALL { f.charge()?; }
                let r30: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                let r31: i64 = f.tick();
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 32: get "p.int"
                if ALL { f.charge()?; }
                let r32: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(32), Value::Int(r32));
                }
                if !ALL { f.charge_n(2)?; }
                // node 30: IntSub
                if ALL { f.charge()?; }
                let r29: i64 = i64::wrapping_sub(r31, r32);
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                // node 34: get "p.int"
                if ALL { f.charge()?; }
                let r34: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                if !ALL { f.charge_end(4, BlockId(10))?; }
                // node 33: IntSub
                if ALL { f.charge()?; }
                let r33: i64 = i64::wrapping_sub(r20, r34);
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                // node 29: IntSub
                if ALL { f.charge()?; }
                let r28: i64 = i64::wrapping_sub(r29, r33);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                // node 28: IntDiv
                if ALL { f.charge()?; }
                let r27: i64 = rt::int_div(r20, r28);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.delay(3, r27, Some(BlockId(11)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                if !ALL { f.charge_n(2)?; }
                // Block 11, from node 35.
                // node 39: time
                if ALL { f.charge()?; }
                let r38: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                let r39: i64 = f.tick();
                if ALL {
                    f.set(Reg(39), Value::Int(r39));
                }
                // node 40: get "p.bool"
                if ALL { f.charge()?; }
                let r40: bool = rt::bool_of(&f.host_value(7, PinType::Bool).map_err(|e| rt::at_node(40, e))?);
                if ALL {
                    f.set(Reg(40), Value::Bool(r40));
                }
                // node 38: call "probe::id", directly
                f.charge()?;
                let a0 = r39;
                let a1 = r40;
                f.direct_call();
                let r37: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(37), Value::Int(r37));
                }
                if !ALL { f.charge_n(2)?; }
                // node 37: IntDiv
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r36: i64 = rt::int_div(r37, f1_i);
                if ALL {
                    f.set(Reg(36), Value::Int(r36));
                }
                // node 34: get "p.int"
                if ALL { f.charge()?; }
                let r34: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(34), Value::Int(r34));
                }
                if !ALL { f.charge_n(2)?; }
                // node 36: IntDiv
                if ALL { f.charge()?; }
                let r35: i64 = rt::int_div(r36, r34);
                if ALL {
                    f.set(Reg(35), Value::Int(r35));
                }
                // node 35: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Int(r35)).map_err(|e| rt::at_node(35, e))?;
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
