//! Graph `rand_125` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x97453d80dfa134be`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_125`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_125", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x97453d80dfa134be;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::new(0.0, 10.0, 0.0)),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.125, 0.0, -1.0), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(2.0, 0.5, 1.0) }))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .variable("v3", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.0, 1.0)))
        .gate(19, true)
        .host_items(&["fx.note", "p.float", "p.quat", "p.vec2", "probe::bump", "probe::turn", "probe::place", "p.vec4"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(16)
        .block(19)
        .block(19)
        .block(19)
        .block(19)
        .block(20)
        .block(21)
        .block(23)
        .block(31)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 5.
                // node 9: variable "v3"
                if ALL { f.charge()?; }
                let r8: Vec3 = f.var_as(3, rt::vec3_of).map_err(|e| rt::at_node(9, e))?;
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 10: get "p.float"
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(5)?; }
                // node 8: Vec3Scale
                if ALL { f.charge()?; }
                let r7: Vec3 = r8 * r9 as f32;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 12: variable "v3"
                if ALL { f.charge()?; }
                let r13: Vec3 = f.var_as(3, rt::vec3_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 11: BreakVec3
                if ALL { f.charge()?; }
                let r10: f64 = f64::from(r13.x);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r13.y);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r13.z);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 7: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r7, r12 as f32);
                let r4: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                let r5: f64 = wind.1;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = wind.2;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 15: get "p.quat"
                if ALL { f.charge()?; }
                let r19: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(19), Value::Quat(r19));
                }
                if !ALL { f.charge_n(4)?; }
                // node 14: Break Quat
                if ALL { f.charge()?; }
                let r15: f64 = f64::from(r19.x);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r19.y);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r19.z);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = f64::from(r19.w);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 13: FloatDiv
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r14: f64 = rt::float_div(f0_f, r15);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                // node 6: MakeVec3
                if ALL { f.charge()?; }
                let r3: Vec3 = Vec3::new(r6 as f32, r14 as f32, r9 as f32);
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                // node 5: call "fx.note"
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                f.host_call(0, &[f2_v, Value::Vec3(r3)], None).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 16.
                // node 18: Break Quat
                if ALL { f.charge()?; }
                let r21: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.x);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.y);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.z);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }.w);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 17: Make Vec2
                if ALL { f.charge()?; }
                let r20: Vec2 = Vec2::new(r23 as f32, r24 as f32);
                if ALL {
                    f.set(Reg(20), Value::Vec2(r20));
                }
                // node 16: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Vec2(r20)).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(5))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 5, from node 19.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 19.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 19.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 19.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 20.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(7)), Some(BlockId(8))]) { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                if !ALL { f.charge_n(2)?; }
                // Block 7, from node 21.
                // node 22: FloatRound
                if ALL { f.charge()?; }
                let r26: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 21: call "probe::bump", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r26;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::bump", "tag", e)))?;
                let r25: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 23.
                // node 27: get "p.quat"
                f.charge()?;
                let r31: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(31), Value::Quat(r31));
                }
                if !ALL { f.charge_n(3)?; }
                // node 26: QuatMul
                if ALL { f.charge()?; }
                let r30: Quat = r31 * Quat::IDENTITY;
                if ALL {
                    f.set(Reg(30), Value::Quat(r30));
                }
                // node 25: QuatInverse
                if ALL { f.charge()?; }
                let r29: Quat = r30.inverse();
                if ALL {
                    f.set(Reg(29), Value::Quat(r29));
                }
                // node 30: get "p.vec2"
                if ALL { f.charge()?; }
                let r37: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(37), Value::Vec2(r37));
                }
                if !ALL { f.charge_n(3)?; }
                // node 29: Break Vec2
                if ALL { f.charge()?; }
                let r35: f64 = f64::from(r37.x);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                let r36: f64 = f64::from(r37.y);
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                // node 28: wind
                if ALL { f.charge()?; }
                let wind = f.wind(Vec3::new(0.0, 10.0, 0.0), r36 as f32);
                let r32: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(32), Value::Vec3(r32));
                }
                let r33: f64 = wind.1;
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                let r34: f64 = wind.2;
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 24: call "probe::turn", directly
                if ALL { f.charge()?; }
                let a0 = r29;
                let a1 = r32;
                f.direct_call();
                let r28: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(28), Value::Vec3(r28));
                }
                // node 23: set variable "v3"
                f.charge()?;
                f.store_var(3, Value::Vec3(r28)).map_err(|e| rt::at_node(23, e))?;
                if !ALL { f.charge_over(4, &[(1, BlockId(8))])?; }
                // node 23: Copy
                if ALL { f.charge()?; }
                let r27: Vec3 = r28;
                if ALL {
                    f.set(Reg(27), Value::Vec3(r27));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 31.
                // node 33: variable "v0"
                if ALL { f.charge()?; }
                let r40: Transform = f.var_as(0, rt::transform_of).map_err(|e| rt::at_node(33, e))?;
                if ALL {
                    f.set(Reg(40), Value::Transform(r40));
                }
                // node 36: get "p.vec2"
                if ALL { f.charge()?; }
                let r43: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(36, e))?);
                if ALL {
                    f.set(Reg(43), Value::Vec2(r43));
                }
                // node 37: get "p.vec2"
                f.charge()?;
                let r44: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(44), Value::Vec2(r44));
                }
                if !ALL { f.charge_n(2)?; }
                // node 35: Vec2Add
                if ALL { f.charge()?; }
                let r42: Vec2 = r43 + r44;
                if ALL {
                    f.set(Reg(42), Value::Vec2(r42));
                }
                // node 38: get "p.vec2"
                if ALL { f.charge()?; }
                let r45: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(45), Value::Vec2(r45));
                }
                if !ALL { f.charge_n(2)?; }
                // node 34: Vec2Sub
                if ALL { f.charge()?; }
                let r41: Vec2 = r42 - r45;
                if ALL {
                    f.set(Reg(41), Value::Vec2(r41));
                }
                // node 39: get "p.vec4"
                if ALL { f.charge()?; }
                let r46: Vec4 = rt::vec4_of(&f.host_value(7, PinType::Vec4).map_err(|e| rt::at_node(39, e))?);
                if ALL {
                    f.set(Reg(46), Value::Vec4(r46));
                }
                // node 40: get "p.float"
                f.charge()?;
                let r47: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(40, e))?);
                if ALL {
                    f.set(Reg(47), Value::Float(r47));
                }
                // node 32: call "probe::place", directly
                f.charge()?;
                let a0 = r40;
                let a1 = r41;
                let a2 = r46;
                let a3 = r47;
                f.direct_call();
                let r39: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(39), Value::Transform(r39));
                }
                // node 31: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Transform(r39)).map_err(|e| rt::at_node(31, e))?;
                if !ALL { f.charge_end(2, BlockId(9))?; }
                // node 31: Copy
                if ALL { f.charge()?; }
                let r38: Transform = r39;
                if ALL {
                    f.set(Reg(38), Value::Transform(r38));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
