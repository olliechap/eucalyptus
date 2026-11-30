//! Graph `rand_060` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x40ff49843497856e`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_060`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_060", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x40ff49843497856e;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(5),
            Value::Int(-1),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .delay(7)
        .gate(33, false)
        .host_items(&["p.float", "p.entity", "probe::bump", "p.vec3", "probe::id", "p.vec2", "fx.note", "probe::pick", "p.vec4"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(2)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(4)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(12)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .delay_block(7, 0, Some(BlockId(1)))
        .block(8)
        .block(9)
        .block(10)
        .block(17)
        .block(18)
        .block(29)
        .block(33)
        .block(33)
        .block(33)
        .block(33)
        .block(34)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: set "p.float"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                f.host_set(0, f0_v).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(1)
            }
            1 => {
                // Block 1, from node 7.
                f.end_block(BlockId(1));
                f.charge()?;
                let f1_i = f.int(Reg(1));
                match f.delay(0, f1_i, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 8.
                // node 8: set "p.entity"
                f.charge()?;
                let f2_v = f.get(Reg(2));
                f.host_set(1, f2_v).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 9.
                // node 9: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = 0;
                let f1_i = f.int(Reg(1));
                let a1 = f1_i;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::bump", "tag", e)))?;
                let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                f.set(Reg(3), Value::Int(r3));
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 10.
                // node 13: get "p.float"
                f.charge()?;
                let r6: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                if !ALL { f.charge_n(8)?; }
                // node 14: IntMax
                if ALL { f.charge()?; }
                let f3_i = f.int(Reg(3));
                let f1_i = f.int(Reg(1));
                let r7: i64 = i64::max(f3_i, f1_i);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let r39: f64 = rt::widen(r7);
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r40: f64 = f1_f;
                if ALL {
                    f.set(Reg(40), Value::Float(r40));
                }
                // node 16: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 15: FloatAbs
                if ALL { f.charge()?; }
                let r8: f64 = f64::abs(r9);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 12: Make Quat
                if ALL { f.charge()?; }
                let r5: Quat = rt::quat_make(r6 as f32, r39 as f32, r40 as f32, r8 as f32);
                if ALL {
                    f.set(Reg(5), Value::Quat(r5));
                }
                // node 11: QuatToEuler
                if ALL { f.charge()?; }
                let r4: Vec3 = rt::quat_to_euler(r5);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 10: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Vec3(r4)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 17.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(6)), Some(BlockId(7)), Some(BlockId(9))]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                if !ALL { f.charge_n(11)?; }
                // Block 6, from node 18.
                // node 14: IntMax
                if ALL { f.charge()?; }
                let f3_i = f.int(Reg(3));
                let f1_i = f.int(Reg(1));
                let r7: i64 = i64::max(f3_i, f1_i);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                // node 22: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 21: IntMin
                if ALL { f.charge()?; }
                let r14: i64 = i64::min(5, r16);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 23: IntMin
                if ALL { f.charge()?; }
                let r17: i64 = i64::min(r7, f1_i);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 20: IntMul
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_mul(r14, r17);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 19: IntDiv
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_div(r7, r13);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 27: time
                if ALL { f.charge()?; }
                let r21: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: i64 = f.tick();
                if ALL {
                    f.set(Reg(22), Value::Int(r22));
                }
                // node 28: time
                if ALL { f.charge()?; }
                let r23: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: i64 = f.tick();
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                // node 26: Le
                if ALL { f.charge()?; }
                let r20: bool = r21 <= r23;
                if ALL {
                    f.set(Reg(20), Value::Bool(r20));
                }
                // node 25: BoolNot
                if ALL { f.charge()?; }
                let r19: bool = !r20;
                if ALL {
                    f.set(Reg(19), Value::Bool(r19));
                }
                // node 24: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = -1;
                let a1 = r19;
                f.direct_call();
                let r18: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 18: call "probe::bump", directly
                f.charge()?;
                let a0 = r12;
                let a1 = r18;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::bump", "tag", e)))?;
                let r11: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 29.
                // node 32: get "p.vec2"
                f.charge()?;
                let r28: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(28), Value::Vec2(r28));
                }
                if !ALL { f.charge_n(3)?; }
                // node 31: Break Vec2
                if ALL { f.charge()?; }
                let r26: f64 = f64::from(r28.x);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = f64::from(r28.y);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 30: FloatMax
                if ALL { f.charge()?; }
                let r25: f64 = rt::float_max(r26, r26);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 29: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Float(r25)).map_err(|e| rt::at_node(29, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 33.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 33.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 33.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 33.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 34.
                // node 36: get "p.entity"
                f.charge()?;
                let r30: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(36, e))?);
                if ALL {
                    f.set(Reg(30), Value::Entity(r30));
                }
                // node 38: get "p.entity"
                f.charge()?;
                let r32: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(38, e))?);
                if ALL {
                    f.set(Reg(32), Value::Entity(r32));
                }
                // node 39: get "p.entity"
                f.charge()?;
                let r33: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(39, e))?);
                if ALL {
                    f.set(Reg(33), Value::Entity(r33));
                }
                // node 37: call "probe::pick", directly
                f.charge()?;
                let a0 = r32;
                let a1 = r33;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(37, rt::arg_failed("probe::pick", "b", e)))?;
                let r31: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(31), Value::Entity(r31));
                }
                // node 35: call "probe::pick", directly
                f.charge()?;
                let a0 = r30;
                let a1 = r31;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(35, rt::arg_failed("probe::pick", "b", e)))?;
                let r29: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(29), Value::Entity(r29));
                }
                if !ALL { f.charge_n(3)?; }
                // node 22: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 41: FloatAbs
                if ALL { f.charge()?; }
                let r35: f64 = f64::abs(r15);
                if ALL {
                    f.set(Reg(35), Value::Float(r35));
                }
                // node 43: get "p.vec4"
                if ALL { f.charge()?; }
                let r37: Vec4 = rt::vec4_of(&f.host_value(8, PinType::Vec4).map_err(|e| rt::at_node(43, e))?);
                if ALL {
                    f.set(Reg(37), Value::Vec4(r37));
                }
                if !ALL { f.charge_n(2)?; }
                // node 42: Vec4Length
                if ALL { f.charge()?; }
                let r36: f64 = f64::from(r37.length());
                if ALL {
                    f.set(Reg(36), Value::Float(r36));
                }
                // node 32: get "p.vec2"
                if ALL { f.charge()?; }
                let r28: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(28), Value::Vec2(r28));
                }
                if !ALL { f.charge_n(3)?; }
                // node 31: Break Vec2
                if ALL { f.charge()?; }
                let r26: f64 = f64::from(r28.x);
                if ALL {
                    f.set(Reg(26), Value::Float(r26));
                }
                let r27: f64 = f64::from(r28.y);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 40: MakeVec3
                if ALL { f.charge()?; }
                let r34: Vec3 = Vec3::new(r35 as f32, r36 as f32, r27 as f32);
                if ALL {
                    f.set(Reg(34), Value::Vec3(r34));
                }
                // node 34: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(6, &[Value::Entity(r29), Value::Vec3(r34)], None).map_err(|e| rt::at_node(34, e))?;
                f.end_block(BlockId(12));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
