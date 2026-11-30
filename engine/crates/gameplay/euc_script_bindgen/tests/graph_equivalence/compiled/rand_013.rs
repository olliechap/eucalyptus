//! Graph `rand_013` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x3f33ed02f8700914`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_013`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_013", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x3f33ed02f8700914;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::new(0.125, 0.0, 2.0, 2.0)),
            Value::Float(0.0),
            Value::Float(0.001),
            Value::Float(0.0),
            Value::Int(2),
            Value::Int(5),
            Value::Int(7),
            Value::Int(1),
            Value::Int(5000000000),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.0, 2.0, 0.5), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 1.0) }))
        .variable("v2", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .delay(25)
        .gate(32, false)
        .host_items(&["fx.mix", "p.float", "p.int", "p.bool", "p.vec3"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(9)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(11)
        .block(19)
        .delay_block(25, 0, Some(BlockId(7)))
        .block(32)
        .block(32)
        .block(32)
        .block(32)
        .block(33)
        .block(34)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 7.
                // node 7: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r31: f64 = f1_f;
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                // node 7: call "fx.mix"
                if ALL { f.charge()?; }
                let f1_v = f.get(Reg(1));
                let r3: f64 = rt::float_of(&f.host_call_value(0, &[f1_v, Value::Float(r31)], PinType::Float).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                if !ALL { f.charge_over(4, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                // node 10: Break Vec4
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(Vec4::new(0.125, 0.0, 2.0, 2.0).w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 9: FloatMax
                if ALL { f.charge()?; }
                let r4: f64 = rt::float_max(r5, 0.0);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 8: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Float(r4)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(5, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 11.
                // node 15: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 16: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 14: IntMul
                if ALL { f.charge()?; }
                let r11: i64 = i64::wrapping_mul(r13, r15);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 18: get "p.int"
                if ALL { f.charge()?; }
                let r17: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 17: IntMin
                if ALL { f.charge()?; }
                let r16: i64 = i64::min(r13, r17);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 13: IntMin
                if ALL { f.charge()?; }
                let r10: i64 = i64::min(r11, r16);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 12: IntMul
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_mul(r10, r17);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 11: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Int(r9)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 19.
                // node 23: get "p.vec3"
                f.charge()?;
                let r23: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec3(r23));
                }
                // node 24: get "p.int"
                f.charge()?;
                let r24: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                if !ALL { f.charge_n(5)?; }
                // node 22: Int to Float
                if ALL { f.charge()?; }
                let r35: f64 = rt::widen(r24);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                // node 22: Vec3Scale
                if ALL { f.charge()?; }
                let r22: Vec3 = r23 * r35 as f32;
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                // node 21: BreakVec3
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
                // node 20: Lt
                if ALL { f.charge()?; }
                let r18: bool = 0.001 < r21;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 19: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Bool(r18)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 25.
                // node 29: get "p.int"
                if ALL { f.charge()?; }
                let r28: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                if !ALL { f.charge_end(6, BlockId(4))?; }
                // node 28: IntDiv
                if ALL { f.charge()?; }
                let r27: i64 = rt::int_div(5, r28);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                // node 27: IntRem
                if ALL { f.charge()?; }
                let r26: i64 = rt::int_rem(2, r27);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 31: IntAdd
                if ALL { f.charge()?; }
                let r30: i64 = i64::wrapping_add(1, 5000000000);
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 30: IntSub
                if ALL { f.charge()?; }
                let r29: i64 = i64::wrapping_sub(7, r30);
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                // node 26: IntMin
                if ALL { f.charge()?; }
                let r25: i64 = i64::min(r26, r29);
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(0, r25, Some(BlockId(7)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 32.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 32.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 32.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 32.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 33.
                // node 23: get "p.vec3"
                f.charge()?;
                let r23: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec3(r23));
                }
                // node 24: get "p.int"
                f.charge()?;
                let r24: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                if !ALL { f.charge_n(4)?; }
                // node 22: Int to Float
                if ALL { f.charge()?; }
                let r41: f64 = rt::widen(r24);
                if ALL {
                    f.set(Reg(41), Value::Float(r41));
                }
                // node 22: Vec3Scale
                if ALL { f.charge()?; }
                let r22: Vec3 = r23 * r41 as f32;
                if ALL {
                    f.set(Reg(22), Value::Vec3(r22));
                }
                // node 21: BreakVec3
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
                // node 33: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Float(r21)).map_err(|e| rt::at_node(33, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 34.
                // node 34: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(34, e))?;
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
