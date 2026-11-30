//! Graph `rand_052` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb7fc571870bf81fe`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_052`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_052", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb7fc571870bf81fe;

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
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(true),
            Value::Vec3(Vec3::new(-3.25, -1.0, 10.0)),
            Value::Int(5000000000),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .variable("v1", PinType::Int, Value::Int(0))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-3.25, 2.0, 2.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 0.5, 0.5) }))
        .variable("v3", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .host_items(&["probe::tag", "p.entity", "p.float", "probe::weigh", "fx.mix", "p.vec3", "p.int", "probe::twice", "probe::ratio", "p.bool"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(5)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(10)
        .block(11)
        .block(12)
        .block(18)
        .block(27)
        .block(31)
        .block(32)
        .block(38)
        .block(44)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 7: get "p.entity"
                f.charge()?;
                let r4: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                if !ALL { f.charge_n(3)?; }
                // node 9: variable "v0"
                if ALL { f.charge()?; }
                let r6: bool = f.var_as(0, rt::bool_of).map_err(|e| rt::at_node(9, e))?;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 8: BoolXor
                if ALL { f.charge()?; }
                let r5: bool = true ^ r6;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 6: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r5;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::tag", "e", e)))?;
                let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 10.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(2)), Some(BlockId(3)), Some(BlockId(4))]) { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 11.
                // node 11: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(5)?; }
                // Block 3, from node 12.
                // node 16: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 17: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 15: FloatAdd
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_add(r10, r12);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 14: FloatNeg
                if ALL { f.charge()?; }
                let r8: f64 = -r9;
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 13: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r8;
                let f1_i = f.int(Reg(1));
                let a1 = f1_i;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::weigh", "y", e)))?;
                let r7: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 12: set "p.float"
                f.charge()?;
                f.host_set(2, Value::Float(r7)).map_err(|e| rt::at_node(12, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                if !ALL { f.charge_n(4)?; }
                // Block 4, from node 18.
                // node 16: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 19: IntAdd
                if ALL { f.charge()?; }
                let r15: i64 = i64::wrapping_add(r11, r11);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 23: variable "v3"
                if ALL { f.charge()?; }
                let r19: Quat = f.var_as(3, rt::quat_of).map_err(|e| rt::at_node(23, e))?;
                if ALL {
                    f.set(Reg(19), Value::Quat(r19));
                }
                // node 24: get "p.vec3"
                if ALL { f.charge()?; }
                let r20: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                if !ALL { f.charge_n(6)?; }
                // node 22: QuatRotate
                if ALL { f.charge()?; }
                let r18: Vec3 = r19.rotate(r20);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 26: variable "v3"
                if ALL { f.charge()?; }
                let r22: Quat = f.var_as(3, rt::quat_of).map_err(|e| rt::at_node(26, e))?;
                if ALL {
                    f.set(Reg(22), Value::Quat(r22));
                }
                // node 25: QuatToEuler
                if ALL { f.charge()?; }
                let r21: Vec3 = rt::quat_to_euler(r22);
                if ALL {
                    f.set(Reg(21), Value::Vec3(r21));
                }
                // node 21: Vec3Sub
                if ALL { f.charge()?; }
                let r17: Vec3 = r18 - r21;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 20: Vec3Dot
                if ALL { f.charge()?; }
                let r16: f64 = f64::from(Vec3::new(-3.25, -1.0, 10.0).dot(r17));
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 18: call "fx.mix"
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_of(&f.host_call_value(4, &[Value::Int(r15), Value::Float(r16)], PinType::Float).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                if !ALL { f.charge_n(4)?; }
                // Block 5, from node 27.
                // node 29: variable "v1"
                if ALL { f.charge()?; }
                let r24: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(29, e))?;
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 30: time
                if ALL { f.charge()?; }
                let r25: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: i64 = f.tick();
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 28: IntMul
                if ALL { f.charge()?; }
                let r23: i64 = i64::wrapping_mul(r24, r26);
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 27: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Int(r23)).map_err(|e| rt::at_node(27, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 31.
                // node 31: call "probe::twice"
                if ALL { f.charge()?; }
                let r27: i64 = rt::int_of(&f.host_call_value(7, &[], PinType::Int).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(27), Value::Int(r27));
                }
                if !ALL { f.charge_over(6, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 32.
                // node 36: variable "v1"
                if ALL { f.charge()?; }
                let r31: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(36, e))?;
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 37: time
                if ALL { f.charge()?; }
                let r32: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                let r33: i64 = f.tick();
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                // node 35: IntDiv
                if ALL { f.charge()?; }
                let r30: i64 = rt::int_div(r31, r33);
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 34: IntSub
                if ALL { f.charge()?; }
                let r29: i64 = i64::wrapping_sub(r30, 5000000000);
                if ALL {
                    f.set(Reg(29), Value::Int(r29));
                }
                // node 33: call "probe::ratio", directly
                if ALL { f.charge()?; }
                let a0 = r29;
                let a1 = r27;
                f.direct_call();
                let r28: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(33, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 32: set "p.float"
                f.charge()?;
                f.host_set(2, Value::Float(r28)).map_err(|e| rt::at_node(32, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 38.
                // node 23: variable "v3"
                if ALL { f.charge()?; }
                let r19: Quat = f.var_as(3, rt::quat_of).map_err(|e| rt::at_node(23, e))?;
                if ALL {
                    f.set(Reg(19), Value::Quat(r19));
                }
                // node 24: get "p.vec3"
                if ALL { f.charge()?; }
                let r20: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                if !ALL { f.charge_n(5)?; }
                // node 22: QuatRotate
                if ALL { f.charge()?; }
                let r18: Vec3 = r19.rotate(r20);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 26: variable "v3"
                if ALL { f.charge()?; }
                let r22: Quat = f.var_as(3, rt::quat_of).map_err(|e| rt::at_node(26, e))?;
                if ALL {
                    f.set(Reg(22), Value::Quat(r22));
                }
                // node 25: QuatToEuler
                if ALL { f.charge()?; }
                let r21: Vec3 = rt::quat_to_euler(r22);
                if ALL {
                    f.set(Reg(21), Value::Vec3(r21));
                }
                // node 21: Vec3Sub
                if ALL { f.charge()?; }
                let r17: Vec3 = r18 - r21;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 42: get "p.vec3"
                if ALL { f.charge()?; }
                let r39: Vec3 = rt::vec3_of(&f.host_value(5, PinType::Vec3).map_err(|e| rt::at_node(42, e))?);
                if ALL {
                    f.set(Reg(39), Value::Vec3(r39));
                }
                if !ALL { f.charge_n(13)?; }
                // node 41: Vec3Sub
                if ALL { f.charge()?; }
                let r38: Vec3 = r17 - r39;
                if ALL {
                    f.set(Reg(38), Value::Vec3(r38));
                }
                // node 40: BreakVec3
                if ALL { f.charge()?; }
                let r35: f64 = f64::from(r38.x);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                let r36: f64 = f64::from(r38.y);
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                let r37: f64 = f64::from(r38.z);
                if ALL {
                    f.set(Reg(37), Value::Float(r37));
                }
                // node 36: variable "v1"
                if ALL { f.charge()?; }
                let r31: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(36, e))?;
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 37: time
                if ALL { f.charge()?; }
                let r32: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                let r33: i64 = f.tick();
                if ALL {
                    f.set(Reg(33), Value::Int(r33));
                }
                // node 35: IntDiv
                if ALL { f.charge()?; }
                let r30: i64 = rt::int_div(r31, r33);
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 43: Int to Float
                if ALL { f.charge()?; }
                let r47: f64 = rt::widen(r30);
                if ALL {
                    f.set(Reg(47), Value::Float(r47));
                }
                // node 30: time
                if ALL { f.charge()?; }
                let r25: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                let r26: i64 = f.tick();
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 43: Int to Float
                if ALL { f.charge()?; }
                let r48: f64 = rt::widen(r26);
                if ALL {
                    f.set(Reg(48), Value::Float(r48));
                }
                // node 16: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 17: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 15: FloatAdd
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_add(r10, r12);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 14: FloatNeg
                if ALL { f.charge()?; }
                let r8: f64 = -r9;
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 13: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r8;
                let f1_i = f.int(Reg(1));
                let a1 = f1_i;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::weigh", "y", e)))?;
                let r7: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_end(3, BlockId(8))?; }
                // node 43: FloatLerp
                if ALL { f.charge()?; }
                let r40: f64 = rt::float_lerp(r47, r48, r7);
                if ALL {
                    f.set(Reg(40), Value::Float(r40));
                }
                // node 39: Eq
                if ALL { f.charge()?; }
                let r34: bool = r37 == r40;
                if ALL {
                    f.set(Reg(34), Value::Bool(r34));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                if r34 { BlockId(9) } else { return Ok(None) }
            }
            9 => {
                // Block 9, from node 44.
                // node 45: get "p.entity"
                f.charge()?;
                let r42: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(45, e))?);
                if ALL {
                    f.set(Reg(42), Value::Entity(r42));
                }
                // node 46: get "p.bool"
                f.charge()?;
                let r43: bool = rt::bool_of(&f.host_value(9, PinType::Bool).map_err(|e| rt::at_node(46, e))?);
                if ALL {
                    f.set(Reg(43), Value::Bool(r43));
                }
                // node 44: call "probe::tag", directly
                f.charge()?;
                let a0 = r42;
                let a1 = r43;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(44, rt::arg_failed("probe::tag", "e", e)))?;
                let r41: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(41), Value::Entity(r41));
                }
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
