//! Graph `rand_074` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5b86b05967026f06`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_074`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_074", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5b86b05967026f06;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Float(0.0),
            Value::Int(2),
            Value::Vec4(Vec4::new(-3.25, 0.0, -1.0, -3.25)),
            Value::Int(65536),
            Value::Int(65536),
            Value::Vec4(Vec4::new(-3.25, 0.0, -1.0, -3.25)),
            Value::Float(2.25),
            Value::Int(0),
        ])
        .variable("v0", PinType::Int, Value::Int(9223372036854775807))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v3", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .host_items(&["p.quat", "p.vec3", "probe::ratio", "probe::scaled", "p.vec4", "fx.mix", "probe::bump", "probe::twice"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(3)])
        .block(5)
        .block(15)
        .block(28)
        .block(39)
        .block(40)
        .block(42)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(5)?; }
            // Block 0, from node 5.
            // node 7: variable "v2"
            if ALL { f.charge()?; }
            let r5: Quat = f.var_as(2, rt::quat_of).map_err(|e| rt::at_node(7, e))?;
            if ALL {
                f.set(Reg(5), Value::Quat(r5));
            }
            // node 10: variable "v1"
            if ALL { f.charge()?; }
            let r8: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(10, e))?;
            if ALL {
                f.set(Reg(8), Value::Vec3(r8));
            }
            // node 11: time
            if ALL { f.charge()?; }
            let r9: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: i64 = f.tick();
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            // node 9: QuatFromAxisAngle
            if ALL { f.charge()?; }
            let r7: Quat = rt::quat_from_axis_angle(r8, r9 as f32);
            if ALL {
                f.set(Reg(7), Value::Quat(r7));
            }
            // node 13: get "p.vec3"
            if ALL { f.charge()?; }
            let r12: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            if !ALL { f.charge_n(7)?; }
            // node 12: QuatFromEuler
            if ALL { f.charge()?; }
            let r11: Quat = rt::quat_from_euler(r12);
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            // node 8: Int to Float
            if ALL { f.charge()?; }
            let f1_f = f.float(Reg(1));
            let r53: f64 = f1_f;
            if ALL {
                f.set(Reg(53), Value::Float(r53));
            }
            // node 8: QuatSlerp
            if ALL { f.charge()?; }
            let r6: Quat = r7.slerp(r11, r53 as f32);
            if ALL {
                f.set(Reg(6), Value::Quat(r6));
            }
            // node 14: Int to Float
            if ALL { f.charge()?; }
            let r55: f64 = rt::widen(r10);
            if ALL {
                f.set(Reg(55), Value::Float(r55));
            }
            // node 14: FloatAdd
            if ALL { f.charge()?; }
            let r13: f64 = rt::float_add(-0.0, r55);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            // node 6: QuatSlerp
            if ALL { f.charge()?; }
            let r4: Quat = r5.slerp(r6, r13 as f32);
            if ALL {
                f.set(Reg(4), Value::Quat(r4));
            }
            // node 5: set "p.quat"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Quat(r4)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 15.
            // node 18: variable "v0"
            if ALL { f.charge()?; }
            let r17: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(18, e))?;
            if ALL {
                f.set(Reg(17), Value::Int(r17));
            }
            // node 17: call "probe::ratio", directly
            if ALL { f.charge()?; }
            let a0 = r17;
            let a1 = 2;
            f.direct_call();
            let r16: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(17, rt::failed("probe::ratio", e)))?;
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            if !ALL { f.charge_n(3)?; }
            // node 21: time
            if ALL { f.charge()?; }
            let r20: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: i64 = f.tick();
            if ALL {
                f.set(Reg(21), Value::Int(r21));
            }
            // node 20: FloatRound
            if ALL { f.charge()?; }
            let r19: i64 = rt::round_to_int(r20);
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 23: get "p.vec4"
            if ALL { f.charge()?; }
            let r26: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(23, e))?);
            if ALL {
                f.set(Reg(26), Value::Vec4(r26));
            }
            if !ALL { f.charge_n(2)?; }
            // node 22: Break Vec4
            if ALL { f.charge()?; }
            let r22: f64 = f64::from(r26.x);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(r26.y);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: f64 = f64::from(r26.z);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r26.w);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 19: call "probe::scaled", directly
            if ALL { f.charge()?; }
            let a0 = r19;
            let a1 = r24;
            let cx = f.direct_call();
            let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::scaled", "n", e)))?;
            let a1 = a1 as f32;
            let r18: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 26: get "p.vec4"
            f.charge()?;
            let r32: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(26, e))?);
            if ALL {
                f.set(Reg(32), Value::Vec4(r32));
            }
            if !ALL { f.charge_n(4)?; }
            // node 25: Vec4Add
            if ALL { f.charge()?; }
            let r31: Vec4 = r32 + Vec4::new(-3.25, 0.0, -1.0, -3.25);
            if ALL {
                f.set(Reg(31), Value::Vec4(r31));
            }
            // node 24: Break Vec4
            if ALL { f.charge()?; }
            let r27: f64 = f64::from(r31.x);
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            let r28: f64 = f64::from(r31.y);
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            let r29: f64 = f64::from(r31.z);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            let r30: f64 = f64::from(r31.w);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 11: time
            if ALL { f.charge()?; }
            let r9: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            let r10: i64 = f.tick();
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            // node 27: call "probe::ratio", directly
            if ALL { f.charge()?; }
            let a0 = r17;
            let a1 = r10;
            f.direct_call();
            let r33: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(27, rt::failed("probe::ratio", e)))?;
            if ALL {
                f.set(Reg(33), Value::Float(r33));
            }
            if !ALL { f.charge_n(2)?; }
            // node 16: Make Quat
            if ALL { f.charge()?; }
            let r15: Quat = rt::quat_make(r16 as f32, r18 as f32, r29 as f32, r33 as f32);
            if ALL {
                f.set(Reg(15), Value::Quat(r15));
            }
            // node 15: set variable "v2"
            if ALL { f.charge()?; }
            f.store_var(2, Value::Quat(r15)).map_err(|e| rt::at_node(15, e))?;
            if !ALL { f.charge_over(6, &[(1, BlockId(1))])?; }
            // node 15: Copy
            if ALL { f.charge()?; }
            let r14: Quat = r15;
            if ALL {
                f.set(Reg(14), Value::Quat(r14));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 28.
            // node 30: IntSub
            if ALL { f.charge()?; }
            let r36: i64 = i64::wrapping_sub(65536, 65536);
            if ALL {
                f.set(Reg(36), Value::Int(r36));
            }
            // node 31: variable "v0"
            if ALL { f.charge()?; }
            let r37: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(31, e))?;
            if ALL {
                f.set(Reg(37), Value::Int(r37));
            }
            // node 29: IntMin
            if ALL { f.charge()?; }
            let r35: i64 = i64::min(r36, r37);
            if ALL {
                f.set(Reg(35), Value::Int(r35));
            }
            // node 13: get "p.vec3"
            if ALL { f.charge()?; }
            let r12: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(12), Value::Vec3(r12));
            }
            // node 35: get "p.vec3"
            f.charge()?;
            let r43: Vec3 = rt::vec3_of(&f.host_value(1, PinType::Vec3).map_err(|e| rt::at_node(35, e))?);
            if ALL {
                f.set(Reg(43), Value::Vec3(r43));
            }
            if !ALL { f.charge_n(2)?; }
            // node 34: Vec3Add
            if ALL { f.charge()?; }
            let r42: Vec3 = r12 + r43;
            if ALL {
                f.set(Reg(42), Value::Vec3(r42));
            }
            // node 26: get "p.vec4"
            if ALL { f.charge()?; }
            let r32: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(26, e))?);
            if ALL {
                f.set(Reg(32), Value::Vec4(r32));
            }
            if !ALL { f.charge_n(4)?; }
            // node 25: Vec4Add
            if ALL { f.charge()?; }
            let r31: Vec4 = r32 + Vec4::new(-3.25, 0.0, -1.0, -3.25);
            if ALL {
                f.set(Reg(31), Value::Vec4(r31));
            }
            // node 24: Break Vec4
            if ALL { f.charge()?; }
            let r27: f64 = f64::from(r31.x);
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            let r28: f64 = f64::from(r31.y);
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            let r29: f64 = f64::from(r31.z);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            let r30: f64 = f64::from(r31.w);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 33: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r42, r28 as f32);
            let r39: Vec3 = wind.0;
            if ALL {
                f.set(Reg(39), Value::Vec3(r39));
            }
            let r40: f64 = wind.1;
            if ALL {
                f.set(Reg(40), Value::Float(r40));
            }
            let r41: f64 = wind.2;
            if ALL {
                f.set(Reg(41), Value::Float(r41));
            }
            // node 38: get "p.quat"
            if ALL { f.charge()?; }
            let r49: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(38, e))?);
            if ALL {
                f.set(Reg(49), Value::Quat(r49));
            }
            if !ALL { f.charge_n(4)?; }
            // node 37: Break Quat
            if ALL { f.charge()?; }
            let r45: f64 = f64::from(r49.x);
            if ALL {
                f.set(Reg(45), Value::Float(r45));
            }
            let r46: f64 = f64::from(r49.y);
            if ALL {
                f.set(Reg(46), Value::Float(r46));
            }
            let r47: f64 = f64::from(r49.z);
            if ALL {
                f.set(Reg(47), Value::Float(r47));
            }
            let r48: f64 = f64::from(r49.w);
            if ALL {
                f.set(Reg(48), Value::Float(r48));
            }
            // node 36: FloatSub
            if ALL { f.charge()?; }
            let r44: f64 = rt::float_sub(r29, r47);
            if ALL {
                f.set(Reg(44), Value::Float(r44));
            }
            // node 32: FloatClamp
            if ALL { f.charge()?; }
            let r38: f64 = rt::float_clamp(r40, 2.25, r44);
            if ALL {
                f.set(Reg(38), Value::Float(r38));
            }
            // node 28: call "fx.mix"
            if ALL { f.charge()?; }
            let r34: f64 = rt::float_of(&f.host_call_value(5, &[Value::Int(r35), Value::Float(r38)], PinType::Float).map_err(|e| rt::at_node(28, e))?);
            if ALL {
                f.set(Reg(34), Value::Float(r34));
            }
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 39.
            // node 39: emit "e2"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(39, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 40.
            // node 41: variable "v0"
            if ALL { f.charge()?; }
            let r51: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(41, e))?;
            if ALL {
                f.set(Reg(51), Value::Int(r51));
            }
            // node 40: call "probe::bump", directly
            if ALL { f.charge()?; }
            let a0 = r51;
            let a1 = 0;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(40, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(40, rt::arg_failed("probe::bump", "tag", e)))?;
            let r50: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(50), Value::Int(r50));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 42.
            // node 42: call "probe::twice"
            if ALL { f.charge()?; }
            let r52: i64 = rt::int_of(&f.host_call_value(7, &[], PinType::Int).map_err(|e| rt::at_node(42, e))?);
            if ALL {
                f.set(Reg(52), Value::Int(r52));
            }
            f.end_block(BlockId(5));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
